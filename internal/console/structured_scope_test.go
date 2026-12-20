package console

import (
	"fmt"
	"strings"
	"testing"

	"github.com/google/uuid"
)

func ruling(ref, repo, path, by string) string {
	return fmt.Sprintf(`{"kind":"ruling","schema_version":1,"record_ref":%q,"repo":%q,"path":%q,"body":"x","decided_by":%q}`, ref, repo, path, by)
}

func receipt(ref, repo, path, host string) string {
	h, d := strings.Repeat("a", 40), strings.Repeat("b", 64)
	return fmt.Sprintf(`{"kind":"receipt","schema_version":1,"record_ref":%q,"repo":%q,"path":%q,"body":"x","schema":"zeocouncil.gate-receipt/v1","repo_id":1,"pr":1,"head":"%s","tree":"%s","base_sha":"%s","result":"PASS","host":%q,"finished_at":"2026-12-20T03:00:00Z","logs":[{"name":"n","sha256":"%s"}]}`, ref, repo, path, h, h, h, host, d)
}

// The grant for a ruling or a receipt is scoped (design, "Grants"): it names the decider or host the sender may speak
// for and the repo and a path prefix it may target, the sender's own name included. A kind without a row for the
// subject, the repo and a prefix of the path is refused, on HTTP and MCP, as the store stands now, and a refusal writes
// nothing.
func TestRulingAndReceiptGrantsAreScoped(t *testing.T) {
	f := newStructuredFixture(t)
	f.grant("ruling")
	f.grant("receipt")
	deny, allow := outcome{code: 400}, outcome{ok: true}
	send := func(view string) string { return req(view, uuid.NewString()) }
	scope := func(seat, kind, subject, repo, prefix string) {
		t.Helper()
		if _, err := f.s.db.Exec("INSERT INTO structured_scopes VALUES(?,?,?,?,?)", seat, kind, subject, repo, prefix); err != nil {
			t.Fatal(err)
		}
	}

	// the grant alone covers nothing: not even the sender's own decision
	f.both(send(ruling("r0", "a/b", "docs/a.md", "writer")), deny)
	f.both(send(receipt("c0", "a/b", "docs/a.md", "gate-1")), deny)

	scope("writer", "ruling", "writer", "a/b", "docs/")
	f.both(send(ruling("r1", "a/b", "docs/a.md", "writer")), allow)
	f.both(send(ruling("r2", "a/b", "src/a.md", "writer")), deny)  // outside the prefix, though the sender's own
	f.both(send(ruling("r3", "a/c", "docs/a.md", "writer")), deny) // another repo
	f.both(send(ruling("r4", "a/b", "doc", "writer")), deny)       // a shorter path is not inside the prefix
	f.both(send(ruling("r5", "a/b", "docs/", "writer")), allow)    // the prefix itself is
	f.both(send(ruling("r6", "a/b", "docs/a.md", "architect")), deny)
	scope("writer", "ruling", "architect", "a/b", "docs/")
	f.both(send(ruling("r7", "a/b", "docs/a.md", "architect")), allow)
	f.both(send(ruling("r8", "a/b", "src/a.md", "architect")), deny)
	f.both(send(ruling("r9", "a/b", "docs/a.md", "council")), deny) // another decider
	scope("ledger-export", "ruling", "council", "a/b", "docs/")
	f.both(send(ruling("r10", "a/b", "docs/a.md", "council")), deny) // another seat's scope is not the sender's

	// a ruling scope does not open a receipt, and a receipt scope is by host
	f.both(send(receipt("c1", "a/b", "docs/a.md", "gate-1")), deny)
	scope("writer", "receipt", "gate-1", "a/b", "gates/")
	f.both(send(receipt("c2", "a/b", "gates/x.json", "gate-1")), allow)
	f.both(send(receipt("c3", "a/b", "docs/x.json", "gate-1")), deny)  // outside the prefix
	f.both(send(receipt("c4", "a/b", "gates/x.json", "gate-2")), deny) // another host
	scope("writer", "ruling", "gate-1", "a/b", "gates/")
	f.both(send(receipt("c5", "a/b", "gates/y.json", "gate-2")), deny) // a ruling scope is not a receipt scope

	// revocation: a withdrawn row refuses a retry of an accepted key too, and a withdrawn grant refuses everything
	for _, c := range []struct{ name, view, del string }{
		{"ruling", ruling("r11", "a/b", "docs/z.md", "architect"), "DELETE FROM structured_scopes WHERE seat='writer' AND kind='ruling' AND subject='architect'"},
		{"receipt", receipt("c6", "a/b", "gates/z.json", "gate-1"), "DELETE FROM structured_scopes WHERE seat='writer' AND kind='receipt'"},
	} {
		fields := req(c.view, uuid.NewString())
		if _, err := f.send(fields); err != nil {
			t.Fatalf("%s: %v", c.name, err)
		}
		if _, err := f.s.db.Exec(c.del); err != nil {
			t.Fatal(err)
		}
		before := f.state()
		_, err := f.send(fields)
		wantCode(t, err, 400, "grant does not cover")
		if f.state() != before {
			t.Fatalf("%s: a refused retry changed the store", c.name)
		}
	}
	if _, err := f.s.db.Exec("DELETE FROM structured_grants WHERE seat='writer' AND kind='ruling'"); err != nil {
		t.Fatal(err)
	}
	f.both(send(ruling("r12", "a/b", "docs/a.md", "writer")), deny) // the scope row is still there; the grant is not

	// the reviewer of a review-final is never delegated
	f.grant("review-final")
	h, d := strings.Repeat("a", 40), strings.Repeat("b", 64)
	f.both(send(`{"kind":"review-final","schema_version":1,"record_ref":"v1","repo":"a/b","path":"docs/a.md","body":"x","pr":1,"head":"`+h+`","tree":"`+h+`","verdict":"APPROVE","high":0,"medium":0,"low":0,"reviewer_seat":"architect","vendor":"v","receipt_sha256":"`+d+`"}`), deny)
}
