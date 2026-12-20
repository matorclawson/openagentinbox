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

// A ruling may name another decider only through a delegation of the sender's, for that repo and a path prefix of the
// target. The check is the same on HTTP and MCP, runs as the store stands now, and a refusal writes nothing.
func TestRulingDelegation(t *testing.T) {
	f := newStructuredFixture(t)
	f.grant("ruling")
	deny := outcome{code: 400}
	allow := outcome{ok: true}
	send := func(view string) string { return req(view, uuid.NewString()) }
	delegate := func(subject, repo, prefix string) {
		t.Helper()
		if _, err := f.s.db.Exec("INSERT INTO structured_delegations VALUES('writer','ruling',?,?,?)", subject, repo, prefix); err != nil {
			t.Fatal(err)
		}
	}

	f.both(send(ruling("r-own", "a/b", "docs/a.md", "writer")), allow) // the sender's own decision needs no delegation
	f.both(send(ruling("r1", "a/b", "docs/a.md", "architect")), deny)  // no delegation yet
	delegate("architect", "a/b", "docs/")
	f.both(send(ruling("r2", "a/b", "docs/a.md", "architect")), allow)
	f.both(send(ruling("r3", "a/b", "src/a.md", "architect")), deny)  // outside the prefix
	f.both(send(ruling("r4", "a/c", "docs/a.md", "architect")), deny) // another repo
	f.both(send(ruling("r5", "a/b", "docs/a.md", "council")), deny)   // another decider
	f.both(send(ruling("r6", "a/b", "doc", "architect")), deny)       // a shorter path is not inside the prefix
	f.both(send(ruling("r7", "a/b", "docs/", "architect")), allow)    // the prefix itself is
	if _, err := f.s.db.Exec("INSERT INTO structured_delegations VALUES('ledger-export','ruling','architect','a/b','src/')"); err != nil {
		t.Fatal(err)
	}
	f.both(send(ruling("r8", "a/b", "src/a.md", "architect")), deny) // another seat's delegation is not the sender's

	// A delegation is judged as it stands now: after it is withdrawn, a retry of an accepted key is refused too.
	key := uuid.NewString()
	fields := req(ruling("r9", "a/b", "docs/z.md", "architect"), key)
	if _, err := f.send(fields); err != nil {
		t.Fatal(err)
	}
	if _, err := f.s.db.Exec("DELETE FROM structured_delegations WHERE seat='writer'"); err != nil {
		t.Fatal(err)
	}
	before := f.state()
	_, err := f.send(fields)
	wantCode(t, err, 400, "delegated decider")
	if f.state() != before {
		t.Fatal("a refused retry changed the store")
	}
	// the reviewer of a review-final is never delegated
	f.grant("review-final")
	delegate("architect", "a/b", "docs/")
	h, d := strings.Repeat("a", 40), strings.Repeat("b", 64)
	f.both(send(`{"kind":"review-final","schema_version":1,"record_ref":"v1","repo":"a/b","path":"docs/a.md","body":"x","pr":1,"head":"`+h+`","tree":"`+h+`","verdict":"APPROVE","high":0,"medium":0,"low":0,"reviewer_seat":"architect","vendor":"v","receipt_sha256":"`+d+`"}`), deny)
}
