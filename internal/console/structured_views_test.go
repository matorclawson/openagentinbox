package console

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
)

// A fresh-key resend leaves a redelivery copy for the exporter. The exporter exports both with their metadata; the
// sender's own views (sent list, sent status, outstanding, own export, daily count) show only the original.
func TestRedeliveryCopyIsHiddenFromTheSenderAndExported(t *testing.T) {
	f := newStructuredFixture(t)
	first, err := f.send(req(goodView, uuid.NewString()))
	if err != nil {
		t.Fatal(err)
	}
	again, err := f.send(req(goodView, uuid.NewString()))
	if err != nil || again != first {
		t.Fatalf("resend answered %q %v, want the original %q", again, err, first)
	}
	if n := f.one("SELECT count(*) FROM structured_messages WHERE redelivery=1"); n != 1 {
		t.Fatalf("redelivery rows: %d", n)
	}
	ctx := context.Background()
	mine, err := f.s.store.ExportItems(ctx, "writer", "", "", 1<<20)
	if err != nil || len(mine) != 1 || mine[0].ID != first {
		t.Fatalf("sender export: %+v %v", mine, err)
	}
	all, err := f.s.store.ExportItems(ctx, "ledger-export", "", "", 1<<20)
	if err != nil || len(all) != 2 {
		t.Fatalf("exporter export: %d %v", len(all), err)
	}
	redeliveries := 0
	for _, it := range all {
		if it.Kind != "design" || it.RecordRef == nil || *it.RecordRef != "d1" || it.SchemaVersion == nil || *it.SchemaVersion != 1 || it.BodySHA256 == nil || it.RequestDigest == nil {
			t.Fatalf("fields: %+v", it)
		}
		if it.Verified {
			t.Fatalf("the daemon never verifies a structured claim: %+v", it)
		}
		if it.Redelivery {
			redeliveries++
		}
	}
	if redeliveries != 1 {
		t.Fatalf("redeliveries in export: %d", redeliveries)
	}
	if n, err := f.s.store.SentToday("writer", "ledger-export", -1, time.Now().Add(-24*time.Hour)); err != nil || n != 1 {
		t.Fatalf("SentToday %d %v", n, err)
	}
	if c, found, err := f.s.store.SentBy("writer", first); err != nil || !found || len(c) != 1 {
		t.Fatalf("SentBy %v %v %v", c, found, err)
	}
	var redID string
	if err := f.s.db.QueryRow("SELECT m.id FROM structured_messages s JOIN messages m USING(seq) WHERE s.redelivery=1").Scan(&redID); err != nil {
		t.Fatal(err)
	}
	if _, found, _ := f.s.store.SentBy("writer", redID); found {
		t.Fatal("the redelivery copy is visible to its sender")
	}
	// the sender's sent thread heads do not count the copy either (the copy is its own thread: no row at all)
	if n := f.one("SELECT count(*) FROM thread_heads WHERE box='writer' AND folder='sent'"); n != 1 {
		t.Fatalf("sender sent thread heads: %d, want the original only", n)
	}
	if n := f.one("SELECT count(*) FROM thread_heads WHERE box='ledger-export' AND folder='inbox'"); n != 2 {
		t.Fatalf("exporter inbox thread heads: %d", n)
	}
}

// A note exports the same fields with defaults: kind "note", nulls, redelivery false, verified false.
func TestExportShowsStructuredFieldsOnANote(t *testing.T) {
	f := newStructuredFixture(t)
	if _, err := f.send(`{"to":"ledger-export","subject":"S","key":"` + uuid.NewString() + `","body":"plain"}`); err != nil {
		t.Fatal(err)
	}
	items, err := f.s.store.ExportItems(context.Background(), "ledger-export", "", "", 1<<20)
	if err != nil || len(items) != 1 {
		t.Fatalf("%v %v", items, err)
	}
	raw, _ := json.Marshal(items[0])
	var m map[string]any
	json.Unmarshal(raw, &m)
	for k, want := range map[string]any{"kind": "note", "schema_version": nil, "record_ref": nil, "body_sha256": nil, "request_digest": nil, "redelivery": false, "verified": false} {
		got, present := m[k]
		if !present || got != want {
			t.Fatalf("%s = %v (present %v), want %v", k, got, present, want)
		}
	}
}

func (f *structuredFixture) routed(path, secret string) (int, string) {
	f.t.Helper()
	m := http.NewServeMux()
	f.s.routes(m)
	r := httptest.NewRequest("GET", path, nil)
	r.Header.Set("Authorization", "Bearer "+secret)
	w := httptest.NewRecorder()
	m.ServeHTTP(w, r)
	return w.Code, w.Body.String()
}

// Through the real mux: the sender's sent list pages over originals only, and the thread, outline, zoom and search
// views of a redelivery copy show the sender nothing, while the exporter still reads the copy.
func TestSenderThreadViewsNeverShowARedeliveryCopy(t *testing.T) {
	f := newStructuredFixture(t)
	if _, err := f.s.db.Exec("CREATE INDEX IF NOT EXISTS message_sent_time ON messages(created_at,seq)"); err != nil { // made at server start
		t.Fatal(err)
	}
	exporter := token()
	if _, err := f.s.db.Exec("UPDATE agents SET key=? WHERE name='ledger-export'", hash(exporter)); err != nil {
		t.Fatal(err)
	}
	const records = 45 // more than one page of 40
	view := func(i int) string {
		return fmt.Sprintf(`{"kind":"design","schema_version":1,"record_ref":"d%d","repo":"a/b","path":"p.md","body":"hello","design_status":"DRAFT"}`, i)
	}
	originals := map[string]bool{}
	for i := 0; i < records; i++ {
		id, err := f.send(req(view(i), uuid.NewString()))
		if err != nil {
			t.Fatal(err)
		}
		originals[id] = true
		if again, err := f.send(req(view(i), uuid.NewString())); err != nil || again != id {
			t.Fatalf("resend %d answered %q %v", i, again, err)
		}
	}
	copies := map[string]string{} // id -> thread root
	rows, err := f.s.db.Query("SELECT m.id,t.root FROM structured_messages s JOIN messages m USING(seq) JOIN thread_members t USING(seq) WHERE s.redelivery=1")
	if err != nil {
		t.Fatal(err)
	}
	for rows.Next() {
		var id, root string
		rows.Scan(&id, &root)
		copies[id] = root
	}
	rows.Close()
	if len(copies) != records {
		t.Fatalf("copies: %d", len(copies))
	}
	noCopy := func(what, body string) {
		t.Helper()
		for id := range copies {
			if strings.Contains(body, id) {
				t.Fatalf("%s shows a redelivery copy %s: %s", what, id, body)
			}
		}
	}
	// pages of the sent list: every original once, no copy, and the cursor ends
	seen := map[string]bool{}
	path := "/api/agent/threads?folder=sent"
	pages := 0
	for path != "" {
		code, body := f.routed(path, f.secret)
		if code != 200 {
			t.Fatalf("%s: %d %s", path, code, body)
		}
		noCopy("sent list", body)
		var page struct {
			Rows []struct {
				ID string `json:"id"`
			} `json:"rows"`
			Next any `json:"next"`
		}
		if err := json.Unmarshal([]byte(body), &page); err != nil {
			t.Fatal(err)
		}
		for _, r := range page.Rows {
			if seen[r.ID] {
				t.Fatalf("original %s listed twice", r.ID)
			}
			seen[r.ID] = true
		}
		pages++
		if page.Next == nil {
			path = ""
		} else {
			path = fmt.Sprintf("/api/agent/threads?folder=sent&before=%v", page.Next)
		}
	}
	if len(seen) != records || pages != 2 {
		t.Fatalf("listed %d originals in %d pages, want %d in 2", len(seen), pages, records)
	}
	// the views of one copy's thread, and a search
	var copyID, root string
	for copyID, root = range copies {
		break
	}
	start := time.Now().Add(-time.Hour).UnixMilli()
	for _, p := range []string{"/api/agent/threads/" + root + "?folder=sent", "/api/agent/threads/" + root + "?outline=summary", "/api/agent/threads/" + root + "?outline=months", "/api/agent/threads/" + root + "?zoom=month&start=" + fmt.Sprint(start)} {
		code, body := f.routed(p, f.secret)
		if code != 200 {
			t.Fatalf("sender %s: %d %s", p, code, body)
		}
		noCopy(p, body)
		// the same request as the exporter is the positive control: it is served and counts the copy
		code, ebody := f.routed(p, exporter)
		if code != 200 || strings.Contains(ebody, `"rows":[]`) || strings.Contains(ebody, `"items":[]`) || strings.Contains(ebody, `"inbox_count":0`) {
			t.Fatalf("exporter %s: %d %s", p, code, ebody)
		}
	}
	if code, body := f.routed("/api/agent/threads/"+root+"?outline=summary", f.secret); code != 200 || !strings.Contains(body, `"inbox_count":0`) || !strings.Contains(body, `"sent_count":0`) {
		t.Fatalf("sender summary counts the copy: %s", body)
	}
	if code, body := f.routed("/api/agent/threads/"+root+"?outline=months", f.secret); code != 200 || !strings.Contains(body, `"items":[]`) {
		t.Fatalf("sender outline counts the copy: %s", body)
	}
	// search by id: the sender finds the original and not the copy; the exporter finds the copy (the positive control)
	if _, body := f.routed("/api/agent/threads?folder=sent&q="+copyID, f.secret); strings.Contains(body, copyID) {
		t.Fatalf("search finds the copy: %s", body)
	}
	if code, body := f.routed("/api/agent/threads?folder=inbox&q="+copyID, exporter); code != 200 || !strings.Contains(body, copyID) {
		t.Fatalf("the exporter's search does not find the copy: %d %s", code, body)
	}
	if code, body := f.routed("/api/agent/threads/"+root+"?folder=inbox", exporter); code != 200 || !strings.Contains(body, copyID) {
		t.Fatalf("the exporter cannot read the copy: %d %s", code, body)
	}
	var n int
	f.s.db.QueryRow("SELECT count(*) FROM thread_heads WHERE box='writer' AND folder='sent'").Scan(&n)
	if n != records {
		t.Fatalf("sent heads: %d", n)
	}
	// a rebuild of the thread tables does not bring the copies back into the sender's heads
	for _, q := range []string{"DROP TRIGGER thread_message", "DROP TRIGGER thread_delivery", "DROP TRIGGER thread_remove_delivery", "DROP TABLE thread_heads", "DROP TABLE thread_members"} {
		if _, err := f.s.db.Exec(q); err != nil {
			t.Fatal(q, err)
		}
	}
	if err := initThreads(f.s.db); err != nil {
		t.Fatal(err)
	}
	f.s.db.QueryRow("SELECT count(*) FROM thread_heads WHERE box='writer' AND folder='sent'").Scan(&n)
	if n != records {
		t.Fatalf("sent heads after a rebuild: %d", n)
	}
	var total int
	f.s.db.QueryRow("SELECT coalesce(sum(n),0) FROM thread_heads WHERE box='writer' AND folder='sent'").Scan(&total)
	if total != records {
		t.Fatalf("sender sent count after a rebuild: %d", total)
	}
}

// A store whose sent heads still count redelivery copies (made before the compensation existed) is repaired, and a
// second run changes nothing; a store with no copies is untouched.
func TestRepairRedeliveryHeads(t *testing.T) {
	f := newStructuredFixture(t)
	if err := repairRedeliveryHeads(f.s.db); err != nil { // nothing to repair
		t.Fatal(err)
	}
	for i := 0; i < 3; i++ {
		v := fmt.Sprintf(`{"kind":"design","schema_version":1,"record_ref":"d%d","repo":"a/b","path":"p.md","body":"hello","design_status":"DRAFT"}`, i)
		if _, err := f.send(req(v, uuid.NewString())); err != nil {
			t.Fatal(err)
		}
		if _, err := f.send(req(v, uuid.NewString())); err != nil {
			t.Fatal(err)
		}
	}
	heads := func() string {
		rows, err := f.s.db.Query("SELECT box,folder,root,latest,n FROM thread_heads ORDER BY box,folder,root")
		if err != nil {
			t.Fatal(err)
		}
		defer rows.Close()
		var out []string
		for rows.Next() {
			var box, folder, root string
			var latest, n int
			rows.Scan(&box, &folder, &root, &latest, &n)
			out = append(out, fmt.Sprint(box, folder, root, latest, n))
		}
		return strings.Join(out, "\n")
	}
	good := heads()
	// the state before the compensation: the copies counted in the sender's sent heads
	if _, err := f.s.db.Exec(`INSERT INTO thread_heads SELECT m.sender,'sent',t.root,m.seq,1 FROM structured_messages x JOIN messages m USING(seq) JOIN thread_members t USING(seq) WHERE x.redelivery=1`); err != nil {
		t.Fatal(err)
	}
	if heads() == good {
		t.Fatal("the fixture did not inflate the heads")
	}
	for i := 0; i < 2; i++ { // the second run is a no-op
		if err := repairRedeliveryHeads(f.s.db); err != nil {
			t.Fatal(err)
		}
		if got := heads(); got != good {
			t.Fatalf("run %d:\n%s\nwant\n%s", i+1, got, good)
		}
	}
}

// The repair also holds when a copy sits in the same thread as its original, where the stale head has one row with a
// count one too high (a state a send cannot make today, since a structured send takes no replyTo, so it is built here).
func TestRepairRedeliveryHeadsInASharedThread(t *testing.T) {
	f := newStructuredFixture(t)
	first, err := f.send(req(goodView, uuid.NewString()))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := f.send(req(goodView, uuid.NewString())); err != nil {
		t.Fatal(err)
	}
	var copySeq int64
	if err := f.s.db.QueryRow("SELECT seq FROM structured_messages WHERE redelivery=1").Scan(&copySeq); err != nil {
		t.Fatal(err)
	}
	// move the copy into the original's thread and count it in the sender's head, as the old code would have
	for _, q := range []string{
		"DELETE FROM thread_heads WHERE box='writer' AND folder='sent'",
		"UPDATE thread_members SET root='" + first + "' WHERE seq=" + fmt.Sprint(copySeq),
		"INSERT INTO thread_heads SELECT 'writer','sent','" + first + "',max(seq),count(*) FROM thread_members WHERE root='" + first + "'",
	} {
		if _, err := f.s.db.Exec(q); err != nil {
			t.Fatal(q, err)
		}
	}
	var n int
	f.s.db.QueryRow("SELECT n FROM thread_heads WHERE box='writer' AND folder='sent' AND root=?", first).Scan(&n)
	if n != 2 {
		t.Fatalf("the fixture's stale head counts %d, want 2", n)
	}
	for i := 0; i < 2; i++ {
		if err := repairRedeliveryHeads(f.s.db); err != nil {
			t.Fatal(err)
		}
		var latest, seq int64
		if err := f.s.db.QueryRow("SELECT n,latest FROM thread_heads WHERE box='writer' AND folder='sent' AND root=?", first).Scan(&n, &latest); err != nil {
			t.Fatal(err)
		}
		f.s.db.QueryRow("SELECT seq FROM messages WHERE id=?", first).Scan(&seq)
		if n != 1 || latest != seq {
			t.Fatalf("run %d: n=%d latest=%d, want 1 and %d", i+1, n, latest, seq)
		}
	}
}

// The daemon's own start path (openStore, the one Run calls) repairs stale sent heads on a store written by older code,
// and a second start changes nothing.
func TestStartRepairsStaleSentHeads(t *testing.T) {
	path := filepath.Join(t.TempDir(), "console.sqlite")
	start := func() *server {
		s := &server{operator: "operator", dir: filepath.Dir(path)}
		if err := s.openStore(path); err != nil {
			t.Fatal(err)
		}
		return s
	}
	s := start()
	secret := token()
	if _, err := s.db.Exec("INSERT INTO agents VALUES('writer',?),('ledger-export',?)", hash(secret), hash(token())); err != nil {
		t.Fatal(err)
	}
	f := &structuredFixture{t: t, s: s, secret: secret}
	for i := 0; i < 3; i++ {
		v := fmt.Sprintf(`{"kind":"design","schema_version":1,"record_ref":"d%d","repo":"a/b","path":"p.md","body":"hello","design_status":"DRAFT"}`, i)
		for j := 0; j < 2; j++ { // the second is the resend that leaves a copy
			if _, err := f.send(req(v, uuid.NewString())); err != nil {
				t.Fatal(err)
			}
		}
	}
	sentHeads := func(s *server) (n, total int) {
		if err := s.db.QueryRow("SELECT count(*),coalesce(sum(n),0) FROM thread_heads WHERE box='writer' AND folder='sent'").Scan(&n, &total); err != nil {
			t.Fatal(err)
		}
		return
	}
	if n, total := sentHeads(s); n != 3 || total != 3 {
		t.Fatalf("heads before: %d rows, %d messages", n, total)
	}
	// the store as older code left it: the copies counted in the sender's heads
	if _, err := s.db.Exec(`INSERT INTO thread_heads SELECT m.sender,'sent',t.root,m.seq,1 FROM structured_messages x JOIN messages m USING(seq) JOIN thread_members t USING(seq) WHERE x.redelivery=1`); err != nil {
		t.Fatal(err)
	}
	if n, total := sentHeads(s); n != 6 || total != 6 {
		t.Fatalf("the stale store has %d rows, %d messages", n, total)
	}
	s.store.Close()
	for i := 1; i <= 2; i++ { // restart, and restart again
		s = start()
		if n, total := sentHeads(s); n != 3 || total != 3 {
			t.Fatalf("after start %d: %d rows, %d messages", i, n, total)
		}
		// and the sender's thread list, through the mux, shows the three originals only
		f = &structuredFixture{t: t, s: s, secret: secret}
		code, body := f.routed("/api/agent/threads?folder=sent", secret)
		var page struct{ Rows []struct{} }
		if err := json.Unmarshal([]byte(body), &page); err != nil || code != 200 || len(page.Rows) != 3 {
			t.Fatalf("after start %d the sent list has %d rows (%d): %s", i, len(page.Rows), code, body)
		}
		s.store.Close()
	}
}
