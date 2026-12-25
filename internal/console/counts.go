package console

import (
	"database/sql"
	"errors"
	"net/http"
	"strings"
	"time"
)

// The owner may let one mailbox read how much mail waits in each mailbox:
// numbers and one time, never anything about a message. The right is off until
// granted, and ends when that mailbox's credential is replaced or revoked, so it
// never passes to whoever is issued the next one.
const countSchema = `
CREATE TABLE IF NOT EXISTS count_readers(box TEXT PRIMARY KEY,granted INTEGER NOT NULL) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS end_count_reader AFTER UPDATE OF key ON agents WHEN NEW.key IS NOT OLD.key BEGIN DELETE FROM count_readers WHERE box=OLD.name; END;
CREATE TRIGGER IF NOT EXISTS forget_count_reader AFTER DELETE ON agents BEGIN DELETE FROM count_readers WHERE box=OLD.name; END;`

// One statement, so that every number describes the same moment.
const unreadMailQuery = `
 SELECT d.seat AS box,count(*) AS n FROM deliveries d JOIN messages m ON m.seq=d.seq
 LEFT JOIN mail_receipts r ON r.id=m.id AND r.seat=d.seat
 WHERE d.answered_at IS NULL AND r.opened IS NULL AND r.replied IS NULL GROUP BY d.seat`

// The console's badges count what its Inbox shows. Agents' counts keep every delivery.
var consoleUnreadQuery = strings.Replace(unreadMailQuery, " GROUP BY d.seat", " AND NOT "+isNotice+" GROUP BY d.seat", 1)

const countQuery = `
WITH unread AS (` + unreadMailQuery + `),
pending AS (
 SELECT r.seat AS box,count(*) AS n,min(m.created_at) AS oldest FROM mail_receipts r JOIN messages m ON m.id=r.id
 WHERE r.state IN ('pending','accepted','deferred') GROUP BY r.seat)
SELECT a.address,coalesce(u.n,0),coalesce(p.n,0),p.oldest FROM agents g
JOIN addresses a ON a.box=g.name AND a.current=1
LEFT JOIN unread u ON u.box=g.name LEFT JOIN pending p ON p.box=g.name
WHERE g.key IS NOT NULL AND g.name<>? ORDER BY a.address`

type mailCount struct {
	Name    string  `json:"name"`
	Unread  int64   `json:"unread"`
	Pending int64   `json:"pending"`
	Oldest  *string `json:"oldest_pending_at"`
}

func (s *server) countRoutes(add func(string, handler)) {
	add("GET /api/agent/mail-counts", s.mailCounts)
	add("POST /api/desk/mail-counts-access", s.allowMailCounts)
}

func (s *server) mailCounts(_ http.ResponseWriter, r *http.Request) (any, error) {
	// One read transaction, so the credential, the grant and the numbers are all
	// true of the same moment.
	tx, err := s.store.Reader().BeginTx(r.Context(), &sql.TxOptions{ReadOnly: true})
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	box, err := actorIn(r, tx)
	if err != nil {
		return nil, err
	}
	var allowed bool
	if err = tx.QueryRowContext(r.Context(), "SELECT EXISTS(SELECT 1 FROM count_readers WHERE box=?)", box).Scan(&allowed); err != nil {
		return nil, err
	}
	if !allowed {
		return nil, failure{403, "The owner has not allowed this mailbox to read mail counts"}
	}
	at := time.Now().UTC()
	if s.countsAuthorized != nil {
		s.countsAuthorized()
	}
	rows, err := tx.QueryContext(r.Context(), countQuery, s.operator)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	mailboxes := []mailCount{}
	for rows.Next() {
		var c mailCount
		var oldest sql.NullInt64
		if err = rows.Scan(&c.Name, &c.Unread, &c.Pending, &oldest); err != nil {
			return nil, err
		}
		if oldest.Valid {
			text := time.UnixMilli(oldest.Int64).UTC().Format(time.RFC3339)
			c.Oldest = &text
		}
		mailboxes = append(mailboxes, c)
	}
	if err = rows.Err(); err != nil {
		return nil, err
	}
	return object{"at": at.Format(time.RFC3339), "mailboxes": mailboxes}, nil
}

func (s *server) allowMailCounts(_ http.ResponseWriter, r *http.Request) (any, error) {
	var q struct {
		Name  string
		Allow *bool
	}
	if err := input(r, &q); err != nil {
		return nil, err
	}
	if q.Allow == nil || !nameRE.MatchString(q.Name) || q.Name == s.operator {
		return nil, failure{400, "Name an agent and say whether to allow it"}
	}
	tx, err := s.db.BeginTx(r.Context(), nil)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	var box string
	err = tx.QueryRowContext(r.Context(), "SELECT g.name FROM addresses a JOIN agents g ON g.name=a.box WHERE a.address=? AND a.current=1 AND g.key IS NOT NULL", q.Name).Scan(&box)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, failure{409, "Agent missing or without access"}
	}
	if err != nil {
		return nil, err
	}
	if *q.Allow {
		_, err = tx.ExecContext(r.Context(), "INSERT OR IGNORE INTO count_readers(box,granted) VALUES(?,?)", box, now())
	} else {
		_, err = tx.ExecContext(r.Context(), "DELETE FROM count_readers WHERE box=?", box)
	}
	if err != nil {
		return nil, err
	}
	if err = tx.Commit(); err != nil {
		return nil, err
	}
	s.live.signal()
	return object{"name": q.Name, "allowed": *q.Allow}, nil
}
