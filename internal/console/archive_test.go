package console

import (
	"context"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"

	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

func archiveServer(t *testing.T) *server {
	t.Helper()
	st, err := deliverystore.Open(filepath.Join(t.TempDir(), "mail.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { st.Close() })
	s := &server{store: st, db: st.Writer(), operator: "operator"}
	check := func(err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
	}
	_, err = s.db.Exec(schema + liveSchema + pairSchema + addressSchema + onboardingSchema + trackingSchema + emailSchema)
	check(err)
	check(st.UpgradeConsole(context.Background()))
	check(initThreads(s.db))
	check(initMailSearch(s.db))
	_, err = s.db.Exec("INSERT INTO agents VALUES('retired',?),('keeper',?)", hash(token()), hash(token()))
	check(err)
	return s
}

func archiveCall(s *server, action, body string) (object, error) {
	r := httptest.NewRequest("POST", "/api/admin/"+action, strings.NewReader(body))
	v, err := s.archiveChange(r, action)
	if err != nil {
		return nil, err
	}
	return v.(object), nil
}

func wantFailure(t *testing.T, err error, code int) {
	t.Helper()
	f, ok := err.(failure)
	if !ok || f.code != code {
		t.Fatalf("want failure %d, got %v", code, err)
	}
}

// A preview changes nothing; applying it hides the mailbox and revokes the credential and keeps the mailbox ID,
// the address and every message; archiving again changes nothing; unarchive shows it again without a credential.
func TestArchivePreviewApplyAndUndo(t *testing.T) {
	s := archiveServer(t)
	count := func(q string) (n int) {
		t.Helper()
		if err := s.db.QueryRow(q).Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	listed := func() string {
		t.Helper()
		rs, err := s.db.Query(agentListQuery)
		if err != nil {
			t.Fatal(err)
		}
		defer rs.Close()
		var names []string
		for rs.Next() {
			var address, box string
			var credential bool
			if err = rs.Scan(&address, &credential, &box); err != nil {
				t.Fatal(err)
			}
			names = append(names, address)
		}
		if err = rs.Err(); err != nil {
			t.Fatal(err)
		}
		return strings.Join(names, ",")
	}
	var id string
	if err := s.db.QueryRow("SELECT id FROM mailbox_ids WHERE box='retired'").Scan(&id); err != nil {
		t.Fatal(err)
	}
	if got := listed(); got != "keeper,retired" {
		t.Fatalf("before: listed %q", got)
	}

	preview, err := archiveCall(s, "archive", `{"names":["retired"]}`)
	if err != nil {
		t.Fatal(err)
	}
	rows := preview["rows"].([]object)
	if preview["applied"] != false || preview["count"] != 1 || preview["conflicts"] != 0 || rows[0]["status"] != "will archive" || rows[0]["had_credential"] != true || rows[0]["mailbox_id"] != id {
		t.Fatalf("preview: %v", preview)
	}
	if count("SELECT count(*) FROM archived_boxes")+count("SELECT count(*) FROM archive_log") != 0 || count("SELECT count(*) FROM agents WHERE name='retired' AND key IS NOT NULL") != 1 {
		t.Fatal("a preview changed something")
	}

	applied, err := archiveCall(s, "archive", `{"names":["retired"],"preview":"`+preview["preview"].(string)+`"}`)
	if err != nil {
		t.Fatal(err)
	}
	if applied["applied"] != true || applied["count"] != 1 {
		t.Fatalf("apply: %v", applied)
	}
	if count("SELECT count(*) FROM archived_boxes WHERE box='retired' AND mailbox_id='"+id+"'") != 1 ||
		count("SELECT count(*) FROM agents WHERE name='retired' AND key IS NULL") != 1 ||
		count("SELECT count(*) FROM archive_log WHERE action='archive' AND box='retired' AND mailbox_id='"+id+"' AND had_credential=1") != 1 {
		t.Fatal("the archive was not recorded or the credential not revoked")
	}
	if count("SELECT count(*) FROM mailbox_ids WHERE box='retired' AND id='"+id+"'") != 1 || count("SELECT count(*) FROM addresses WHERE address='retired' AND box='retired' AND current=1") != 1 {
		t.Fatal("the mailbox ID or the address was not kept")
	}
	if got := listed(); got != "keeper" {
		t.Fatalf("after archive: listed %q", got)
	}

	again, err := archiveCall(s, "archive", `{"names":["retired"]}`)
	if err != nil {
		t.Fatal(err)
	}
	if again["count"] != 0 || again["rows"].([]object)[0]["status"] != "already archived" {
		t.Fatalf("second preview: %v", again)
	}
	if _, err = archiveCall(s, "archive", `{"names":["retired"],"preview":"`+again["preview"].(string)+`"}`); err != nil {
		t.Fatal(err)
	}
	if count("SELECT count(*) FROM archive_log") != 1 {
		t.Fatal("archiving an archived mailbox wrote a receipt")
	}

	undo, err := archiveCall(s, "unarchive", `{"names":["retired"]}`)
	if err != nil {
		t.Fatal(err)
	}
	if undo["count"] != 1 || undo["rows"].([]object)[0]["status"] != "will unarchive" {
		t.Fatalf("unarchive preview: %v", undo)
	}
	if _, err = archiveCall(s, "unarchive", `{"names":["retired"],"preview":"`+undo["preview"].(string)+`"}`); err != nil {
		t.Fatal(err)
	}
	if count("SELECT count(*) FROM archived_boxes") != 0 || count("SELECT count(*) FROM archive_log WHERE action='unarchive' AND box='retired'") != 1 {
		t.Fatal("the unarchive was not recorded")
	}
	if count("SELECT count(*) FROM agents WHERE name='retired' AND key IS NULL") != 1 {
		t.Fatal("unarchive brought a credential back")
	}
	if got := listed(); got != "keeper,retired" {
		t.Fatalf("after unarchive: listed %q", got)
	}
	not, err := archiveCall(s, "unarchive", `{"names":["retired"]}`)
	if err != nil {
		t.Fatal(err)
	}
	if not["count"] != 0 || not["rows"].([]object)[0]["status"] != "not archived" {
		t.Fatalf("second unarchive preview: %v", not)
	}
}

func TestArchiveRefusals(t *testing.T) {
	s := archiveServer(t)

	unknown, err := archiveCall(s, "archive", `{"names":["nobody"]}`)
	if err != nil {
		t.Fatal(err)
	}
	if unknown["conflicts"] != 1 || unknown["rows"].([]object)[0]["status"] != "unknown address" {
		t.Fatalf("unknown name: %v", unknown)
	}
	_, err = archiveCall(s, "archive", `{"names":["nobody"],"preview":"`+unknown["preview"].(string)+`"}`)
	wantFailure(t, err, 409)

	// A rename leaves the old address pointing at the same mailbox: only the current address qualifies.
	if _, err = s.db.Exec("UPDATE addresses SET current=0 WHERE address='retired'; INSERT INTO addresses VALUES('renamed','retired',1)"); err != nil {
		t.Fatal(err)
	}
	old, err := archiveCall(s, "archive", `{"names":["retired"]}`)
	if err != nil {
		t.Fatal(err)
	}
	if old["conflicts"] != 1 || old["rows"].([]object)[0]["status"] != "historical alias" {
		t.Fatalf("old alias: %v", old)
	}
	current, err := archiveCall(s, "archive", `{"names":["renamed"]}`)
	if err != nil {
		t.Fatal(err)
	}
	if current["conflicts"] != 0 || current["count"] != 1 {
		t.Fatalf("current alias: %v", current)
	}

	for _, body := range []string{
		`{"names":["operator"]}`,
		`{"names":["keeper","keeper"]}`,
		`{"names":["Not Valid"]}`,
		`{"names":[]}`,
		`{"names":["keeper"],"extra":1}`,
	} {
		_, err = archiveCall(s, "archive", body)
		wantFailure(t, err, 400)
	}

	// A change to a listed mailbox between the preview and the apply asks for a new preview.
	stale, err := archiveCall(s, "archive", `{"names":["keeper"]}`)
	if err != nil {
		t.Fatal(err)
	}
	if _, err = s.db.Exec("INSERT INTO archived_boxes(box,mailbox_id,at) VALUES('keeper','changed',1)"); err != nil {
		t.Fatal(err)
	}
	_, err = archiveCall(s, "archive", `{"names":["keeper"],"preview":"`+stale["preview"].(string)+`"}`)
	wantFailure(t, err, 409)
	var credential int
	if err = s.db.QueryRow("SELECT count(*) FROM agents WHERE name='keeper' AND key IS NOT NULL").Scan(&credential); err != nil || credential != 1 {
		t.Fatalf("a refused apply revoked a credential: %d, %v", credential, err)
	}
}

// Only an OpenPassword delegation for the owner opens the admin routes. These refusals need no broker: a missing
// or malformed delegation is turned away before any request goes out, and nothing is recorded for it.
func TestAdminRoutesRefuseWithoutADelegation(t *testing.T) {
	s := archiveServer(t)
	call := func(authorization string) error {
		r := httptest.NewRequest("POST", "/api/admin/archive", strings.NewReader(`{"names":["retired"]}`))
		if authorization != "" {
			r.Header.Set("Authorization", authorization)
		}
		ran := false
		_, err := s.adminOnly(func(http.ResponseWriter, *http.Request) (any, error) {
			ran = true
			return nil, nil
		})(httptest.NewRecorder(), r)
		if ran {
			t.Fatal("the handler ran without a delegation")
		}
		return err
	}
	wantFailure(t, call("Bearer a.b.c"), 401) // no broker is configured
	s.broker = "http://127.0.0.1:1"           // never reached: every call below is refused first
	for _, authorization := range []string{"", "Basic abc", "Bearer ", "Bearer a.b.c", "Bearer not-a-delegation", "Bearer " + strings.Repeat("a", 8193)} {
		wantFailure(t, call(authorization), 401)
	}
	var recorded int
	if err := s.db.QueryRow("SELECT count(*) FROM admin_calls").Scan(&recorded); err != nil || recorded != 0 {
		t.Fatalf("a refused call was recorded: %d, %v", recorded, err)
	}
}

// The admin routes are bearer-only, so they take no Origin check and never read the owner's browser session; the
// desk routes keep both.
func TestAdminRoutesAreBearerOnly(t *testing.T) {
	s := archiveServer(t)
	s.origin = "http://127.0.0.1:4310"
	if _, err := s.db.Exec("INSERT INTO sessions VALUES(?,?,NULL)", hash("session"), now()+60000); err != nil {
		t.Fatal(err)
	}
	m := http.NewServeMux()
	s.routes(m)
	post := func(path string, signedIn bool) int {
		r := httptest.NewRequest("POST", path, strings.NewReader(`{"names":["retired"]}`))
		if signedIn {
			r.Header.Set("Origin", s.origin)
			r.AddCookie(&http.Cookie{Name: "oai_session", Value: "session"})
		}
		w := httptest.NewRecorder()
		m.ServeHTTP(w, r)
		return w.Code
	}
	for _, path := range []string{"/api/admin/archive", "/api/admin/unarchive"} {
		if got := post(path, false); got != 401 {
			t.Fatalf("%s without an Origin: %d, want 401 (a refused delegation, not an Origin error)", path, got)
		}
		if got := post(path, true); got != 401 {
			t.Fatalf("%s with the owner's session: %d, want 401", path, got)
		}
	}
	if got := post("/api/desk/revoke-batch", false); got != 403 {
		t.Fatalf("a desk route without an Origin: %d, want 403", got)
	}
	var archived int
	if err := s.db.QueryRow("SELECT count(*) FROM archived_boxes").Scan(&archived); err != nil || archived != 0 {
		t.Fatalf("a refused call archived something: %d, %v", archived, err)
	}
}
