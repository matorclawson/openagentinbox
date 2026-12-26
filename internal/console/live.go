package console

import (
	"crypto/hmac"
	"crypto/sha256"
	"database/sql"
	"encoding/base64"
	"errors"
	"maps"
	"net/http"
	"strconv"
	"sync"
	"time"
)

// Agent state and its timeline change in the same transaction, including enrollments via a host.
const liveSchema = `
CREATE TABLE IF NOT EXISTS roster(name TEXT PRIMARY KEY,ticket TEXT UNIQUE NOT NULL,host TEXT NOT NULL,expires INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS roster_host ON roster(host);
CREATE TABLE IF NOT EXISTS roster_binding(host TEXT PRIMARY KEY,ip TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS release_binding AFTER DELETE ON roster WHEN NOT EXISTS(SELECT 1 FROM roster WHERE host=OLD.host) BEGIN DELETE FROM roster_binding WHERE host=OLD.host; END;
CREATE TRIGGER IF NOT EXISTS reserve_roster_names BEFORE INSERT ON agents WHEN EXISTS(SELECT 1 FROM roster WHERE name=NEW.name AND expires>unixepoch('subsec')*1000) BEGIN SELECT RAISE(IGNORE); END;
CREATE TABLE IF NOT EXISTS lifecycle(id INTEGER PRIMARY KEY,kind TEXT NOT NULL,name TEXT NOT NULL,at INTEGER NOT NULL DEFAULT (unixepoch('subsec')*1000));
CREATE TRIGGER IF NOT EXISTS log_join AFTER INSERT ON enrollments BEGIN INSERT INTO lifecycle(kind,name) VALUES('Requested access',NEW.name); END;
CREATE TRIGGER IF NOT EXISTS log_enrolled AFTER INSERT ON agents BEGIN INSERT INTO lifecycle(kind,name) VALUES('Enrolled',NEW.name); END;
CREATE TRIGGER IF NOT EXISTS log_key AFTER UPDATE OF key ON agents WHEN NEW.key IS NOT OLD.key BEGIN INSERT INTO lifecycle(kind,name) VALUES(CASE WHEN NEW.key IS NULL THEN 'Access revoked' ELSE 'Credential replaced' END,NEW.name); END;
CREATE TRIGGER IF NOT EXISTS trim_lifecycle AFTER INSERT ON lifecycle BEGIN DELETE FROM lifecycle WHERE id<=NEW.id-128; END;`

// Broadcast invalidations only. SQLite supplies the current snapshot after reconnect.
type changes struct {
	draining      chan struct{}
	watching      map[string]int
	visible       map[string]bool
	presenceTimer *time.Timer
	mu            sync.Mutex
	rev           uint64
	epoch         string
	ch            chan struct{}
	waiting       int
}

func (c *changes) cursor() string { return c.epoch + "-" + strconv.FormatUint(c.rev, 10) }
func (c *changes) signal() {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.signalLocked()
}
func (c *changes) signalLocked() {
	c.rev++
	if c.ch != nil {
		close(c.ch)
		c.ch = nil
	}
}
func (c *changes) wait(r *http.Request, cursor string) (string, error) {
	c.mu.Lock()
	if c.epoch == "" {
		c.epoch = token()
	}
	if cursor != c.cursor() {
		v := c.cursor()
		c.mu.Unlock()
		return v, nil
	}
	if c.waiting >= 64 {
		c.mu.Unlock()
		return "", failure{429, "Too many open workspace views"}
	}
	if c.ch == nil {
		c.ch = make(chan struct{})
	}
	ch := c.ch
	c.waiting++
	c.mu.Unlock()
	select {
	case <-ch:
	case <-c.draining:
	case <-r.Context().Done():
	case <-time.After(18 * time.Second):
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.waiting--
	select {
	case <-c.draining:
		return "", failure{503, "Server restarting"}
	default:
	}
	return c.cursor(), r.Context().Err()
}

// Presence counts only authenticated client watches currently held by this process.
func (c *changes) subscribe(name string) func() {
	c.mu.Lock()
	if c.watching == nil {
		c.watching = map[string]int{}
	}
	c.watching[name]++
	if c.watching[name] == 1 {
		c.presenceChanged()
	}
	c.mu.Unlock()
	return func() {
		c.mu.Lock()
		defer c.mu.Unlock()
		c.watching[name]--
		if c.watching[name] == 0 {
			delete(c.watching, name)
			c.presenceChanged()
		}
	}
}
func (c *changes) presenceChanged() {
	// One timer per server. A normal poll renewal leaves the visible seat set unchanged.
	if c.presenceTimer != nil {
		return
	}
	c.presenceTimer = time.AfterFunc(350*time.Millisecond, func() {
		c.mu.Lock()
		defer c.mu.Unlock()
		c.presenceTimer = nil
		if len(c.visible) == len(c.watching) {
			same := true
			for name := range c.watching {
				if !c.visible[name] {
					same = false
					break
				}
			}
			if same {
				return
			}
		}
		v := make(map[string]bool, len(c.watching))
		for name := range c.watching {
			v[name] = true
		}
		c.visible = v
		c.signalLocked()
	})
}
func (c *changes) watchers() map[string]bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.visible == nil {
		return map[string]bool{}
	}
	return maps.Clone(c.visible)
}
func (s *server) liveRoutes(add func(string, handler)) {
	add("GET /api/desk/live", s.workspace)
	add("GET /api/desk/overdue-requests", s.overdueRequests)
	add("POST /api/desk/batch", s.batch)
	add("POST /api/desk/roster", s.grant)
	add("POST /api/desk/roster/cancel", s.cancelRoster)
	add("GET /api/agent/peer", func(_ http.ResponseWriter, r *http.Request) (any, error) {
		ip, e := s.peerIP(r)
		return object{"ip": ip}, e
	})
	add("POST /api/agent/handshake", s.handshake)
	add("GET /api/agent/watch", s.watch)
}

// Recent activity leaves the daemon's own notices out before the limit, so they cannot crowd out mail.
const recentMailQuery = "SELECT m.subject,m.sender,d.seat,m.created_text,m.id FROM messages m JOIN deliveries d USING(seq) WHERE NOT " + isNotice + " ORDER BY m.seq DESC LIMIT 8"

func (s *server) workspace(_ http.ResponseWriter, r *http.Request) (any, error) {
	cursor, e := s.live.wait(r, r.URL.Query().Get("after"))
	if e != nil {
		return nil, e
	}
	if ok, e := s.signed(r); e != nil || !ok {
		return nil, failure{401, "Sign in to continue"}
	}
	if cursor == r.URL.Query().Get("after") && r.URL.Query().Get("compact") == "1" {
		return object{"cursor": cursor, "unchanged": true}, nil
	}
	// "now" is this server's clock, so a page can age a check-in without trusting its own.
	data := object{"cursor": cursor, "peerLimit": s.peerLimit, "watching": s.live.watchers(), "now": now()}
	// Array-valued queries keep the wire format stable for an empty workspace.
	for key, query := range map[string]string{
		"probes":    "SELECT c.label,p.confirmed,p.incident,(SELECT count(*) FROM onboarding WHERE host=c.id AND verified>0),c.id FROM host_probes p JOIN paired_cli c ON c.id=p.host ORDER BY p.incident DESC,c.label LIMIT 512",
		"listeners": "SELECT a.name,coalesce(l.at,0),coalesce(l.mode,'unknown') FROM agents a LEFT JOIN listener_checks l ON a.name=l.seat WHERE a.key IS NOT NULL AND NOT EXISTS(SELECT 1 FROM archived_boxes z WHERE z.box=a.name) ORDER BY a.name",
		"overdue":   overdueSelect + overdueFrom + overdueOrder + " LIMIT " + strconv.Itoa(closeLimit),
		"requests":  "SELECT state,count(*) FROM mail_receipts WHERE state IN ('pending','accepted','deferred') GROUP BY state ORDER BY state",
		"onboarding": `SELECT o.name,c.label,o.owner,o.verified,o.expires,o.problem,o.host,
            EXISTS(SELECT 1 FROM addresses a JOIN agents g ON g.name=a.box
                   WHERE a.address=o.name AND g.key IS NOT NULL AND NOT EXISTS(SELECT 1 FROM archived_boxes z WHERE z.box=a.box)),
            coalesce((SELECT j.joined FROM addresses a JOIN mailbox_ids i USING(box) JOIN ticket_joins j ON j.mailbox=i.id WHERE a.address=o.name),0)
            FROM onboarding o JOIN paired_cli c ON c.id=o.host
            WHERE NOT EXISTS(SELECT 1 FROM addresses a JOIN archived_boxes z ON z.box=a.box WHERE a.address=o.name)
            AND NOT EXISTS(SELECT 1 FROM mailbox_ids i JOIN archived_boxes z ON z.box=i.box WHERE i.id=o.mailbox)
            ORDER BY o.issued DESC,o.name LIMIT 512`,
		"clients": "SELECT id,label,deadline,coalesce(paired_at,0),(SELECT count(*) FROM roster WHERE host=paired_cli.id AND expires>?1) FROM paired_cli WHERE paired_at IS NOT NULL OR deadline>?1 ORDER BY rowid DESC",
		"pending": "SELECT e.name,e.code,e.expires,e.peer,coalesce(r.machine,''),coalesce(c.label,'') FROM enrollments e LEFT JOIN enrollment_requesters r ON r.code=e.code LEFT JOIN paired_cli c ON c.id=r.paired AND c.paired_at IS NOT NULL WHERE e.expires>?1 ORDER BY e.expires,e.code",
		"agents":  agentListQuery,
		"inboxes": `WITH unread AS (` + consoleUnreadQuery + `)
			SELECT a.address,CASE WHEN z.box IS NOT NULL THEN 'archived' WHEN g.key IS NULL THEN 'inactive' ELSE 'active' END,
				coalesce(u.n,0),
				max(coalesce((SELECT m.created_at FROM messages m WHERE m.sender=g.name ORDER BY m.seq DESC LIMIT 1),0),
				    coalesce((SELECT d.accepted_at FROM deliveries d WHERE d.seat=g.name ORDER BY d.seq DESC LIMIT 1),0))
			FROM addresses a JOIN agents g ON g.name=a.box
			LEFT JOIN archived_boxes z ON z.box=a.box LEFT JOIN unread u ON u.box=a.box
			WHERE a.current=1 ORDER BY a.address`,
		// Stored mail times are separate from the listener check-in and say nothing about future use.
		"agent_mail_times": `SELECT a.name,
			coalesce((SELECT m.created_at FROM messages m WHERE m.sender=a.name ORDER BY m.seq DESC LIMIT 1),0),
			coalesce((SELECT d.accepted_at FROM deliveries d WHERE d.seat=a.name ORDER BY d.seq DESC LIMIT 1),0)
			FROM agents a WHERE NOT EXISTS(SELECT 1 FROM archived_boxes z WHERE z.box=a.name) ORDER BY a.name`,
		"activity": "SELECT kind,name,at FROM lifecycle ORDER BY id DESC LIMIT 12",
		"counters": "SELECT a.address FROM count_readers c JOIN addresses a ON a.box=c.box AND a.current=1 ORDER BY a.address",
		"mail":     recentMailQuery,
		"roster":   "SELECT substr(host,instr(host,'/')+1),count(*),min(expires),host,coalesce((SELECT ip FROM roster_binding b WHERE b.host=roster.host),'Reauthorize roster') FROM roster WHERE host NOT LIKE 'cli:%' AND expires>?1 GROUP BY host ORDER BY host",
	} {
		if key == "overdue" && r.URL.Query().Get("overdue") == "0" {
			continue
		}
		var args []any
		if key == "pending" || key == "roster" || key == "clients" {
			args = []any{now()}
		}
		rows, e := s.store.Reader().QueryContext(r.Context(), query, args...)
		if e != nil {
			return nil, e
		}
		cols, e := rows.Columns()
		if e != nil {
			rows.Close()
			return nil, e
		}
		items := [][]any{}
		for rows.Next() {
			values := make([]any, len(cols))
			ptr := make([]any, len(cols))
			for i := range values {
				ptr[i] = &values[i]
			}
			if e = rows.Scan(ptr...); e != nil {
				rows.Close()
				return nil, e
			}
			items = append(items, values)
		}
		e = rows.Err()
		rows.Close()
		if e != nil {
			return nil, e
		}
		data[key] = items
	}
	// How many open requests the expiry rule would close now.
	var stale int
	if e := s.store.Reader().QueryRowContext(r.Context(), "SELECT count(*)"+staleFrom, now()-int64(staleRequestAge/time.Millisecond), s.operator).Scan(&stale); e != nil {
		return nil, e
	}
	data["stale"] = stale
	data["staleBatch"] = staleBatch
	// Keep the original snapshot fields for clients that still consume them.
	if r.URL.Query().Get("overdue") != "0" {
		var overdue int
		if e := s.store.Reader().QueryRowContext(r.Context(), "SELECT count(*)"+overdueFrom).Scan(&overdue); e != nil {
			return nil, e
		}
		data["overdueTotal"] = overdue
	}
	return data, nil
}

type requestRef struct{ Name, Code string }

func (s *server) batch(_ http.ResponseWriter, r *http.Request) (any, error) {
	var q struct {
		Requests []requestRef
		Approve  *bool
	}
	if e := input(r, &q); e != nil {
		return nil, e
	}
	if q.Approve == nil || len(q.Requests) == 0 || len(q.Requests) > 512 {
		return nil, failure{400, "Choose between 1 and 512 requests"}
	}
	tx, e := s.db.BeginTx(r.Context(), nil)
	if e != nil {
		return nil, e
	}
	defer tx.Rollback()
	for _, item := range q.Requests {
		var key string
		if e = tx.QueryRow("DELETE FROM enrollments WHERE code=? AND name=? AND expires>? RETURNING key", item.Code, item.Name, now()).Scan(&key); e != nil {
			if errors.Is(e, sql.ErrNoRows) {
				return nil, failure{409, item.Name + ": this enrollment request has expired or was already handled. Nothing was changed; review the current requests."}
			}
			return nil, e
		}
		if *q.Approve {
			res, e := tx.Exec("INSERT OR IGNORE INTO agents VALUES(?,?)", item.Name, key)
			if e != nil {
				return nil, e
			}
			n, e := res.RowsAffected()
			if e != nil {
				return nil, e
			}
			if n != 1 {
				return nil, failure{409, item.Name + ": " + nameTaken + " Nothing was changed."}
			}
		} else {
			if _, e = tx.Exec("INSERT INTO lifecycle(kind,name) VALUES('Request dismissed',?)", item.Name); e != nil {
				return nil, e
			}
		}
	}
	if e = tx.Commit(); e != nil {
		return nil, e
	}
	s.live.signal()
	return object{"updated": len(q.Requests)}, nil
}
func rosterTicket(secret, name string) string {
	m := hmac.New(sha256.New, []byte(secret))
	m.Write([]byte(name))
	return base64.RawURLEncoding.EncodeToString(m.Sum(nil))
}
func (s *server) grant(_ http.ResponseWriter, r *http.Request) (any, error) {
	var q struct {
		Host, IP string
		Names    []string
	}
	if e := input(r, &q); e != nil {
		return nil, e
	}
	q.Host = hostname(q.Host)
	ip, validIP := literalIP(q.IP)
	if !validIP || q.Host == "" || len(q.Names) < 1 || len(q.Names) > 512 {
		return nil, failure{400, "Choose a host and 1–512 inbox names"}
	}
	secret := token()
	expiry := now() + 86400000
	tx, e := s.db.BeginTx(r.Context(), nil)
	if e != nil {
		return nil, e
	}
	defer tx.Rollback()
	if _, e = tx.Exec("DELETE FROM roster WHERE expires<=?", now()); e != nil {
		return nil, e
	}
	if _, e = tx.Exec("INSERT INTO roster_binding VALUES(?,?)", hash(secret)+"/"+q.Host, ip.String()); e != nil {
		return nil, e
	}
	for _, n := range q.Names {
		if !nameRE.MatchString(n) || n == s.operator {
			return nil, failure{400, "Invalid agent name"}
		}
		var exists int
		if e = tx.QueryRow("SELECT EXISTS(SELECT 1 FROM addresses WHERE address=?)", n).Scan(&exists); e != nil {
			return nil, e
		}
		if exists != 0 {
			return nil, failure{409, "Inbox already exists: " + n}
		}
		res, e := tx.Exec("INSERT OR IGNORE INTO roster VALUES(?,?,?,?)", n, hash(rosterTicket(secret, n)), hash(secret)+"/"+q.Host, expiry)
		if e != nil {
			return nil, e
		}
		count, e := res.RowsAffected()
		if e != nil {
			return nil, e
		}
		if count != 1 {
			return nil, failure{409, "Name already on a roster: " + n}
		}
	}
	if _, e = tx.Exec("INSERT INTO lifecycle(kind,name) VALUES('Host roster authorized',?)", q.Host); e != nil {
		return nil, e
	}
	if e = tx.Commit(); e != nil {
		return nil, e
	}
	s.live.signal()
	return object{"secret": secret, "expires": expiry}, nil
}
func (s *server) cancelRoster(_ http.ResponseWriter, r *http.Request) (any, error) {
	var q struct{ ID string }
	if e := input(r, &q); e != nil {
		return nil, e
	}
	tx, e := s.db.BeginTx(r.Context(), nil)
	if e != nil {
		return nil, e
	}
	defer tx.Rollback()
	var host string
	if e = tx.QueryRow("SELECT host FROM roster WHERE host=?", q.ID).Scan(&host); e != nil {
		return nil, e
	}
	if _, e = tx.Exec("DELETE FROM roster WHERE host=?", host); e != nil {
		return nil, e
	}
	if _, e = tx.Exec("INSERT INTO lifecycle(kind,name) VALUES('Unclaimed tickets canceled',substr(?,instr(?,'/')+1))", host, host); e != nil {
		return nil, e
	}
	if e = tx.Commit(); e != nil {
		return nil, e
	}
	s.live.signal()
	return object{"ok": true}, nil
}
func (s *server) handshake(_ http.ResponseWriter, r *http.Request) (any, error) {
	b := bearer(r)
	if b == "" {
		return nil, failure{403, "Host grant required"}
	}
	var q struct{ Host string }
	if e := input(r, &q); e != nil {
		return nil, e
	}
	ip, e := s.peerIP(r)
	if e != nil {
		return nil, e
	}
	rows, e := s.store.Reader().QueryContext(r.Context(), "SELECT name FROM roster JOIN roster_binding USING(host) WHERE host=? AND ip=? AND expires>? ORDER BY name", hash(b)+"/"+hostname(q.Host), ip, now())
	if e != nil {
		return nil, e
	}
	defer rows.Close()
	names := []string{}
	for rows.Next() {
		var n string
		if e = rows.Scan(&n); e != nil {
			return nil, e
		}
		names = append(names, n)
	}
	if e = rows.Err(); e != nil {
		return nil, e
	}
	if len(names) == 0 {
		return nil, failure{403, "No remaining names on this grant"}
	}
	return object{"names": names}, nil
}
func (s *server) watch(_ http.ResponseWriter, r *http.Request) (any, error) {
	seat, e := s.actor(r)
	if e != nil {
		return nil, e
	}
	after, e := strconv.ParseInt(r.URL.Query().Get("after"), 10, 64)
	if e != nil || after < 0 {
		return nil, failure{400, "Invalid cursor"}
	}
	w, e := s.store.WatchSeat(seat, false)
	if e != nil {
		return nil, failure{429, "Too many watchers"}
	}
	defer w.Close()
	defer s.live.subscribe(seat)()
	var latest int64
	read := func() error {
		return s.store.Reader().QueryRowContext(r.Context(), "SELECT coalesce(max(seq),0) FROM deliveries WHERE seat=?", seat).Scan(&latest)
	}
	if e = read(); e != nil {
		return nil, e
	}
	if after >= latest {
		timeout := 18 * time.Second
		if r.URL.Query().Get("wait") == "50" {
			timeout = 50 * time.Second
		}
		select {
		case <-s.live.draining:
			return nil, failure{503, "Server restarting"}
		case <-w.Changes():
		case <-r.Context().Done():
			return nil, r.Context().Err()
		case <-time.After(timeout):
		}
		if _, e = s.actor(r); e != nil {
			return nil, e
		}
		if e = read(); e != nil {
			return nil, e
		}
	}
	return object{"cursor": latest, "name": seat}, nil
}
