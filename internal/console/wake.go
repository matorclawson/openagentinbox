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
	"regexp"
	"strconv"
	"strings"
	"time"
	"unicode"

	"github.com/google/uuid"
	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

const listenerSilentAfter = 3 * time.Minute

var wakeReasons = map[string]string{
	"no-session":    "no session was found",
	"busy":          "it has stayed busy",
	"blocked":       "it needs a person",
	"not-submitted": "the notice was typed but not submitted",
}

var tokenLike = regexp.MustCompile(`[A-Za-z0-9_+/=-]{20,}`)

// screenLine keeps at most 160 characters of one line and drops anything that could be a secret.
func screenLine(v string) string {
	v = strings.Map(func(r rune) rune {
		if unicode.IsPrint(r) {
			return r
		}
		return ' '
	}, v)
	v = strings.TrimSpace(tokenLike.ReplaceAllString(v, "[removed]"))
	if r := []rune(v); len(r) > 160 {
		v = string(r[:160])
	}
	return v
}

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

// notifyWake stores one notice per key. A repeat of the key adds nothing.
func (s *server) notifyWake(ctx context.Context, key, seat, subject, body string) error {
	target, err := s.escalationMailbox(ctx, seat)
	if err != nil {
		return err
	}
	msg := deliverystore.Message{ID: uuid.NewString(), Sender: s.operator, Recipients: []string{target}, Priority: 1, Final: true, Subject: subject, Body: []byte(body)}
	_, err = s.store.AcceptMail(ctx, key, msg, time.Now(), func(*sql.Tx) error { return nil })
	if errors.Is(err, deliverystore.ErrConflict) {
		return nil // already reported in this period, with a different screen line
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
	var q struct {
		Reason, Line string
		Since        int64 // Unix seconds of the first failed wake
	}
	if err = input(r, &q); err != nil {
		return nil, err
	}
	why, known := wakeReasons[q.Reason]
	if !known || q.Since <= 0 || q.Since > time.Now().Unix()+60 {
		return nil, failure{400, "Unknown wake problem"}
	}
	body := fmt.Sprintf("%s has not taken a mail notice since %s: %s.", seat, time.Unix(q.Since, 0).UTC().Format(time.RFC3339), why)
	if line := screenLine(q.Line); line != "" {
		body += "\nScreen: " + line
	}
	// At most one notice an hour for a seat and reason, whatever the client sends.
	key := "wake/" + seat + "/" + q.Reason + "/" + strconv.FormatInt(time.Now().Unix()/3600, 10)
	if err = s.notifyWake(r.Context(), key, seat, "Seat "+seat+" cannot take mail notices ("+q.Reason+")", body); err != nil {
		return nil, err
	}
	return object{"ok": true}, nil
}

// reportSilentListeners notices a listener that stopped checking in while mail
// that arrived afterwards is still unopened. Seats that never ran a listener
// have no check recorded and are not reported.
func (s *server) reportSilentListeners(ctx context.Context, at int64, reported map[string]int64) error {
	rows, err := s.store.Reader().QueryContext(ctx, `SELECT l.seat,l.at FROM listener_checks l JOIN agents a ON a.name=l.seat AND a.key IS NOT NULL
 WHERE l.at<=?1 AND l.mode!='mute' AND EXISTS(SELECT 1 FROM deliveries d JOIN messages m USING(seq) LEFT JOIN mail_receipts r ON r.id=m.id AND r.seat=d.seat
 WHERE d.seat=l.seat AND m.created_at>l.at AND r.opened IS NULL) LIMIT 64`, at-listenerSilentAfter.Milliseconds())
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
	for seat, checked := range silent {
		if reported[seat] == checked {
			continue
		}
		since := time.UnixMilli(checked).UTC().Format(time.RFC3339)
		key := "listener-silent/" + seat + "/" + strconv.FormatInt(checked, 10)
		if err = s.notifyWake(ctx, key, seat, "Seat "+seat+" has a silent listener", seat+"'s listener has not checked in since "+since+" and later mail is unopened."); err != nil {
			return err
		}
		reported[seat] = checked
	}
	return nil
}
