package deliverystore

import (
	"context"
	"database/sql"
	"errors"
	"path/filepath"
	"testing"
	"time"
)

func TestGroupCommitIsolatesFailedReceiptAndRetry(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "store.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	makeWrite := func(key string) *mailWrite {
		return &mailWrite{ctx: context.Background(), key: key, at: time.Now(), msg: Message{ID: key, Sender: "a", Recipients: []string{"b"}, Body: []byte("test")}}
	}
	good, bad, retry, conflict := makeWrite("ok"), makeWrite("bad"), makeWrite("ok"), makeWrite("ok")
	rejected := errors.New("reject receipt")
	bad.record = func(*sql.Tx) error { return rejected }
	conflict.msg.Body = []byte("other")
	if err = s.commitMail([]*mailWrite{good, bad, retry, conflict}); err != nil {
		t.Fatal(err)
	}
	if good.err != nil || !good.inserted || retry.err != nil || retry.id != good.id || retry.inserted || bad.err != rejected || !errors.Is(conflict.err, ErrConflict) {
		t.Fatal(good, retry, bad, conflict)
	}
	var n int
	for _, table := range []string{"messages", "deliveries", "operations"} {
		if err = s.db.QueryRow("SELECT count(*) FROM " + table).Scan(&n); err != nil || n != 1 {
			t.Fatal(table, n, err)
		}
	}
}

func TestQueuedSendsWaitForCommitAndRespectCancellation(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "store.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	w, err := s.WatchSeat("worker", false)
	if err != nil {
		t.Fatal(err)
	}
	defer w.Close()
	type result struct {
		id  string
		err error
	}
	submit := func(ctx context.Context, id string, record func(*sql.Tx) error) <-chan result {
		c := make(chan result, 1)
		go func() {
			got, err := s.AcceptMail(ctx, id, Message{ID: id, Sender: "a", Recipients: []string{"worker"}, Body: []byte("hello")}, time.Now(), record)
			c <- result{got, err}
		}()
		return c
	}
	entered, release := make(chan struct{}), make(chan struct{})
	first := submit(context.Background(), "first", func(*sql.Tx) error { close(entered); <-release; return nil })
	<-entered
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	second := submit(ctx, "cancelled", nil)
	third := submit(context.Background(), "third", nil)
	deadline := time.Now().Add(5 * time.Second)
	for {
		s.mailWrites.mu.Lock()
		count := len(s.mailWrites.pending)
		s.mailWrites.mu.Unlock()
		if count == 2 {
			break
		}
		if time.Now().After(deadline) {
			close(release)
			t.Fatal("sends did not queue")
		}
		time.Sleep(time.Millisecond)
	}
	select {
	case <-w.Changes():
		close(release)
		t.Fatal("notified before commit")
	default:
	}
	cancel()
	close(release)
	if f := <-first; f.err != nil || f.id != "first" {
		t.Fatal(f)
	}
	if v := <-second; !errors.Is(v.err, context.Canceled) || v.id != "" {
		t.Fatal(v)
	}
	if v := <-third; v.err != nil || v.id != "third" {
		t.Fatal(v)
	}
	select {
	case <-w.Changes():
	default:
		t.Fatal("missing wake after commit")
	}
	var n int
	if err := s.db.QueryRow("SELECT count(*) FROM messages").Scan(&n); err != nil || n != 2 {
		t.Fatal(n, err)
	}
}

// The check runs before the operation key is looked up, on every write path. A retry of an accepted message must not
// return its stored answer to a caller the check now refuses, and a refusal leaves nothing behind.
func TestCheckRunsBeforeTheKeyLookupOnEveryPath(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "store.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	ctx := context.Background()
	msg := func(id string) Message {
		return Message{ID: id, Sender: "a", Recipients: []string{"b"}, Body: []byte("test")}
	}
	first, err := s.AcceptMailChecked(ctx, "k", msg("first"), time.Now(), func(*sql.Tx) error { return nil }, nil)
	if err != nil || first != "first" {
		t.Fatal(first, err)
	}
	count := func(table string) (n int) {
		t.Helper()
		if err := s.db.QueryRow("SELECT count(*) FROM " + table).Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	denied := errors.New("no longer allowed")
	refuse := func(*sql.Tx) error { return denied }

	// The first-send path.
	if got, err := s.AcceptMailChecked(ctx, "k", msg("again"), time.Now(), refuse, nil); err != denied || got != "" {
		t.Fatalf("retry after revocation: %q %v", got, err)
	}
	// A new key is refused the same way, and the check ran before anything was written.
	if _, err := s.AcceptMailChecked(ctx, "k2", msg("second"), time.Now(), refuse, nil); err != denied {
		t.Fatal(err)
	}
	// The batched path, with an allowed neighbour that must still commit.
	retry := &mailWrite{ctx: ctx, key: "k", at: time.Now(), msg: msg("batched-retry"), check: refuse}
	fresh := &mailWrite{ctx: ctx, key: "k3", at: time.Now(), msg: msg("third"), check: func(*sql.Tx) error { return nil }}
	if err := s.commitMail([]*mailWrite{retry, fresh}); err != nil {
		t.Fatal(err)
	}
	if retry.err != denied || retry.id != "" || retry.inserted || fresh.err != nil || !fresh.inserted {
		t.Fatalf("batch: retry %+v fresh %+v", retry, fresh)
	}
	// The drain path for a single queued write.
	one := &mailWrite{ctx: ctx, key: "k", at: time.Now(), msg: msg("drained"), check: refuse, done: make(chan struct{})}
	s.drainMail([]*mailWrite{one})
	if one.err != denied || one.id != "" {
		t.Fatalf("drain: %+v", one)
	}
	if count("messages") != 2 || count("operations") != 2 {
		t.Fatalf("messages %d operations %d, want 2 and 2", count("messages"), count("operations"))
	}
}

// A record callback that answers Existing makes the send write nothing and keeps only the send key, bound to the stored
// id, on the single path and in a batch; a retry of that key gets the same answer.
func TestExistingAnswersWithTheStoredIDAndWritesNothingElse(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "store.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	ctx := context.Background()
	msg := func(id string) Message {
		return Message{ID: id, Sender: "a", Recipients: []string{"b"}, Body: []byte("test")}
	}
	if _, err := s.AcceptMail(ctx, "orig", msg("orig"), time.Now(), nil); err != nil {
		t.Fatal(err)
	}
	count := func(table string) (n int) {
		t.Helper()
		if err := s.db.QueryRow("SELECT count(*) FROM " + table).Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	same := func(*sql.Tx) error { return &Existing{ID: "orig"} }
	got, err := s.AcceptMailChecked(ctx, "single", msg("m1"), time.Now(), nil, same)
	if err != nil || got != "orig" {
		t.Fatalf("single path: %q %v", got, err)
	}
	// the batch path, with a neighbour that commits
	neighbour := &mailWrite{ctx: ctx, key: "n", at: time.Now(), msg: msg("neighbour")}
	repeat := &mailWrite{ctx: ctx, key: "batched", at: time.Now(), msg: msg("m2"), record: same}
	if err := s.commitMail([]*mailWrite{neighbour, repeat}); err != nil {
		t.Fatal(err)
	}
	if neighbour.err != nil || repeat.err != nil || repeat.id != "orig" || repeat.inserted {
		t.Fatalf("batch: %+v %+v", neighbour, repeat)
	}
	if count("messages") != 2 || count("deliveries") != 2 || count("operations") != 4 {
		t.Fatalf("messages %d deliveries %d operations %d, want 2 2 4", count("messages"), count("deliveries"), count("operations"))
	}
	for _, key := range []string{"single", "batched"} {
		if got, err := s.AcceptMail(ctx, key, msg("x-"+key), time.Now(), nil); err != nil || got != "orig" {
			t.Fatalf("retry of %s: %q %v", key, got, err)
		}
	}
	if count("messages") != 2 {
		t.Fatal("a retry wrote a message")
	}
}
