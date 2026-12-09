package console

import (
	"context"
	"database/sql"
	"io"
	"log"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

// expiryFixture is a store with one request from boss to worker, five days old and past its deadline.
func expiryFixture(t *testing.T) (*server, *sql.DB) {
	t.Helper()
	dbpath := filepath.Join(t.TempDir(), "inbox.db")
	st, err := deliverystore.Open(dbpath)
	if err != nil {
		t.Fatal(err)
	}
	db, err := sql.Open("sqlite", dbpath+"?_pragma=busy_timeout(5000)")
	if err != nil {
		t.Fatal(err)
	}
	db.SetMaxOpenConns(1)
	t.Cleanup(func() { db.Close(); st.Close() })
	if _, err = db.Exec(schema + liveSchema + pairSchema + addressSchema + onboardingSchema + trackingSchema); err != nil {
		t.Fatal(err)
	}
	if _, err = db.Exec("INSERT INTO agents(name,key) VALUES('boss','k1'),('worker','k2')"); err != nil {
		t.Fatal(err)
	}
	sent := time.Now().Add(-120 * time.Hour)
	_, err = st.AcceptWithReceipt(context.Background(), "old", deliverystore.Message{ID: "old", Sender: "boss", Recipients: []string{"worker"}, Subject: "Review", Body: []byte("request")}, sent, func(tx *sql.Tx) error {
		_, e := tx.Exec("INSERT INTO mail_receipts(id,seat,state,due) VALUES('old','worker','pending',?)", sent.Add(time.Hour).UnixMilli())
		return e
	})
	if err != nil {
		t.Fatal(err)
	}
	return &server{db: db, store: st, operator: "operator", origin: "https://inbox.example"}, db
}

func number(t *testing.T, db *sql.DB, query string) (n int) {
	t.Helper()
	if err := db.QueryRow(query).Scan(&n); err != nil {
		t.Fatal(err)
	}
	return n
}

const expiryNotices = "SELECT count(*) FROM messages WHERE subject LIKE 'Requests closed as expired%'"

type writerFunc func([]byte) (int, error)

func (f writerFunc) Write(p []byte) (int, error) { return f(p) }

// The owner's browser can go away, or the server begin to stop, once the requests are closed. Both parties
// must still be told. The run's own log line is written between the commit and the notices.
func TestExpiryNoticesOutliveTheCaller(t *testing.T) {
	s, db := expiryFixture(t)
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	previous := log.Writer()
	defer log.SetOutput(previous)
	log.SetOutput(writerFunc(func(p []byte) (int, error) {
		if strings.Contains(string(p), "stale requests") {
			cancel()
		}
		return io.Discard.Write(p)
	}))
	closed, err := s.expireStale(ctx, now(), true, "owner")
	if err != nil || len(closed) != 1 {
		t.Fatalf("closed %d: %v", len(closed), err)
	}
	if ctx.Err() == nil {
		t.Fatal("the caller was not cancelled, so this proves nothing")
	}
	if got := number(t, db, expiryNotices); got != 2 {
		t.Fatalf("%d notices after the caller left, want one for the sender and one for the recipient", got)
	}
}

// When the run cannot be logged, nothing is closed and nobody is told.
func TestExpiryWithoutALogClosesNothing(t *testing.T) {
	s, db := expiryFixture(t)
	if _, err := db.Exec("CREATE TRIGGER refuse_log BEFORE INSERT ON expiry_log BEGIN SELECT RAISE(ABORT,'refused'); END"); err != nil {
		t.Fatal(err)
	}
	if closed, err := s.expireStale(context.Background(), now(), true, "owner"); err == nil || len(closed) != 0 {
		t.Fatalf("closed %d: %v", len(closed), err)
	}
	if number(t, db, "SELECT count(*) FROM mail_receipts WHERE state='pending'") != 1 || number(t, db, expiryNotices) != 0 {
		t.Fatal("a run that could not be logged changed something")
	}
}

// The delivery worker closes requests only when the automatic rule is on.
func TestDeliveryWorkerExpiresOnlyWhenOn(t *testing.T) {
	for value, want := range map[string]string{"": "pending", "on": "expired"} {
		t.Setenv("INBOX_EXPIRE_REQUESTS", value)
		s, db := expiryFixture(t)
		ctx, cancel := context.WithCancel(context.Background())
		done := make(chan struct{})
		go func() { defer close(done); s.deliveryWorker(ctx) }()
		// Recording the missed deadline happens after expiry in the same pass, so it shows a pass has run.
		// An expired request has no deadline left to record.
		passed := "SELECT count(*) FROM mail_receipts WHERE escalated IS NOT NULL OR state='expired'"
		for until := time.Now().Add(10 * time.Second); number(t, db, passed) == 0 && time.Now().Before(until); {
			time.Sleep(20 * time.Millisecond)
		}
		cancel()
		<-done
		var state string
		if err := db.QueryRow("SELECT state FROM mail_receipts WHERE id='old'").Scan(&state); err != nil {
			t.Fatal(err)
		}
		if state != want || number(t, db, passed) != 1 {
			t.Fatalf("INBOX_EXPIRE_REQUESTS=%q: request is %s, want %s", value, state, want)
		}
	}
}

// Detached from the caller, the notices are still bounded: when the limit passes they are given up and logged,
// and the requests stay closed. The limit fits inside the time a stopping server waits.
func TestExpiryNoticesAreBounded(t *testing.T) {
	if expiryNoticeLimit <= 0 || expiryNoticeLimit >= shutdownGrace {
		t.Fatalf("notice limit %v must be positive and under the shutdown grace %v", expiryNoticeLimit, shutdownGrace)
	}
	s, db := expiryFixture(t)
	defer func(limit time.Duration) { expiryNoticeLimit = limit }(expiryNoticeLimit)
	expiryNoticeLimit = 0
	var logged strings.Builder
	previous := log.Writer()
	defer log.SetOutput(previous)
	log.SetOutput(&logged)
	closed, err := s.expireStale(context.Background(), now(), true, "owner")
	if err != nil || len(closed) != 1 {
		t.Fatalf("closed %d: %v", len(closed), err)
	}
	if number(t, db, expiryNotices) != 0 || number(t, db, "SELECT count(*) FROM mail_receipts WHERE state='expired'") != 1 {
		t.Fatal("past the limit: want the request closed and no notice")
	}
	for _, target := range []string{"boss", "worker"} {
		if !strings.Contains(logged.String(), "expiry notice for "+target+": ") {
			t.Fatalf("the notice given up for %s is not logged: %q", target, logged.String())
		}
	}
}
