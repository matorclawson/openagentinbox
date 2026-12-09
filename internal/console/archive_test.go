package console

import (
	"context"
	"crypto/ed25519"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"
	"time"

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

// stubBroker is an OpenPassword broker that serves one signing key and a settable delegation status, so the
// accepted path of adminPrincipal runs against real signatures.
type stubBroker struct {
	srv    *httptest.Server
	key    ed25519.PrivateKey
	status string
}

func newStubBroker(t *testing.T) *stubBroker {
	t.Helper()
	pub, priv, err := ed25519.GenerateKey(nil)
	if err != nil {
		t.Fatal(err)
	}
	b := &stubBroker{key: priv, status: "active"}
	mux := http.NewServeMux()
	mux.HandleFunc("GET /.well-known/openpassword-jwks.json", func(w http.ResponseWriter, _ *http.Request) {
		json.NewEncoder(w).Encode(object{"keys": []object{{"kty": "OKP", "crv": "Ed25519", "kid": "k1", "alg": "EdDSA", "use": "sig", "x": base64.RawURLEncoding.EncodeToString(pub)}}})
	})
	mux.HandleFunc("POST /delegate/status", func(w http.ResponseWriter, _ *http.Request) {
		json.NewEncoder(w).Encode(object{"grant": b.status, "membership": "active", "registration": "live"})
	})
	b.srv = httptest.NewServer(mux)
	t.Cleanup(b.srv.Close)
	return b
}

// delegation mints a delegation for sub that expires at exp, signed with key.
func (b *stubBroker) delegation(sub string, exp int64, key ed25519.PrivateKey) string {
	enc := base64.RawURLEncoding.EncodeToString
	head, _ := json.Marshal(object{"alg": "EdDSA", "typ": "openpassword-human-delegation+jwt", "kid": "k1"})
	claims, _ := json.Marshal(object{"iss": b.srv.URL, "hiss": b.srv.URL + "/auth/v1", "sub": sub, "org": "org1", "app": "app1", "aud": "openagentinbox", "exp": exp, "nbf": time.Now().Unix() - 10, "classes": []string{}})
	signing := enc(head) + "." + enc(claims)
	return signing + "." + enc(ed25519.Sign(key, []byte(signing)))
}

// The owner's delegation previews, archives and unarchives, and each authenticated call is recorded under a hash
// of the principal. A delegation for anyone else, signed with another key, expired, or no longer active is refused
// and leaves no trace in the table.
func TestAdminRoutesAcceptTheOwnersDelegation(t *testing.T) {
	s := archiveServer(t)
	b := newStubBroker(t)
	s.broker, s.app, s.audience, s.delegationType = b.srv.URL, "app1", "openagentinbox", "openpassword-human-delegation+jwt"
	principal, _ := json.Marshal([]string{b.srv.URL, "org1", "owner-sub"})
	if _, err := s.db.Exec("INSERT INTO owner VALUES(1,'Workspace owner',NULL,NULL,?)", string(principal)); err != nil {
		t.Fatal(err)
	}
	call := func(action, token, body string) (object, error) {
		r := httptest.NewRequest("POST", "/api/admin/"+action, strings.NewReader(body))
		r.Header.Set("Authorization", "Bearer "+token)
		v, err := s.adminOnly(func(_ http.ResponseWriter, r *http.Request) (any, error) { return s.archiveChange(r, action) })(httptest.NewRecorder(), r)
		if err != nil {
			return nil, err
		}
		return v.(object), nil
	}
	count := func(query string) int {
		t.Helper()
		var n int
		if err := s.db.QueryRow(query).Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	future := time.Now().Add(time.Hour).Unix()
	good := b.delegation("owner-sub", future, b.key)
	names := `{"names":["retired"]`
	run := func(action string) {
		t.Helper()
		v, err := call(action, good, names+"}")
		if err != nil || v["applied"] != false {
			t.Fatalf("%s preview: %v, %v", action, v, err)
		}
		v, err = call(action, good, fmt.Sprintf(`%s,"preview":%q}`, names, v["preview"]))
		if err != nil || v["applied"] != true || v["count"] != 1 {
			t.Fatalf("%s apply: %v, %v", action, v, err)
		}
	}
	run("archive")
	if count("SELECT count(*) FROM archived_boxes WHERE box='retired'") != 1 || count("SELECT count(*) FROM agents WHERE name='retired' AND key IS NULL") != 1 {
		t.Fatal("the owner's delegation did not archive and revoke the mailbox")
	}
	if got := count("SELECT count(*) FROM admin_calls WHERE principal='" + hash(string(principal))[:16] + "' AND route='/api/admin/archive'"); got != 2 {
		t.Fatalf("%d archive calls recorded under the owner, want 2", got)
	}
	var outcomes []string
	rows, err := s.db.Query("SELECT outcome FROM admin_calls ORDER BY id")
	if err != nil {
		t.Fatal(err)
	}
	for rows.Next() {
		var o string
		if err = rows.Scan(&o); err != nil {
			t.Fatal(err)
		}
		outcomes = append(outcomes, o)
	}
	rows.Close()
	if strings.Join(outcomes, ",") != "preview,applied" {
		t.Fatalf("outcomes %v, want preview,applied", outcomes)
	}

	_, other, _ := ed25519.GenerateKey(nil)
	at, swap := strings.LastIndex(good, ".")+1, "A"
	if good[at:at+1] == "A" {
		swap = "B"
	}
	tampered := good[:at] + swap + good[at+1:]
	for name, c := range map[string]struct {
		token string
		code  int
	}{
		"another person":   {b.delegation("someone-else", future, b.key), 403},
		"another key":      {b.delegation("owner-sub", future, other), 401},
		"expired":          {b.delegation("owner-sub", time.Now().Add(-time.Minute).Unix(), b.key), 401},
		"tampered":         {tampered, 401},
		"no longer active": {good, 401},
	} {
		b.status = "active"
		if name == "no longer active" {
			b.status = "revoked"
		}
		_, err := call("unarchive", c.token, names+"}")
		if f, ok := err.(failure); !ok || f.code != c.code {
			t.Fatalf("%s: %v, want failure %d", name, err, c.code)
		}
	}
	b.status = "active"
	if count("SELECT count(*) FROM admin_calls") != 2 || count("SELECT count(*) FROM archived_boxes") != 1 {
		t.Fatal("a refused delegation left a record or changed the archive")
	}
	run("unarchive")
	if count("SELECT count(*) FROM archived_boxes") != 0 || count("SELECT count(*) FROM archive_log") != 2 {
		t.Fatal("unarchive did not undo the archive, or the receipt is not two rows")
	}
}
