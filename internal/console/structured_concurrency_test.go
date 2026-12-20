package console

import (
	"fmt"
	"sync"
	"testing"

	"github.com/google/uuid"
)

type sendResult struct {
	body string
	id   string
	err  error
}

// concurrently sends every request at once, one goroutine each, and returns the results in request order.
func (f *structuredFixture) concurrently(fields []string) []sendResult {
	out := make([]sendResult, len(fields))
	var wg sync.WaitGroup
	start := make(chan struct{})
	for i := range fields {
		wg.Add(1)
		go func() {
			defer wg.Done()
			<-start
			id, err := f.send(fields[i])
			out[i] = sendResult{id: id, err: err}
		}()
	}
	close(start)
	wg.Wait()
	return out
}

func conflictOrStale(err error, text string) bool {
	fl, ok := err.(failure)
	return ok && fl.code == 409 && fl.msg == text
}

// Sends that race for one record_ref with different content are serialized: exactly one becomes the original, a send
// with the original's content is answered with its id (and leaves one copy), every other is a record_conflict that
// writes nothing, and what is stored matches the winner.
func TestConcurrentConflictingContentIsSerialized(t *testing.T) {
	for round := 0; round < 12; round++ {
		f := newStructuredFixture(t)
		ref := fmt.Sprintf("d%d", round)
		view := func(body string) string {
			return fmt.Sprintf(`{"kind":"design","schema_version":1,"record_ref":%q,"repo":"a/b","path":"p.md","body":%q,"design_status":"DRAFT"}`, ref, body)
		}
		var fields []string
		bodies := []string{"A", "B", "C", "A", "B", "C", "A", "D"} // four contents, several senders each
		for _, b := range bodies {
			fields = append(fields, req(view(b), uuid.NewString()))
		}
		results := f.concurrently(fields)

		var winnerID, winnerBody string
		if err := f.s.db.QueryRow("SELECT m.id,json_extract(m.body,'$.body') FROM structured_messages s JOIN messages m USING(seq) WHERE s.record_ref=? AND s.redelivery=0", ref).Scan(&winnerID, &winnerBody); err != nil {
			t.Fatalf("round %d: no single original: %v", round, err)
		}
		if n := f.one("SELECT count(*) FROM structured_messages WHERE record_ref=? AND redelivery=0", ref); n != 1 {
			t.Fatalf("round %d: %d originals", round, n)
		}
		copies := 0
		for i, r := range results {
			same := bodies[i] == winnerBody
			switch {
			case same && r.err != nil:
				t.Errorf("round %d: send %d has the winner's content and was refused: %v", round, i, r.err)
			case same && r.id != winnerID:
				t.Errorf("round %d: send %d answered %q, want the original %q", round, i, r.id, winnerID)
			case !same && !conflictOrStale(r.err, "record_conflict"):
				t.Errorf("round %d: send %d (%q, winner %q): %v %q, want record_conflict", round, i, bodies[i], winnerBody, r.err, r.id)
			}
			if same {
				copies++
			}
		}
		// the winner is one send; every other send with its content left one copy; the refused left nothing
		if n := f.one("SELECT count(*) FROM structured_messages WHERE record_ref=?", ref); n != copies {
			t.Errorf("round %d: %d structured rows, want %d", round, n, copies)
		}
		for _, table := range []string{"messages", "deliveries", "operations", "thread_members"} {
			if n := f.one("SELECT count(*) FROM " + table); n != copies {
				t.Errorf("round %d: %d rows in %s, want %d (a refused send must leave no partial write)", round, n, table, copies)
			}
		}
		if n := f.one("SELECT count(*) FROM mail_receipts"); n != 0 {
			t.Errorf("round %d: %d receipts", round, n)
		}
		if n := f.one("SELECT coalesce(sum(n),0) FROM thread_heads WHERE box='ledger-export' AND folder='inbox'"); n != copies {
			t.Errorf("round %d: exporter inbox heads count %d, want %d", round, n, copies)
		}
		if n := f.one("SELECT count(*) FROM structured_messages WHERE record_ref=? AND redelivery=1 AND request_digest<>(SELECT request_digest FROM structured_messages WHERE record_ref=? AND redelivery=0)", ref, ref); n != 0 {
			t.Errorf("round %d: %d copies differ from the original", round, n)
		}
	}
}

// Revisions of one SOW sent at once are accepted in increasing order, whatever order the sends arrive in: the highest is
// always stored, a lower revision that arrives after a higher one is stale_revision and writes nothing, and the stored
// revisions are strictly increasing in arrival order.
func TestConcurrentSOWRevisionsAreOrdered(t *testing.T) {
	for round := 0; round < 12; round++ {
		f := newStructuredFixture(t)
		f.grant("sow")
		const top = 8
		var fields []string
		var revs []int
		for r := top; r >= 1; r-- { // submitted high to low, so most must lose
			fields = append(fields, req(sowView(r, "x"), uuid.NewString()))
			revs = append(revs, r)
		}
		results := f.concurrently(fields)
		accepted := map[int]bool{}
		for i, r := range results {
			switch {
			case r.err == nil:
				accepted[revs[i]] = true
			case !conflictOrStale(r.err, "stale_revision"):
				t.Errorf("round %d: revision %d: %v", round, revs[i], r.err)
			}
		}
		if !accepted[top] {
			t.Errorf("round %d: the highest revision was refused", round)
		}
		rows, err := f.s.db.Query("SELECT revision FROM structured_messages s JOIN messages m USING(seq) WHERE s.kind='sow' ORDER BY m.seq")
		if err != nil {
			t.Fatal(err)
		}
		last, stored := 0, 0
		for rows.Next() {
			var rev int
			rows.Scan(&rev)
			stored++
			if rev <= last {
				t.Errorf("round %d: revision %d stored after %d", round, rev, last)
			}
			if !accepted[rev] {
				t.Errorf("round %d: revision %d is stored but its send was refused", round, rev)
			}
			last = rev
		}
		rows.Close()
		if stored != len(accepted) {
			t.Errorf("round %d: %d stored, %d accepted", round, stored, len(accepted))
		}
		for _, table := range []string{"messages", "deliveries", "operations", "thread_members"} {
			if n := f.one("SELECT count(*) FROM " + table); n != stored {
				t.Errorf("round %d: %d rows in %s for %d stored revisions (a refusal wrote something)", round, n, table, stored)
			}
		}
		if n := f.one("SELECT count(*) FROM mail_receipts"); n != 0 {
			t.Errorf("round %d: %d receipts", round, n)
		}
		if n := f.one("SELECT coalesce(sum(n),0) FROM thread_heads WHERE box='writer' AND folder='sent'"); n != stored {
			t.Errorf("round %d: sender sent heads count %d, want %d", round, n, stored)
		}
	}
}
