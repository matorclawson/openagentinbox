package console

import (
	"context"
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
		if it.Kind != "design" || it.RecordRef != "d1" || it.SchemaVersion != 1 || it.BodySHA256 == "" || it.RequestDigest == "" {
			t.Fatalf("fields: %+v", it)
		}
		if it.Verified == nil || !*it.Verified {
			t.Fatalf("not verified: %+v", it)
		}
		if *it.Redelivery {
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
