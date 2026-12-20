package console

import (
	"fmt"
	"net/http/httptest"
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
