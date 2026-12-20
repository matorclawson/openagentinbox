package console

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"

	"github.com/google/uuid"
)

func (f *structuredFixture) send(fields string) (string, error) {
	f.t.Helper()
	r := httptest.NewRequest("POST", "/api/agent/send", strings.NewReader(fields))
	r.Header.Set("Authorization", "Bearer "+f.secret)
	r.Header.Set("Content-Type", "application/json")
	res, err := f.s.send(httptest.NewRecorder(), r)
	if err != nil {
		return "", err
	}
	return res.(object)["id"].(string), nil
}

func (f *structuredFixture) one(query string, args ...any) (n int) {
	f.t.Helper()
	if err := f.s.db.QueryRow(query, args...).Scan(&n); err != nil {
		f.t.Fatal(err)
	}
	return n
}

func (f *structuredFixture) grant(kind string) {
	f.t.Helper()
	if _, err := f.s.db.Exec("INSERT OR IGNORE INTO structured_grants VALUES('writer',?)", kind); err != nil {
		f.t.Fatal(err)
	}
}

func req(view, key string) string {
	return `{"to":"ledger-export","subject":"S","key":"` + key + `","structured":` + view + `}`
}

func sowView(rev int, body string) string {
	return fmt.Sprintf(`{"kind":"sow","schema_version":1,"record_ref":"s1#%d","repo":"a/b","path":"p.md","body":%q,"sow_id":"s1","revision":%d,"status":"OPEN"}`, rev, body, rev)
}

func wantCode(t *testing.T, err error, code int, text string) {
	t.Helper()
	fl, ok := err.(failure)
	if !ok || fl.code != code || !strings.Contains(fl.msg, text) {
		t.Fatalf("got %v, want %d %q", err, code, text)
	}
}

func TestStructuredAcceptStoresIndependentlyComputedMetadata(t *testing.T) {
	f := newStructuredFixture(t)
	id, err := f.send(req(goodView, uuid.NewString()))
	if err != nil {
		t.Fatal(err)
	}
	canon := `{"body":"hello","design_status":"DRAFT","kind":"design","path":"p.md","recipient":"ledger-export","record_ref":"d1","repo":"a/b","schema_version":1}`
	d := sha256.Sum256([]byte(canon))
	b := sha256.Sum256([]byte("hello"))
	var author, kind, ref, sum, dig string
	var redelivery int
	err = f.s.db.QueryRow(`SELECT s.author_seat,s.kind,s.record_ref,s.body_sha256,s.request_digest,s.redelivery FROM structured_messages s JOIN messages m USING(seq) WHERE m.id=?`, id).Scan(&author, &kind, &ref, &sum, &dig, &redelivery)
	if err != nil {
		t.Fatal(err)
	}
	if author != "writer" || kind != "design" || ref != "d1" || redelivery != 0 || sum != hex.EncodeToString(b[:]) || dig != hex.EncodeToString(d[:]) {
		t.Fatalf("stored %q %q %q %q %q %d", author, kind, ref, sum, dig, redelivery)
	}
	// The stored body is the canonical sender view, delivered to the exporter only.
	var body string
	if err := f.s.db.QueryRow("SELECT body FROM messages WHERE id=?", id).Scan(&body); err != nil || !strings.HasPrefix(body, `{"body":"hello","design_status"`) {
		t.Fatalf("stored body %q %v", body, err)
	}
	if n := f.one("SELECT count(*) FROM deliveries d JOIN messages m USING(seq) WHERE m.id=? AND d.seat='ledger-export'", id); n != 1 {
		t.Fatalf("deliveries to the exporter: %d", n)
	}
}

func TestStructuredGrantsAreDefaultDenyAndDoNotPoison(t *testing.T) {
	f := newStructuredFixture(t)
	key := uuid.NewString()
	before := f.state()
	_, err := f.send(req(sowView(1, "x"), key))
	wantCode(t, err, 400, "no grant for sow")
	if f.state() != before || f.one("SELECT count(*) FROM structured_messages") != 0 {
		t.Fatal("a refused send left something behind")
	}
	// The denial reserved neither the key nor the reference: the same send succeeds once granted.
	f.grant("sow")
	if _, err := f.send(req(sowView(1, "x"), key)); err != nil {
		t.Fatalf("after the grant: %v", err)
	}
	// A grant for one kind does not open another.
	_, err = f.send(req(`{"kind":"ruling","schema_version":1,"record_ref":"r1","repo":"a/b","path":"p.md","body":"x","decided_by":"writer"}`, uuid.NewString()))
	wantCode(t, err, 400, "no grant for ruling")
	// Status and design need no grant.
	if _, err := f.send(req(`{"kind":"status","schema_version":1,"record_ref":"st1","repo":"a/b","path":"p.md","body":"x","state":"IDLE"}`, uuid.NewString())); err != nil {
		t.Fatalf("status: %v", err)
	}
}

func TestStructuredRecipientRule(t *testing.T) {
	f := newStructuredFixture(t)
	before := f.state()
	for _, to := range []string{"writer", "operator"} {
		_, err := f.send(`{"to":"` + to + `","subject":"S","key":"` + uuid.NewString() + `","structured":` + goodView + `}`)
		wantCode(t, err, 400, "goes to ledger-export")
	}
	if f.state() != before {
		t.Fatal("a refused send changed the store")
	}
}

func TestStructuredSenderBoundClaims(t *testing.T) {
	f := newStructuredFixture(t)
	f.grant("ruling")
	f.grant("review-final")
	h := strings.Repeat("a", 40)
	d := strings.Repeat("b", 64)
	review := func(seat string) string {
		return `{"kind":"review-final","schema_version":1,"record_ref":"v1","repo":"a/b","path":"p","body":"x","pr":1,"head":"` + h + `","tree":"` + h + `","verdict":"APPROVE","high":0,"medium":0,"low":0,"reviewer_seat":"` + seat + `","vendor":"v","receipt_sha256":"` + d + `"}`
	}
	_, err := f.send(req(review("someone-else"), uuid.NewString()))
	wantCode(t, err, 400, "reviewer_seat is the sender")
	if _, err := f.send(req(review("writer"), uuid.NewString())); err != nil {
		t.Fatalf("own review: %v", err)
	}
	_, err = f.send(req(`{"kind":"ruling","schema_version":1,"record_ref":"r1","repo":"a/b","path":"p","body":"x","decided_by":"architect"}`, uuid.NewString()))
	wantCode(t, err, 400, "ruling grant does not cover this decider")
}

func TestStructuredReplayRedeliveryAndConflict(t *testing.T) {
	f := newStructuredFixture(t)
	key := uuid.NewString()
	first, err := f.send(req(goodView, key))
	if err != nil {
		t.Fatal(err)
	}
	// The same key is a network retry: the stored answer, nothing new.
	again, err := f.send(req(goodView, key))
	if err != nil || again != first || f.one("SELECT count(*) FROM messages") != 1 {
		t.Fatalf("same-key retry: %q %v, messages %d", again, err, f.one("SELECT count(*) FROM messages"))
	}
	// A fresh key with the same record and digest is a recovery resend: answered with the original id, one copy stored.
	fresh := uuid.NewString()
	got, err := f.send(req(goodView, fresh))
	if err != nil || got != first {
		t.Fatalf("fresh-key resend answered %q (%v), want the original %q", got, err, first)
	}
	if n := f.one("SELECT count(*) FROM messages"); n != 2 {
		t.Fatalf("messages after a resend: %d", n)
	}
	if n := f.one("SELECT count(*) FROM structured_messages WHERE redelivery=1 AND original_seq=(SELECT seq FROM messages WHERE id=?)", first); n != 1 {
		t.Fatalf("redelivery rows: %d", n)
	}
	if n := f.one("SELECT count(*) FROM deliveries WHERE seat='ledger-export'"); n != 2 {
		t.Fatalf("the exporter holds %d deliveries, want 2", n)
	}
	// Retrying the fresh key returns the original again and stores nothing.
	got, err = f.send(req(goodView, fresh))
	if err != nil || got != first || f.one("SELECT count(*) FROM messages") != 2 {
		t.Fatalf("fresh-key retry: %q %v", got, err)
	}
	// A changed request under the same record_ref conflicts, and leaves no copy and no key behind.
	before := f.state()
	_, err = f.send(req(strings.Replace(goodView, `"hello"`, `"changed"`, 1), uuid.NewString()))
	wantCode(t, err, 409, "record_conflict")
	if f.state() != before {
		t.Fatal("a conflict changed the store")
	}
}

func TestStructuredSOWRevisions(t *testing.T) {
	f := newStructuredFixture(t)
	f.grant("sow")
	for _, rev := range []int{1, 3} {
		if _, err := f.send(req(sowView(rev, "r"), uuid.NewString())); err != nil {
			t.Fatalf("revision %d: %v", rev, err)
		}
	}
	before := f.state()
	// Revision 2 was never sent under this sow_id, but 3 was, so it is stale.
	_, err := f.send(req(sowView(2, "r"), uuid.NewString()))
	wantCode(t, err, 409, "stale_revision")
	if f.state() != before {
		t.Fatal("a stale revision changed the store")
	}
	// The same reference with changed content conflicts.
	_, err = f.send(req(sowView(1, "different"), uuid.NewString()))
	wantCode(t, err, 409, "record_conflict")
	// An exact resend of an older revision stays valid after a newer one: it is a redelivery, not a stale revision.
	if _, err := f.send(req(sowView(1, "r"), uuid.NewString())); err != nil {
		t.Fatalf("exact resend of an older revision: %v", err)
	}
	if n := f.one("SELECT count(*) FROM structured_messages WHERE redelivery=1"); n != 1 {
		t.Fatalf("redeliveries: %d", n)
	}
	// Another sow_id keeps its own count, starting again at 1.
	other := strings.NewReplacer("s1", "s2").Replace(sowView(1, "r"))
	if _, err := f.send(req(other, uuid.NewString())); err != nil {
		t.Fatalf("another sow starts at 1: %v", err)
	}
}

func TestStructuredRevokedGrantBlocksAResendBeforeTheLookup(t *testing.T) {
	f := newStructuredFixture(t)
	f.grant("sow")
	if _, err := f.send(req(sowView(1, "r"), uuid.NewString())); err != nil {
		t.Fatal(err)
	}
	if _, err := f.s.db.Exec("DELETE FROM structured_grants"); err != nil {
		t.Fatal(err)
	}
	before := f.state()
	_, err := f.send(req(sowView(1, "r"), uuid.NewString()))
	wantCode(t, err, 400, "no grant for sow")
	if f.state() != before {
		t.Fatal("a refused resend stored a copy")
	}
}

func TestStructuredConcurrentSends(t *testing.T) {
	f := newStructuredFixture(t)
	if _, err := f.send(req(goodView, uuid.NewString())); err != nil {
		t.Fatal(err)
	}
	run := func(n int, key func() string) {
		var wg sync.WaitGroup
		errs := make(chan error, n)
		for i := 0; i < n; i++ {
			wg.Add(1)
			go func() {
				defer wg.Done()
				_, err := f.send(req(goodView, key()))
				errs <- err
			}()
		}
		wg.Wait()
		close(errs)
		for err := range errs {
			if err != nil {
				t.Errorf("concurrent send: %v", err)
			}
		}
	}
	shared := uuid.NewString()
	run(8, func() string { return shared })
	if n := f.one("SELECT count(*) FROM messages"); n != 2 {
		t.Fatalf("eight sends under one fresh key stored %d messages, want the original and one copy", n)
	}
	run(8, uuid.NewString)
	if n := f.one("SELECT count(*) FROM messages"); n != 10 {
		t.Fatalf("eight sends under distinct keys stored %d messages, want 10", n)
	}
	if n := f.one("SELECT count(*) FROM structured_messages WHERE redelivery=0"); n != 1 {
		t.Fatalf("%d originals", n)
	}
}

// A refused MCP send leaves nothing behind either, with the same answer as HTTP.
func TestStructuredRefusalsMatchOnMCP(t *testing.T) {
	f := newStructuredFixture(t)
	before := f.state()
	h := f.http(req(sowView(1, "x"), uuid.NewString()))
	m := f.mcp(req(sowView(1, "x"), uuid.NewString()))
	if !strings.Contains(m.text, "no grant for sow") {
		t.Errorf("MCP refusal text %q", m.text)
	}
	m.text = ""
	if h != (outcome{code: 400}) || m != h || f.state() != before {
		t.Fatalf("http %+v, mcp %+v", h, m)
	}
}

// A retry under the same key used to return the stored answer without reaching the grant check.
func TestStructuredRevokedGrantBlocksSameKeyRetryOnBothTransports(t *testing.T) {
	f := newStructuredFixture(t)
	f.grant("sow")
	key := uuid.NewString()
	fields := req(sowView(1, "r"), key)
	if _, err := f.send(fields); err != nil {
		t.Fatal(err)
	}
	if _, err := f.s.db.Exec("DELETE FROM structured_grants"); err != nil {
		t.Fatal(err)
	}
	before := f.state()
	_, err := f.send(fields)
	wantCode(t, err, 400, "no grant for sow")
	if got := f.mcp(fields); got.ok || got.code != 400 || !strings.Contains(got.text, "no grant for sow") {
		t.Errorf("MCP same-key retry after revocation: %+v", got)
	}
	// A fresh key is refused the same way on MCP.
	if got := f.mcp(req(sowView(1, "r"), uuid.NewString())); got.ok || got.code != 400 || !strings.Contains(got.text, "no grant for sow") {
		t.Errorf("MCP fresh-key resend after revocation: %+v", got)
	}
	if f.state() != before {
		t.Fatal("a refused retry changed the store")
	}
	// Granted again, the same key returns its stored answer once more.
	f.grant("sow")
	if _, err := f.send(fields); err != nil {
		t.Fatalf("after re-granting: %v", err)
	}
}

// The credential in the accepting transaction must be the one the request authenticated with, not any current key.
func TestStructuredCredentialRotationAtTheTransactionBoundary(t *testing.T) {
	f := newStructuredFixture(t)
	q := &sendFields{}
	raw := []byte(`{"to":"ledger-export","subject":"S","key":"` + uuid.NewString() + `","structured":` + goodView + `}`)
	q.Structured = json.RawMessage(goodView)
	plan, err := structuredRequest(q, raw, "writer", hash(f.secret))
	if err != nil {
		t.Fatal(err)
	}
	// Rotated after the request was authenticated and before the transaction ran.
	if _, err := f.s.db.Exec("UPDATE agents SET key=? WHERE name='writer'", hash(token())); err != nil {
		t.Fatal(err)
	}
	inTx := func() error {
		tx, err := f.s.db.Begin()
		if err != nil {
			t.Fatal(err)
		}
		defer tx.Rollback() // the store has one writer, so each check ends before the next change
		return plan.authorize(tx)
	}
	wantCode(t, inTx(), 401, "Invalid agent credential")
	// Revoked outright, the same.
	if _, err := f.s.db.Exec("UPDATE agents SET key=NULL WHERE name='writer'"); err != nil {
		t.Fatal(err)
	}
	wantCode(t, inTx(), 401, "Invalid agent credential")
}

// The operator sends on the desk routes with no agent credential; the check there is the grant alone.
func TestStructuredDeskSendKeepsTheDeskAuthorizationPath(t *testing.T) {
	f := newStructuredFixture(t)
	desk := func(view string) error {
		r := httptest.NewRequest("POST", "/api/desk/send", strings.NewReader(req(view, uuid.NewString())))
		r.Header.Set("Content-Type", "application/json")
		_, err := f.s.send(httptest.NewRecorder(), r)
		return err
	}
	if err := desk(goodView); err != nil {
		t.Fatalf("operator, a kind that needs no grant: %v", err)
	}
	wantCode(t, desk(sowView(1, "r")), 400, "no grant for sow")
	if _, err := f.s.db.Exec("INSERT INTO structured_grants VALUES('operator','sow')"); err != nil {
		t.Fatal(err)
	}
	if err := desk(sowView(1, "r")); err != nil {
		t.Fatalf("operator with a grant: %v", err)
	}
}

// A revocation or a rotation that lands after the request authenticated and before the accepting transaction, on the
// real send path of both transports. The send is refused with the reason for that change, no answer is returned and
// nothing is written, for a key that was accepted, for a fresh key of a record that exists (which would be a
// redelivery) and for a fresh key of a record nobody has sent (a first insertion).
func TestStructuredRevocationAtTheAcceptBoundaryOnRealSends(t *testing.T) {
	type change struct {
		name string
		do   func(f *structuredFixture) error
		code int
		text string
	}
	exec := func(query string, args ...any) func(f *structuredFixture) error {
		return func(f *structuredFixture) error {
			res, err := f.s.db.Exec(query, args...)
			if err != nil {
				return err
			}
			if n, _ := res.RowsAffected(); n == 0 {
				return fmt.Errorf("%q changed no row", query)
			}
			return nil
		}
	}
	changes := []change{
		{"grant revoked", exec("DELETE FROM structured_grants"), 400, "no grant for sow"},
		{"credential rotated", exec("UPDATE agents SET key=? WHERE name='writer'", hash(token())), 401, "Invalid agent credential"},
		{"credential revoked", exec("UPDATE agents SET key=NULL WHERE name='writer'"), 401, "Invalid agent credential"},
	}
	cases := []struct {
		name string
		view func() string // the request's view, given the record sent first (s1#1)
		key  func(first string) string
	}{
		{"accepted key", func() string { return sowView(1, "r") }, func(first string) string { return first }},
		{"fresh key, existing record", func() string { return sowView(1, "r") }, func(string) string { return uuid.NewString() }},
		{"fresh key, new record", func() string { return strings.NewReplacer("s1", "s2").Replace(sowView(1, "r")) }, func(string) string { return uuid.NewString() }},
	}
	for _, c := range changes {
		for _, transport := range []string{"http", "mcp"} {
			for _, k := range cases {
				t.Run(c.name+"/"+transport+"/"+k.name, func(t *testing.T) {
					f := newStructuredFixture(t)
					f.grant("sow")
					first := uuid.NewString()
					if _, err := f.send(req(sowView(1, "r"), first)); err != nil {
						t.Fatal(err)
					}
					fields := req(k.view(), k.key(first))
					ran := false
					f.s.beforeAccept = func() {
						if ran {
							return
						}
						ran = true
						if err := c.do(f); err != nil {
							t.Errorf("the change did not apply: %v", err)
						}
					}
					before := f.state()
					var got outcome
					if transport == "http" {
						got = f.http(fields)
					} else {
						got = f.mcpText(fields)
					}
					if !ran {
						t.Fatal("the change never ran, so nothing was tested")
					}
					if got.ok {
						t.Fatalf("the send was accepted")
					}
					if transport == "http" && got.code != c.code {
						t.Errorf("HTTP status %d, want %d", got.code, c.code)
					}
					if transport == "mcp" && !strings.Contains(got.text, c.text) {
						t.Errorf("MCP refusal %q does not name %q", got.text, c.text)
					}
					if f.state() != before {
						t.Fatalf("a refused send changed the store: %v -> %v", before, f.state())
					}
				})
			}
		}
	}
}
