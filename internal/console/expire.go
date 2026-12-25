package console

import (
	"context"
	"database/sql"
	"fmt"
	"log"
	"net/http"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

// A request nobody will answer is closed as expired: one open more than 72 hours, or addressed to a seat
// whose credential was revoked or that does not exist. The operator is never "retired".
const staleRequestAge = 72 * time.Hour

// One run of the expiry closes at most staleBatch requests (a variable so a test can lower it).
var staleBatch = 5000

// expiryNoticeLimit bounds the sending of all notices of one run. It is shorter than shutdownGrace, which a
// stopping server gives the requests in flight (a variable so a test can lower it).
var expiryNoticeLimit = 10 * time.Second

const (
	expiredByAge   = "open more than 72 hours"
	expiredRetired = "addressed to a seat that is retired"
)

// staleFrom selects the open requests the rule closes: ?1 is the age cutoff in milliseconds, ?2 the operator.
const staleFrom = ` FROM mail_receipts r JOIN messages m ON m.id=r.id LEFT JOIN agents a ON a.name=r.seat
 WHERE r.state IN ('pending','accepted','deferred') AND (m.created_at<=?1 OR (r.seat<>?2 AND a.key IS NULL))`

type expiredRequest struct {
	ID       string `json:"id"`
	Seat     string `json:"seat"`
	Sender   string `json:"sender"`
	Reason   string `json:"reason"`
	AgeHours int64  `json:"age_hours"`
}

// expireStale lists the stale open requests at time at (Unix milliseconds) and, when apply is set, closes them as
// expired in one transaction, logs the run, and then tells each live sender and recipient in one digest notice.
// The notice is sent after the state change commits: a failure to send is logged and the requests stay closed.
func (s *server) expireStale(ctx context.Context, at int64, apply bool, actor string) ([]expiredRequest, error) {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	cutoff := at - int64(staleRequestAge/time.Millisecond)
	rows, err := tx.QueryContext(ctx, "SELECT r.id,r.seat,m.sender,m.created_at"+staleFrom+" ORDER BY m.created_at,r.id LIMIT ?3", cutoff, s.operator, staleBatch)
	if err != nil {
		return nil, err
	}
	var found []expiredRequest
	for rows.Next() {
		var v expiredRequest
		var created int64
		if err = rows.Scan(&v.ID, &v.Seat, &v.Sender, &created); err != nil {
			rows.Close()
			return nil, err
		}
		v.AgeHours = (at - created) / int64(time.Hour/time.Millisecond)
		v.Reason = expiredRetired
		if created <= cutoff {
			v.Reason = expiredByAge
		}
		found = append(found, v)
	}
	err = rows.Err()
	rows.Close()
	if err != nil || !apply || len(found) == 0 {
		return found, err
	}
	closed := found[:0]
	for _, v := range found {
		res, e := tx.ExecContext(ctx, "UPDATE mail_receipts SET state='expired',due=NULL WHERE id=? AND seat=? AND state IN ('pending','accepted','deferred')", v.ID, v.Seat)
		if e != nil {
			return nil, e
		}
		if n, _ := res.RowsAffected(); n == 1 {
			closed = append(closed, v)
		}
	}
	if _, err = tx.ExecContext(ctx, "INSERT INTO expiry_log(at,actor,closed) VALUES(?,?,?)", at, actor, len(closed)); err != nil {
		return nil, err
	}
	live := map[string]bool{s.operator: true}
	lrows, err := tx.QueryContext(ctx, "SELECT name FROM agents WHERE key IS NOT NULL")
	if err != nil {
		return nil, err
	}
	for lrows.Next() {
		var name string
		if err = lrows.Scan(&name); err != nil {
			lrows.Close()
			return nil, err
		}
		live[name] = true
	}
	err = lrows.Err()
	lrows.Close()
	if err != nil {
		return nil, err
	}
	if err = tx.Commit(); err != nil {
		return nil, err
	}
	log.Printf("expired %d stale requests (%s)", len(closed), actor)
	// The requests are closed. A caller that leaves now must not take the notices with it,
	// but they may not outlast a stopping server either, so they share one time limit.
	ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), expiryNoticeLimit)
	defer cancel()
	lines := map[string][]string{}
	for _, v := range closed {
		line := fmt.Sprintf("%s/messages/%s · to %s · %s · %d h old", s.origin, v.ID, v.Seat, v.Reason, v.AgeHours)
		for _, target := range []string{v.Sender, v.Seat} {
			if live[target] {
				lines[target] = append(lines[target], line)
			}
		}
	}
	targets := make([]string, 0, len(lines))
	for target := range lines {
		targets = append(targets, target)
	}
	sort.Strings(targets)
	for _, target := range targets {
		list := lines[target]
		sort.Strings(list)
		list = dedupe(list)
		msg := deliverystore.Message{ID: uuid.NewString(), Sender: s.operator, Recipients: []string{target}, Final: true,
			Subject: fmt.Sprintf("Requests closed as expired (%d)", len(list)), Body: []byte(strings.Join(list, "\n") + "\n")}
		if _, e := s.store.AcceptWithReceipt(ctx, "expiry/"+msg.ID, msg, time.UnixMilli(at), func(tx *sql.Tx) error { return recordNotice(tx, msg.ID) }); e != nil {
			log.Printf("expiry notice for %s: %v", target, e)
		}
	}
	s.live.signal()
	return closed, nil
}

func dedupe(sorted []string) []string {
	out := sorted[:0]
	for i, v := range sorted {
		if i == 0 || v != sorted[i-1] {
			out = append(out, v)
		}
	}
	return out
}

// expireRequests is the owner's tool: a preview by default, and an apply when asked.
func (s *server) expireRequests(_ http.ResponseWriter, r *http.Request) (any, error) {
	var q struct{ Apply bool }
	if err := input(r, &q); err != nil {
		return nil, err
	}
	rows, err := s.expireStale(r.Context(), now(), q.Apply, "owner")
	if err != nil {
		return nil, err
	}
	shown := rows
	if len(shown) > 100 {
		shown = shown[:100]
	}
	return object{"applied": q.Apply, "count": len(rows), "rows": shown}, nil
}

// A batch from the activity table fits in one atomic close-request call.
const closeLimit = 500

const overdueSelect = "SELECT r.id,r.seat,r.due,r.state,m.subject,m.created_at"
const overdueFrom = " FROM mail_receipts r JOIN messages m ON m.id=r.id WHERE r.due IS NOT NULL AND r.escalated=r.due AND r.state IN ('pending','accepted','deferred')"
const overdueOrder = " ORDER BY r.seat,r.due,r.id"

func (s *server) overdueRequests(_ http.ResponseWriter, r *http.Request) (any, error) {
	query := r.URL.Query()
	seat := query.Get("seat")
	batch := 0
	if value := query.Get("batch"); value != "" {
		var err error
		batch, err = strconv.Atoi(value)
		if err != nil || batch < 0 {
			return nil, failure{400, "Invalid overdue request batch"}
		}
	}

	ctx := r.Context()
	tx, err := s.store.Reader().BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()

	seats := []string{}
	total, filtered := 0, 0
	groups, err := tx.QueryContext(ctx, "SELECT r.seat,count(*)"+overdueFrom+" GROUP BY r.seat ORDER BY r.seat")
	if err != nil {
		return nil, err
	}
	defer groups.Close()
	for groups.Next() {
		var name string
		var count int
		if err := groups.Scan(&name, &count); err != nil {
			return nil, err
		}
		seats = append(seats, name)
		total += count
		if seat == "" || seat == name {
			filtered += count
		}
	}
	if err := groups.Err(); err != nil {
		return nil, err
	}
	batch = min(batch, max(0, filtered-1)/closeLimit)

	where := overdueFrom
	var args []any
	if seat != "" {
		where += " AND r.seat=?"
		args = append(args, seat)
	}
	args = append(args, closeLimit, batch*closeLimit)
	rows, err := tx.QueryContext(ctx, overdueSelect+where+overdueOrder+" LIMIT ? OFFSET ?", args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	items := [][]any{}
	for rows.Next() {
		var id, mailbox, state, subject string
		var due, created int64
		if err := rows.Scan(&id, &mailbox, &due, &state, &subject, &created); err != nil {
			return nil, err
		}
		items = append(items, []any{id, mailbox, due, state, subject, created})
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	return object{"rows": items, "seats": seats, "total": total, "filtered": filtered, "batch": batch, "batchSize": closeLimit}, nil
}

// closeOpen is the owner closing the listed open requests of a seat, as resolved or expired. It closes exactly
// those: never one that was not named, a closed one or another seat's. The change and its log commit together.
func (s *server) closeOpen(ctx context.Context, seat string, ids []string, state string) (int64, error) {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	var closed int64
	for _, id := range ids {
		res, err := tx.ExecContext(ctx, "UPDATE mail_receipts SET state=?,due=NULL WHERE seat=? AND id=? AND state IN ('pending','accepted','deferred')", state, seat, id)
		if err != nil {
			return 0, err
		}
		n, err := res.RowsAffected()
		if err != nil {
			return 0, err
		}
		closed += n
	}
	if closed == 0 {
		return 0, nil
	}
	if _, err = tx.ExecContext(ctx, "INSERT INTO expiry_log(at,actor,closed) VALUES(?,?,?)", now(), "owner:"+state, closed); err != nil {
		return 0, err
	}
	if err = tx.Commit(); err != nil {
		return 0, err
	}
	s.live.signal()
	return closed, nil
}

func (s *server) closeRequests(_ http.ResponseWriter, r *http.Request) (any, error) {
	var q struct {
		Seat, Action string
		IDs          []string
	}
	if err := input(r, &q); err != nil {
		return nil, err
	}
	state := map[string]string{"resolve": "resolved", "expire": "expired"}[q.Action]
	if state == "" || q.Seat == "" || len(q.IDs) == 0 || len(q.IDs) > closeLimit {
		return nil, failure{400, "Name a seat, the requests and an action: resolve or expire"}
	}
	n, err := s.closeOpen(r.Context(), q.Seat, q.IDs, state)
	if err != nil {
		return nil, err
	}
	return object{"closed": n}, nil
}
