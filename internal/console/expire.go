package console

import (
	"context"
	"database/sql"
	"fmt"
	"log"
	"net/http"
	"sort"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

// A request nobody will answer is closed as expired: one open more than 72 hours, or addressed to a seat
// whose credential was revoked or that does not exist. The operator is never "retired".
const staleRequestAge = 72 * time.Hour

const (
	expiredByAge   = "open more than 72 hours"
	expiredRetired = "addressed to a seat that is retired"
)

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
	rows, err := tx.QueryContext(ctx, `SELECT r.id,r.seat,m.sender,m.created_at FROM mail_receipts r JOIN messages m ON m.id=r.id
 LEFT JOIN agents a ON a.name=r.seat
 WHERE r.state IN ('pending','accepted','deferred') AND (m.created_at<=?1 OR (r.seat<>?2 AND a.key IS NULL))
 ORDER BY m.created_at,r.id LIMIT 5000`, cutoff, s.operator)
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
		if _, e := s.store.AcceptWithReceipt(ctx, "expiry/"+msg.ID, msg, time.UnixMilli(at), func(*sql.Tx) error { return nil }); e != nil {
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
