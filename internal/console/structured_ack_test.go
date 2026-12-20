package console

import (
	"fmt"
	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/rodriveracom/openagentinbox/internal/structured"
)

func (f *structuredFixture) sendAs(secret, fields string) (string, error) {
	f.t.Helper()
	r := httptest.NewRequest("POST", "/api/agent/send", strings.NewReader(fields))
	r.Header.Set("Authorization", "Bearer "+secret)
	r.Header.Set("Content-Type", "application/json")
	res, err := f.s.send(httptest.NewRecorder(), r)
	if err != nil {
		return "", err
	}
	return res.(object)["id"].(string), nil
}

// ackFixture has a writer that sent d1, and an exporter that may acknowledge.
type ackFixture struct {
	*structuredFixture
	exporter, id, digest string
}

func newAckFixture(t *testing.T) *ackFixture {
	f := &ackFixture{structuredFixture: newStructuredFixture(t), exporter: token()}
	if _, err := f.s.db.Exec("UPDATE agents SET key=? WHERE name='ledger-export'", hash(f.exporter)); err != nil {
		t.Fatal(err)
	}
	id, err := f.send(req(goodView, uuid.NewString()))
	if err != nil {
		t.Fatal(err)
	}
	f.id = id
	if err := f.s.db.QueryRow("SELECT request_digest FROM structured_messages s JOIN messages m USING(seq) WHERE m.id=?", id).Scan(&f.digest); err != nil {
		t.Fatal(err)
	}
	return f
}

func (f *ackFixture) grantAck() {
	f.t.Helper()
	if _, err := f.s.db.Exec("INSERT OR IGNORE INTO structured_grants VALUES('ledger-export','acknowledgement')"); err != nil {
		f.t.Fatal(err)
	}
}

// ackBody is the sender view of an acknowledgement of the writer's d1, number n.
func (f *ackFixture) ackBody(n int, mutate func(*[4]string)) string {
	f.t.Helper()
	v := [4]string{"writer", "d1", f.digest, ""}
	identity, err := structured.Identity(v[0], v[1], v[2])
	if err != nil {
		f.t.Fatal(err)
	}
	v[3] = fmt.Sprintf("ack/%s/%d", identity, n)
	if mutate != nil {
		mutate(&v)
	}
	return fmt.Sprintf(`{"kind":"status","schema_version":1,"record_ref":%q,"repo":"a/b","path":"p.md","body":"ok","state":"IDLE","answers":{"author_seat":%q,"record_ref":%q,"request_digest":%q}}`, v[3], v[0], v[1], v[2])
}

func (f *ackFixture) ack(to string, view string) (string, error) {
	return f.sendAs(f.exporter, `{"to":"`+to+`","subject":"ack","key":"`+uuid.NewString()+`","structured":`+view+`}`)
}

func TestAcknowledgementRules(t *testing.T) {
	f := newAckFixture(t)
	good := f.ackBody(1, nil)

	// default deny: no grant, nothing written
	before := f.state()
	_, err := f.ack("writer", good)
	wantCode(t, err, 400, "no grant for acknowledgement")
	if f.state() != before {
		t.Fatal("a refused acknowledgement wrote something")
	}
	f.grantAck()

	// only the exporter: the writer may not send an acknowledgement, whatever grant it holds
	if _, e := f.s.db.Exec("INSERT INTO structured_grants VALUES('writer','acknowledgement')"); e != nil {
		t.Fatal(e)
	}
	_, err = f.sendAs(f.secret, `{"to":"writer","subject":"ack","key":"`+uuid.NewString()+`","structured":`+good+`}`)
	wantCode(t, err, 400, "only ledger-export sends an acknowledgement")
	if f.state() != before {
		t.Fatal("a forged acknowledgement wrote something")
	}

	for name, c := range map[string]struct {
		to     string
		mutate func(*[4]string)
		want   string
	}{
		"wrong recipient":      {"ledger-export", nil, "goes to writer"},
		"self-acknowledgement": {"ledger-export", func(v *[4]string) { v[0] = "ledger-export" }, "answers another seat"},
		"identity of another record": {"writer", func(v *[4]string) {
			v[3] = "ack/" + strings.Repeat("a", 64) + "/1"
		}, "identity in record_ref"},
		"identity tracks the digest": {"writer", func(v *[4]string) { v[2] = strings.Repeat("b", 64) }, "identity in record_ref"},
		"record_ref shape":           {"writer", func(v *[4]string) { v[3] = "ack/x/1" }, "record_ref of an acknowledgement"},
		"counter zero": {"writer", func(v *[4]string) {
			identity, _ := structured.Identity(v[0], v[1], v[2])
			v[3] = "ack/" + identity + "/0"
		}, "record_ref of an acknowledgement"},
	} {
		_, err := f.ack(c.to, f.ackBody(1, c.mutate))
		if fl, ok := err.(failure); !ok || fl.code != 400 || !strings.Contains(fl.msg, c.want) {
			t.Fatalf("%s: %v, want 400 %q", name, err, c.want)
		}
		if f.state() != before {
			t.Fatalf("%s wrote something", name)
		}
	}

	// the accepted acknowledgement reaches only the author and is its own message
	id, err := f.ack("writer", good)
	if err != nil {
		t.Fatal(err)
	}
	if n := f.one("SELECT count(*) FROM deliveries d JOIN messages m USING(seq) WHERE m.id=? AND d.seat='writer'", id); n != 1 {
		t.Fatalf("deliveries to the author: %d", n)
	}
	if n := f.one("SELECT count(*) FROM deliveries d JOIN messages m USING(seq) WHERE m.id=?", id); n != 1 {
		t.Fatalf("deliveries: %d", n)
	}
	if n := f.one("SELECT count(*) FROM structured_messages s JOIN messages m USING(seq) WHERE m.id=? AND s.author_seat='ledger-export' AND s.redelivery=0", id); n != 1 {
		t.Fatalf("stored as the exporter's: %d", n)
	}
}

// An exact repeat of an acknowledgement under a fresh key is not redelivered: nothing is written, the answer is the
// original id, and a retry of the fresh key answers the same. The next n is a new message, and the same ref with other
// content is a conflict.
func TestAcknowledgementIsExemptFromRedelivery(t *testing.T) {
	f := newAckFixture(t)
	f.grantAck()
	first, err := f.ack("writer", f.ackBody(1, nil))
	if err != nil {
		t.Fatal(err)
	}
	before := f.state()
	key := uuid.NewString()
	fields := `{"to":"writer","subject":"ack","key":"` + key + `","structured":` + f.ackBody(1, nil) + `}`
	for i := 0; i < 2; i++ { // the second is a retry of the fresh key
		got, err := f.sendAs(f.exporter, fields)
		if err != nil || got != first {
			t.Fatalf("repeat %d answered %q %v, want %q", i, got, err, first)
		}
	}
	after := f.state()
	// only the send key is new: messages, deliveries, receipts and structured rows unchanged
	if after[0] != before[0] || after[1] != before[1] || after[3] != before[3] || after[4] != before[4] || after[2] != before[2]+1 {
		t.Fatalf("state %v -> %v", before, after)
	}
	if n := f.one("SELECT count(*) FROM structured_messages WHERE redelivery=1"); n != 0 {
		t.Fatalf("redelivery rows: %d", n)
	}
	second, err := f.ack("writer", f.ackBody(2, nil))
	if err != nil || second == first {
		t.Fatalf("next n: %q %v", second, err)
	}
	if n := f.one("SELECT count(*) FROM deliveries d JOIN messages m USING(seq) WHERE d.seat='writer' AND m.sender='ledger-export'"); n != 2 {
		t.Fatalf("acknowledgements delivered to the writer: %d", n)
	}
	// same ref, other content: a conflict
	other := strings.Replace(f.ackBody(1, nil), `"body":"ok"`, `"body":"changed"`, 1)
	_, err = f.ack("writer", other)
	wantCode(t, err, 409, "record_conflict")
}

func (f *ackFixture) heads() (n int) {
	f.t.Helper()
	return f.one("SELECT coalesce(sum(n),0)+count(*) FROM thread_heads")
}

// Both transports refuse and accept acknowledgements the same way: the exporter's secret is swapped in for the send.
func TestAcknowledgementOnBothTransports(t *testing.T) {
	f := newAckFixture(t)
	good := f.ackBody(1, nil)
	send := func(to, view string) string {
		return `{"to":"` + to + `","subject":"ack","key":"` + uuid.NewString() + `","structured":` + view + `}`
	}
	writer := f.secret
	as := func(secret string, fn func()) { f.secret = secret; defer func() { f.secret = writer }(); fn() }
	// denial: no grant; then a forged sender that holds the grant
	as(f.exporter, func() { f.both(send("writer", good), outcome{code: 400}) })
	f.grantAck()
	if _, err := f.s.db.Exec("INSERT INTO structured_grants VALUES('writer','acknowledgement')"); err != nil {
		t.Fatal(err)
	}
	f.both(send("writer", good), outcome{code: 400})
	as(f.exporter, func() {
		f.both(send("ledger-export", good), outcome{code: 400})
		f.both(send("writer", f.ackBody(1, func(v *[4]string) { v[3] = "ack/" + strings.Repeat("a", 64) + "/1" })), outcome{code: 400})
	})
	// acceptance and replay on each transport: the first send of each ref is stored, the repeat writes nothing
	as(f.exporter, func() {
		for n, send2 := range []func(string) outcome{f.http, f.mcp} {
			fields := send("writer", f.ackBody(n+1, nil))
			before := f.state()
			if o := send2(fields); !o.ok {
				t.Fatalf("transport %d: %+v", n, o)
			}
			stored := f.state()
			if stored[0] != before[0]+1 || stored[1] != before[1]+1 {
				t.Fatalf("transport %d stored %v -> %v", n, before, stored)
			}
			// the same ref, a fresh key, on both transports: nothing but the key is written
			for i, again := range []func(string) outcome{f.http, f.mcp} {
				fresh := send("writer", f.ackBody(n+1, nil))
				if o := again(fresh); !o.ok {
					t.Fatalf("replay %d/%d: %+v", n, i, o)
				}
				after := f.state()
				if after[0] != stored[0] || after[1] != stored[1] || after[3] != stored[3] || after[4] != stored[4] || after[2] != stored[2]+1 {
					t.Fatalf("replay %d/%d: %v -> %v", n, i, stored, after)
				}
				stored = after
			}
		}
	})
}

// A failure anywhere in the accepting transaction takes the whole send back, on the first insertion, on a redelivery and
// on the exempt acknowledgement repeat; the same key then succeeds. The failure is a trigger in the test database.
func TestRollbackInjectionLeavesNothingBehind(t *testing.T) {
	f := newAckFixture(t)
	f.grantAck()
	snapshot := func() [7]int {
		s := f.state()
		return [7]int{s[0], s[1], s[2], s[3], s[4], f.heads(), f.one("SELECT count(*) FROM thread_members")}
	}
	inject := func(sql string) {
		if _, err := f.s.db.Exec(sql); err != nil {
			t.Fatal(err)
		}
	}
	cases := []struct {
		name, trigger string
		fields        func(key string) string
	}{
		{"first insertion", `CREATE TRIGGER inject BEFORE INSERT ON structured_messages BEGIN SELECT RAISE(ABORT,'injected'); END`,
			func(key string) string { return req(sowViewNamed("d9"), key) }},
		{"redelivery", `CREATE TRIGGER inject BEFORE UPDATE ON operations BEGIN SELECT RAISE(ABORT,'injected'); END`,
			func(key string) string { return req(goodView, key) }},
		{"acknowledgement repeat", `CREATE TRIGGER inject BEFORE INSERT ON operations WHEN new.message_id=(SELECT m.id FROM messages m WHERE m.sender='ledger-export' LIMIT 1) BEGIN SELECT RAISE(ABORT,'injected'); END`,
			func(key string) string {
				return `{"to":"writer","subject":"ack","key":"` + key + `","structured":` + f.ackBody(1, nil) + `}`
			}},
	}
	// the first acknowledgement exists before the repeat case
	if _, err := f.ack("writer", f.ackBody(1, nil)); err != nil {
		t.Fatal(err)
	}
	for _, c := range cases {
		key := uuid.NewString()
		secret := f.secret
		if c.name == "acknowledgement repeat" {
			secret = f.exporter
		}
		before := snapshot()
		inject(c.trigger)
		if _, err := f.sendAs(secret, c.fields(key)); err == nil {
			t.Fatalf("%s: the injected failure was not seen", c.name)
		}
		if after := snapshot(); after != before {
			t.Fatalf("%s: %v -> %v", c.name, before, after)
		}
		inject("DROP TRIGGER inject")
		if _, err := f.sendAs(secret, strings.Replace(c.fields(key), key, key, 1)); err != nil {
			t.Fatalf("%s: the same key after the failure: %v", c.name, err)
		}
	}
}

func sowViewNamed(ref string) string {
	return `{"kind":"design","schema_version":1,"record_ref":"` + ref + `","repo":"a/b","path":"p.md","body":"hello","design_status":"DRAFT"}`
}

// restored opens a backup of f's store as a new server with the same agents and secrets.
func (f *ackFixture) restored(backup string) *ackFixture {
	f.t.Helper()
	st, err := deliverystore.Open(backup)
	if err != nil {
		f.t.Fatal(err)
	}
	f.t.Cleanup(func() { st.Close() })
	s := &server{store: st, db: st.Writer(), operator: "operator"}
	r := &ackFixture{structuredFixture: &structuredFixture{t: f.t, s: s, secret: f.secret}, exporter: f.exporter, id: f.id, digest: f.digest}
	// the restore opens like the daemon does: the schemas are idempotent and the tables come from the snapshot
	if _, err := s.db.Exec(schema + liveSchema + pairSchema + addressSchema + onboardingSchema + trackingSchema + emailSchema + structuredSchema); err != nil {
		f.t.Fatal(err)
	}
	if err := initThreads(s.db); err != nil {
		f.t.Fatal(err)
	}
	return r
}

// The design's two restore cases. (1) The service's acknowledgement was accepted after the snapshot and is lost with the
// restore; the sender resends, the record is there, so the resend is a redelivery, and the service sends the next n,
// which is a new message. (2) The record itself was accepted after the snapshot; the resend is then a first insertion.
func TestRestoreFromAnOlderSnapshotRecoversByResend(t *testing.T) {
	f := newAckFixture(t) // d1 accepted
	f.grantAck()
	backup := filepath.Join(t.TempDir(), "older.db")
	if err := f.s.store.Backup(backup); err != nil {
		t.Fatal(err)
	}
	// after the snapshot: the exporter acknowledges d1 (n=1), and the writer sends d2
	if _, err := f.ack("writer", f.ackBody(1, nil)); err != nil {
		t.Fatal(err)
	}
	lost, err := f.send(req(sowViewNamed("d2"), uuid.NewString()))
	if err != nil {
		t.Fatal(err)
	}

	r := f.restored(backup)
	if n := r.one("SELECT count(*) FROM messages WHERE sender='ledger-export'"); n != 0 {
		t.Fatalf("the restore holds the acknowledgement: %d", n)
	}
	if n := r.one("SELECT count(*) FROM messages WHERE id=?", lost); n != 0 {
		t.Fatalf("the restore holds the later record")
	}
	// (1) the writer resends d1 with no acknowledgement: the answer is the original id, one redelivery copy is added
	again, err := r.send(req(goodView, uuid.NewString()))
	if err != nil || again != r.id {
		t.Fatalf("resend of d1: %q %v, want %q", again, err, r.id)
	}
	if n := r.one("SELECT count(*) FROM structured_messages WHERE record_ref='d1' AND redelivery=1"); n != 1 {
		t.Fatalf("redelivery copies of d1: %d", n)
	}
	// the service answers the redelivery with the next n; n=1 was lost, so even 1 again is a new message here
	next, err := r.ack("writer", r.ackBody(2, nil))
	if err != nil {
		t.Fatal(err)
	}
	if n := r.one("SELECT count(*) FROM deliveries d JOIN messages m USING(seq) WHERE m.id=? AND d.seat='writer'", next); n != 1 {
		t.Fatalf("the next acknowledgement did not reach the writer")
	}
	// (2) d2 was lost: the resend is a first insertion with a new id, not a redelivery
	second, err := r.send(req(sowViewNamed("d2"), uuid.NewString()))
	if err != nil {
		t.Fatal(err)
	}
	if n := r.one("SELECT count(*) FROM structured_messages s JOIN messages m USING(seq) WHERE m.id=? AND s.redelivery=0", second); n != 1 {
		t.Fatalf("the resend of the lost record is not a first insertion")
	}
	if n := r.one("SELECT count(*) FROM structured_messages WHERE record_ref='d2'"); n != 1 {
		t.Fatalf("d2 rows: %d", n)
	}
	// the live (unrestored) store is unaffected by any of this
	if n := f.one("SELECT count(*) FROM structured_messages WHERE redelivery=1"); n != 0 {
		t.Fatalf("the original store changed: %d", n)
	}
}

// The acknowledgement through the real mux (route, size cap, error mapping): refusals map to 400 and write nothing, the
// accepted one is 200 and a fresh-key repeat is 200 and writes only the send key.
func TestAcknowledgementThroughTheMux(t *testing.T) {
	f := newAckFixture(t)
	body := func(key string) string {
		return `{"to":"writer","subject":"ack","key":"` + key + `","structured":` + f.ackBody(1, nil) + `}`
	}
	writer := f.secret
	as := func(secret string, fn func()) { f.secret = secret; defer func() { f.secret = writer }(); fn() }
	before := f.state()
	as(f.exporter, func() {
		if code := f.routedSend(body(uuid.NewString())); code != 400 { // no grant
			t.Fatalf("no grant: %d", code)
		}
	})
	f.grantAck()
	if _, err := f.s.db.Exec("INSERT INTO structured_grants VALUES('writer','acknowledgement')"); err != nil { // so only the sender rule refuses
		t.Fatal(err)
	}
	if code := f.routedSend(body(uuid.NewString())); code != 400 { // the writer is not the exporter
		t.Fatalf("forged sender: %d", code)
	}
	if f.state() != before {
		t.Fatal("a refusal wrote something")
	}
	as(f.exporter, func() {
		if code := f.routedSend(body(uuid.NewString())); code != 200 {
			t.Fatalf("accepted: %d", code)
		}
		stored := f.state()
		if code := f.routedSend(body(uuid.NewString())); code != 200 {
			t.Fatalf("repeat: %d", code)
		}
		after := f.state()
		if after[0] != stored[0] || after[1] != stored[1] || after[4] != stored[4] || after[2] != stored[2]+1 {
			t.Fatalf("repeat wrote more than the key: %v -> %v", stored, after)
		}
	})
}
