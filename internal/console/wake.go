// A seat that cannot take its mail notices must not stay silent about it: the
// client reports a wake that keeps failing, and the server reports a listener
// that has stopped checking in while mail waits.
package console

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"net/http"
	"strconv"
	"time"

	"github.com/google/uuid"
	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

const listenerSilentAfter = 3 * time.Minute

var wakeReasons = map[string]string{
	"no-session":    "no session was found",
	"busy":          "it has stayed busy",
	"blocked":       "it needs a person",
	"not-submitted": "the notice was typed but not submitted",
	"long-turn":     "a turn has run for 30 minutes",
}

// errStale says the condition that called for a notice no longer holds.
var errStale = errors.New("no longer silent")

func (s *server) escalationMailbox(ctx context.Context, about string) (string, error) {
	name := env("INBOX_ESCALATION_MAILBOX", "")
	if name == "" {
		return s.operator, nil
	}
	var box string
	err := s.store.Reader().QueryRowContext(ctx, "SELECT box FROM addresses JOIN agents ON agents.name=box WHERE address=? AND agents.key IS NOT NULL", name).Scan(&box)
	if errors.Is(err, sql.ErrNoRows) || err == nil && box == about {
		return s.operator, nil
	}
	return box, err
}

// notifyWake stores one notice per key. A repeat of the key adds nothing. check
// runs in the transaction that stores a new notice and may refuse it.
func (s *server) notifyWake(ctx context.Context, key, seat, subject, body string, check func(*sql.Tx) error) error {
	target, err := s.escalationMailbox(ctx, seat)
	if err != nil {
		return err
	}
	msg := deliverystore.Message{ID: uuid.NewString(), Sender: s.operator, Recipients: []string{target}, Priority: 1, Final: true, Subject: subject, Body: []byte(body)}
	_, err = s.store.AcceptMail(ctx, key, msg, time.Now(), func(tx *sql.Tx) error {
		if e := check(tx); e != nil {
			return e
		}
		return recordNotice(tx, msg.ID)
	})
	if errors.Is(err, deliverystore.ErrConflict) {
		return nil // already reported under this key
	}
	if err == nil {
		s.live.signal()
	}
	return err
}

func (s *server) wakeProblem(_ http.ResponseWriter, r *http.Request) (any, error) {
	seat, err := s.actor(r)
	if err != nil {
		return nil, err
	}
	// A closed reason and a time only: no text from the seat's screen is accepted.
	var q struct {
		Reason string
		Since  int64 // Unix seconds of the first failed wake
	}
	if err = input(r, &q); err != nil {
		return nil, err
	}
	why, known := wakeReasons[q.Reason]
	if !known || q.Since <= 0 || q.Since > time.Now().Unix()+60 {
		return nil, failure{400, "Unknown wake problem"}
	}
	// At most one notice an hour for a seat and reason, whatever the client sends.
	// A repeat is answered from memory, without reaching the writer.
	hour, budget := time.Now().Unix()/3600, seat+"/"+q.Reason
	// The lock guards the memory only. Reports that race are one notice by their key.
	s.wakeMu.Lock()
	sent := s.wakeSent[budget] == hour
	s.wakeMu.Unlock()
	if sent {
		return object{"ok": true}, nil
	}
	body := fmt.Sprintf("%s's listener reports no mail notice taken since %s: %s.", seat, time.Unix(q.Since, 0).UTC().Format(time.RFC3339), why)
	key := "wake/" + budget + "/" + strconv.FormatInt(hour, 10)
	subject := "Seat " + seat + " cannot take mail notices (" + q.Reason + ")"
	if q.Reason == "long-turn" {
		// The notice was taken: the turn it started has not ended.
		subject = "Seat " + seat + " has had a turn running for 30 minutes"
		body = fmt.Sprintf("%s's listener reports a turn running since %s. It may be working; if not, it needs a person.", seat, time.Unix(q.Since, 0).UTC().Format(time.RFC3339))
	}
	err = s.notifyWake(r.Context(), key, seat, subject, body, func(*sql.Tx) error { return nil })
	if err != nil {
		return nil, err
	}
	s.wakeMu.Lock()
	defer s.wakeMu.Unlock()
	if s.wakeSent == nil {
		s.wakeSent = map[string]int64{}
	}
	s.wakeSent[budget] = hour
	return object{"ok": true}, nil
}

const unopenedSince = `EXISTS(SELECT 1 FROM deliveries d JOIN messages m USING(seq) LEFT JOIN mail_receipts r ON r.id=m.id AND r.seat=d.seat
 WHERE d.seat=l.seat AND m.created_at>l.at AND r.opened IS NULL AND r.replied IS NULL AND d.answered_at IS NULL)`

// stillSilent refuses a notice when the listener checked in, was muted or the
// mail was opened or answered after the seat was selected.
func stillSilent(seat string, checked int64) func(*sql.Tx) error {
	return func(tx *sql.Tx) error {
		var n int
		if err := tx.QueryRow("SELECT count(*) FROM listener_checks l WHERE l.seat=? AND l.at=? AND l.mode!='mute' AND "+unopenedSince, seat, checked).Scan(&n); err != nil {
			return err
		}
		if n == 0 {
			return errStale
		}
		return nil
	}
}

// afterSilentSelection lets a test change a listener between selection and notice.
var afterSilentSelection = func() {}

// reportSilentListeners notices a listener that stopped checking in while mail
// that arrived afterwards is still neither opened nor answered. Seats that never ran a listener
// have no check recorded and are not reported.
func (s *server) reportSilentListeners(ctx context.Context, at int64, reported map[string]int64) error {
	rows, err := s.store.Reader().QueryContext(ctx, `SELECT l.seat,l.at FROM listener_checks l JOIN agents a ON a.name=l.seat AND a.key IS NOT NULL
 WHERE l.at<=?1 AND l.mode!='mute' AND `+unopenedSince, at-listenerSilentAfter.Milliseconds())
	if err != nil {
		return err
	}
	silent := map[string]int64{}
	for rows.Next() {
		var seat string
		var checked int64
		if err = rows.Scan(&seat, &checked); err != nil {
			rows.Close()
			return err
		}
		silent[seat] = checked
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return err
	}
	afterSilentSelection()
	for seat, checked := range silent {
		if reported[seat] == checked {
			continue
		}
		since := time.UnixMilli(checked).UTC().Format(time.RFC3339)
		// At most one notice for a seat for each hour of last check-ins, so a
		// listener that comes and goes cannot repeat it.
		key := "listener-silent/" + seat + "/" + strconv.FormatInt(checked/time.Hour.Milliseconds(), 10)
		err = s.notifyWake(ctx, key, seat, "Seat "+seat+" has a silent listener", seat+"'s listener has not checked in since "+since+" and later mail is unopened.", stillSilent(seat, checked))
		if errors.Is(err, errStale) {
			continue
		}
		if err != nil {
			return err
		}
		reported[seat] = checked
	}
	return nil
}
