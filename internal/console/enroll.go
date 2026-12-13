package console

import (
	"crypto/rand"
	"database/sql"
	"encoding/hex"
	"errors"

	"net/http"
	"strings"
	"unicode"
)

// Who asked, kept beside each waiting request. The machine name is only the
// client's own statement; paired holds the identity of the paired client that the
// request proved it came through. Whether that pairing still stands is decided each
// time the request is shown.
const enrollmentSchema = `
CREATE TABLE IF NOT EXISTS enrollment_requesters(code TEXT PRIMARY KEY, machine TEXT NOT NULL, paired TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS ticket_joins(mailbox TEXT PRIMARY KEY, joined INTEGER NOT NULL);
CREATE TRIGGER IF NOT EXISTS forget_enrollment_requester AFTER DELETE ON enrollments BEGIN
 DELETE FROM enrollment_requesters WHERE code=OLD.code; END;`

// A paired client adds its own credential here when it asks for an inbox.
const pairedHeader = "X-Inbox-Paired-Client"

// claimedMachine keeps a short printable name and drops anything else.
func claimedMachine(name string) string {
	name = strings.TrimSpace(strings.Map(func(r rune) rune {
		if !unicode.IsGraphic(r) {
			return -1
		}
		return r
	}, name))
	if runes := []rune(name); len(runes) > 64 {
		name = string(runes[:64])
	}
	return name
}

// A request lives for ten minutes and is gone once decided.
var enrollmentEnded = failure{404, "This enrollment request has expired or was already handled"}

const nameTaken = "Inbox already assigned, or held for a paired client. Dismiss this request."

func (s *server) enrollRoutes(add func(string, handler)) {
	add("GET /.well-known/openagentinbox.json", func(http.ResponseWriter, *http.Request) (any, error) {
		return object{"native_client": "/install-client.sh", "host_guide": "/host-guide.md", "watch": "/api/agent/watch", "version": 1, "mode": "standalone", "mcp": "/mcp", "enrollment": "/api/agent/enroll", "cli": "/openagentinbox.mjs", "guide": "/agent-guide.md", "inbox": "/api/agent/inbox", "send": "/api/agent/send"}, nil
	})
	add("POST /api/agent/enroll", s.enroll)
	add("POST /api/desk/enrollment", s.approve)
	add("GET /api/desk/enrollment/{code}", func(_ http.ResponseWriter, r *http.Request) (any, error) {

		var name string
		var expiry int64
		c := strings.ToUpper(r.PathValue("code"))
		e := s.store.Reader().QueryRow("SELECT name,expires FROM enrollments WHERE code=? AND expires>?", c, now()).Scan(&name, &expiry)
		if errors.Is(e, sql.ErrNoRows) {
			return nil, enrollmentEnded
		}
		return object{"name": name, "code": c, "expires": expiry}, e
	})
}
func (s *server) enroll(_ http.ResponseWriter, r *http.Request) (any, error) {

	b := bearer(r)
	if b == "" {
		return nil, failure{401, "Generate a bearer credential"}
	}
	var q struct{ Name, Ticket, Host string }
	if e := input(r, &q); e != nil {
		return nil, e
	}
	if !nameRE.MatchString(q.Name) || q.Name == s.operator {
		return nil, failure{400, "Invalid inbox name"}
	}
	tx, e := s.db.BeginTx(r.Context(), nil)
	if e != nil {
		return nil, e
	}
	defer tx.Rollback()
	var n int
	if e = tx.QueryRow("SELECT count(*) FROM owner").Scan(&n); e != nil {
		return nil, e
	}
	if n == 0 {
		return nil, failure{409, "Owner setup pending"}
	}
	key := hash(b)
	var name string
	var existing sql.NullString
	e = tx.QueryRow("SELECT name,key FROM agents WHERE name=(SELECT box FROM addresses WHERE address=?) OR key=?", q.Name, key).Scan(&name, &existing)
	if e == nil {
		var matches bool
		if e = tx.QueryRow("SELECT EXISTS(SELECT 1 FROM addresses WHERE box=? AND address=?)", name, q.Name).Scan(&matches); e != nil {
			return nil, e
		}
		if matches && existing.String == key {
			return object{"status": "active", "name": name}, nil
		}
		return nil, failure{409, "Inbox already assigned"}
	}
	if !errors.Is(e, sql.ErrNoRows) {
		return nil, e
	}
	var reserved bool
	if e = tx.QueryRow("SELECT EXISTS(SELECT 1 FROM addresses WHERE address=?)", q.Name).Scan(&reserved); e != nil {
		return nil, e
	}
	if reserved {
		return nil, failure{409, "This address is already assigned"}
	}
	if _, e = tx.Exec("DELETE FROM enrollments WHERE expires<=?", now()); e != nil {
		return nil, e
	}
	if q.Ticket != "" {
		if !bearerRE.MatchString(q.Ticket) {
			return nil, failure{403, "Invalid roster ticket"}
		}
		// Paired clients use single-use roster tickets independent of their network address.
		e = tx.QueryRow("DELETE FROM roster WHERE name=? AND ticket=? AND expires>? AND host IN (SELECT id FROM paired_cli WHERE paired_at IS NOT NULL) RETURNING name", q.Name, hash(q.Ticket), now()).Scan(&name)
		if errors.Is(e, sql.ErrNoRows) {
			ip, err := s.peerIP(r)
			if err != nil {
				return nil, err
			}
			e = tx.QueryRow("DELETE FROM roster WHERE name=? AND ticket=? AND expires>? AND substr(host,instr(host,'/')+1)=? AND host IN (SELECT host FROM roster_binding WHERE ip=?) RETURNING name", q.Name, hash(q.Ticket), now(), hostname(q.Host), ip).Scan(&name)
		}
		if e != nil {
			if errors.Is(e, sql.ErrNoRows) {
				return nil, failure{403, "Roster ticket expired or unavailable"}
			}
			return nil, e
		}
		if _, e = tx.Exec("INSERT INTO agents VALUES(?,?)", q.Name, key); e != nil {
			return nil, e
		}
		// The ticket was consumed and this mailbox created in the same transaction.
		// This records ticket verification, not a host CLI verification.
		if _, e = tx.Exec("INSERT INTO ticket_joins(mailbox,joined) SELECT id,? FROM mailbox_ids WHERE box=?", now(), q.Name); e != nil {
			return nil, e
		}
		if _, e = tx.Exec("DELETE FROM enrollments WHERE name=?", q.Name); e != nil {
			return nil, e
		}
		if e = tx.Commit(); e != nil {
			return nil, e
		}
		s.live.signal()
		return object{"status": "active", "name": q.Name}, nil
	}
	var created bool
	var code string
	var expiry int64
	e = tx.QueryRow("SELECT name,code,expires FROM enrollments WHERE key=?", key).Scan(&name, &code, &expiry)
	if errors.Is(e, sql.ErrNoRows) {
		peer, err := s.peerIP(r)
		if err != nil {
			return nil, err
		}
		var all int
		if e = tx.QueryRow("SELECT count(*),count(CASE WHEN peer=? THEN 1 END) FROM enrollments", peer).Scan(&all, &n); e != nil {
			return nil, e
		}
		if n >= s.peerLimit || all >= 512 {
			return nil, failure{429, "Too many pending enrollments"}
		}
		created = true
		raw := make([]byte, 6)
		rand.Read(raw)
		code = strings.ToUpper(hex.EncodeToString(raw))
		expiry = now() + 600000
		if _, e = tx.Exec("INSERT INTO enrollments VALUES(?,?,?,?,?)", code, key, q.Name, expiry, peer); e != nil {
			return nil, e
		}
		var paired string
		if proof := r.Header.Get(pairedHeader); bearerRE.MatchString(proof) {
			if e = tx.QueryRow("SELECT id FROM paired_cli WHERE credential_hash=? AND paired_at IS NOT NULL", hash(proof)).Scan(&paired); e != nil && !errors.Is(e, sql.ErrNoRows) {
				return nil, e
			}
		}
		_, e = tx.Exec("INSERT OR REPLACE INTO enrollment_requesters VALUES(?,?,?)", code, claimedMachine(q.Host), paired)
	} else if e == nil && name != q.Name {
		return nil, failure{409, "Enrollment name mismatch"}
	}
	if e != nil {
		return nil, e
	}
	if e = tx.Commit(); e != nil {
		return nil, e
	}
	if created {
		s.live.signal()
	}
	return object{"status": "pending", "name": q.Name, "code": code, "expires": expiry, "approval_url": s.origin + "/?enroll=" + code}, nil
}
func (s *server) approve(_ http.ResponseWriter, r *http.Request) (any, error) {

	var q struct {
		Code, Name string
		Approve    *bool
	}
	if e := input(r, &q); e != nil {
		return nil, e
	}
	if q.Approve == nil {
		return nil, failure{400, "Missing decision"}
	}
	tx, e := s.db.BeginTx(r.Context(), nil)
	if e != nil {
		return nil, e
	}
	defer tx.Rollback()
	var key string
	if e = tx.QueryRow("DELETE FROM enrollments WHERE code=? AND name=? AND expires>? RETURNING key", strings.ToUpper(q.Code), q.Name, now()).Scan(&key); e != nil {
		if errors.Is(e, sql.ErrNoRows) {
			return nil, enrollmentEnded
		}
		return nil, e
	}
	if *q.Approve {
		res, e := tx.Exec("INSERT OR IGNORE INTO agents VALUES(?,?)", q.Name, key)
		if e != nil {
			return nil, e
		}
		n, e := res.RowsAffected()
		if e != nil {
			return nil, e
		}
		if n == 0 {
			return nil, failure{409, nameTaken}
		}
	}
	if !*q.Approve {
		if _, e = tx.Exec("INSERT INTO lifecycle(kind,name) VALUES('Request dismissed',?)", q.Name); e != nil {
			return nil, e
		}
	}
	if e = tx.Commit(); e != nil {
		return nil, e
	}
	s.live.signal()
	return object{"approved": *q.Approve}, nil
}
