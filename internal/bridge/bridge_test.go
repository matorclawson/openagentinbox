package bridge

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"
)

// ---- the transport: this test binary run as a command (no shell, no scripts) -------------------------------------

func TestTransportHelper(t *testing.T) {
	var mode, record string
	for i, a := range os.Args {
		if a == "--" && len(os.Args) > i+2 {
			mode, record = os.Args[i+1], os.Args[i+2]
		}
	}
	if mode == "" {
		return // an ordinary test run
	}
	logf := func(s string) {
		f, _ := os.OpenFile(record, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0600)
		fmt.Fprintf(f, "%s %d\n", s, time.Now().UnixNano())
		f.Close()
	}
	var in Envelope
	json.NewDecoder(os.Stdin).Decode(&in)
	logf("start " + in.MessageID)
	reply := map[string]any{"reply_to": in.MessageID, "to": in.From, "subject": "Re: " + in.Subject, "body": "done " + in.InputID}
	emit := func() { json.NewEncoder(os.Stdout).Encode(reply) }
	switch mode {
	case "echo":
		emit()
	case "firstfails": // the first message of a thread fails; every other is answered
		if in.MessageID == "m001" {
			os.Exit(1)
		}
		emit()
	case "slow":
		time.Sleep(300 * time.Millisecond)
		emit()
	case "fail":
		fmt.Fprintln(os.Stderr, "boom")
		os.Exit(1)
	case "malformed":
		fmt.Println("not json")
	case "extra":
		emit()
		emit()
	case "unknown":
		reply["extra"] = 1
		emit()
	case "hang":
		time.Sleep(time.Hour)
	case "structured":
		reply["structured"] = map[string]any{"kind": "patch_report"}
		emit()
	case "nullstructured":
		reply["structured"] = nil
		emit()
	case "wrongto":
		reply["to"] = "someone-else"
		emit()
	case "wrongreply":
		reply["reply_to"] = "another-message"
		emit()
	case "bigout":
		fmt.Print(strings.Repeat("x", MaxOutputBytes+10))
	case "flood":
		// keeps writing well past both limits, then exits 0: it only finishes if the parent keeps draining
		chunk := strings.Repeat("y", 4096)
		for i := 0; i < (MaxOutputBytes*4)/4096; i++ {
			fmt.Print(chunk)
			fmt.Fprint(os.Stderr, chunk)
		}
	case "env":
		reply["body"] = strings.Join(os.Environ(), "|")
		emit()
	}
	logf("end " + in.MessageID)
	os.Exit(0)
}

func transport(mode, record string) []string {
	return []string{os.Args[0], "-test.run=^TestTransportHelper$", "--", mode, record}
}

// ---- fakes ----------------------------------------------------------------------------------------------------

type fakeSource struct {
	mu       sync.Mutex
	msgs     []Message // arrival order; seq is index+1
	pageSize int
	onPage   func(n int) // called before each page is served
	readErr  func(id string) error
	pages    int
}

func (s *fakeSource) add(thread, from string) string {
	s.mu.Lock()
	defer s.mu.Unlock()
	id := fmt.Sprintf("m%03d", len(s.msgs)+1)
	s.msgs = append(s.msgs, Message{ID: id, Thread: thread, From: from, Subject: "S " + id, Body: "body " + id})
	return id
}

func (s *fakeSource) Page(_ context.Context, before int64) ([]Row, int64, error) {
	s.mu.Lock()
	n := s.pages
	s.pages++
	hook := s.onPage
	s.mu.Unlock()
	if hook != nil {
		hook(n)
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	size := s.pageSize
	if size == 0 {
		size = 40
	}
	var rows []Row
	for i := len(s.msgs) - 1; i >= 0 && len(rows) <= size; i-- {
		seq := int64(i + 1)
		if before == 0 || seq < before {
			rows = append(rows, Row{Seq: seq, ID: s.msgs[i].ID, Src: s.msgs[i].From})
		}
	}
	if len(rows) > size {
		return rows[:size], rows[size-1].Seq, nil
	}
	return rows, 0, nil
}

func (s *fakeSource) Read(_ context.Context, id string) (*Message, error) {
	if s.readErr != nil {
		if err := s.readErr(id); err != nil {
			return nil, err
		}
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	for _, m := range s.msgs {
		if m.ID == id {
			c := m
			return &c, nil
		}
	}
	return nil, errors.New("no such message")
}

// fakePoster behaves like the daemon's send key: the same key returns the first message's id.
type fakePoster struct {
	mu      sync.Mutex
	byKey   map[string]string
	posts   []Reply
	keys    []string
	next    int
	before  func(n int) error // fail without storing (the request never arrived)
	after   func(n int) error // store, then fail (the answer was lost)
	refuse  error
	attempt int
}

func (p *fakePoster) Post(_ context.Context, r Reply, key string) (string, error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.attempt++
	if p.refuse != nil {
		return "", fmt.Errorf("%w: %v", ErrRefused, p.refuse)
	}
	if p.before != nil {
		if err := p.before(p.attempt); err != nil {
			return "", err
		}
	}
	if p.byKey == nil {
		p.byKey = map[string]string{}
	}
	id, ok := p.byKey[key]
	if !ok {
		p.next++
		id = fmt.Sprintf("d%03d", p.next)
		p.byKey[key] = id
		p.posts = append(p.posts, r)
		p.keys = append(p.keys, key)
	}
	if p.after != nil {
		if err := p.after(p.attempt); err != nil {
			return "", err
		}
	}
	return id, nil
}

// ---- helpers -----------------------------------------------------------------------------------------------------

var testID = Identity{Origin: "https://inbox.example", Seat: "worker", MailboxID: "0123456789abcdef0123456789abcdef"}

type rig struct {
	t      *testing.T
	dir    string
	record string
	src    *fakeSource
	post   *fakePoster
	b      *Bridge
}

func newRig(t *testing.T, mode string) *rig {
	t.Helper()
	dir := t.TempDir()
	r := &rig{t: t, dir: filepath.Join(dir, "state"), record: filepath.Join(dir, "record"), src: &fakeSource{}, post: &fakePoster{}}
	r.open(mode, 0)
	return r
}

func (r *rig) open(mode string, top int64) {
	r.t.Helper()
	l, err := Open(r.dir, testID, top)
	if err != nil {
		r.t.Fatal(err)
	}
	r.t.Cleanup(func() { l.Close() })
	r.b = &Bridge{Ledger: l, Source: r.src, Poster: r.post, Seat: testID.Seat, Origin: testID.Origin, Command: transport(mode, r.record), Timeout: 5 * time.Second, MaxConcurrent: 2, MaxAttempts: 3}
}

func (r *rig) restart(mode string) {
	r.t.Helper()
	r.b.Ledger.Close()
	r.open(mode, 0)
}

func (r *rig) runs() (starts, ends []string) {
	b, _ := os.ReadFile(r.record)
	for _, line := range strings.Split(strings.TrimSpace(string(b)), "\n") {
		f := strings.Fields(line)
		if len(f) == 3 && f[0] == "start" {
			starts = append(starts, f[1])
		}
		if len(f) == 3 && f[0] == "end" {
			ends = append(ends, f[1])
		}
	}
	return
}

func (r *rig) item(id string) *Item {
	r.t.Helper()
	it, err := r.b.Ledger.Get(id)
	if err != nil || it == nil {
		r.t.Fatalf("item %s: %v %v", id, it, err)
	}
	return it
}

func (r *rig) scanAndPass() error {
	r.t.Helper()
	if _, err := r.b.Scan(context.Background()); err != nil {
		return err
	}
	_, err := r.b.Pass(context.Background())
	return err
}

// ---- tests -------------------------------------------------------------------------------------------------------

func TestEchoPostsAThreadedReplyToTheSenderOnce(t *testing.T) {
	r := newRig(t, "echo")
	id := r.src.add("T1", "sparring")
	if err := r.scanAndPass(); err != nil {
		t.Fatal(err)
	}
	it := r.item(id)
	if it.State != Posted || it.DaemonID != "d001" || it.Key == "" {
		t.Fatalf("item %+v", it)
	}
	if len(r.post.posts) != 1 {
		t.Fatalf("%d posts", len(r.post.posts))
	}
	p := r.post.posts[0]
	if p.ReplyTo != id || p.To != "sparring" || p.Subject != "Re: S "+id || !strings.HasPrefix(p.Body, "done ") {
		t.Fatalf("reply %+v", p)
	}
	for i := 0; i < 2; i++ { // nothing more happens on later passes
		if err := r.scanAndPass(); err != nil {
			t.Fatal(err)
		}
	}
	if starts, _ := r.runs(); len(starts) != 1 || len(r.post.posts) != 1 {
		t.Fatalf("transport runs %v, posts %d", starts, len(r.post.posts))
	}
}

func TestTransportFailuresPostNothingAndEndDead(t *testing.T) {
	for _, mode := range []string{"fail", "malformed", "extra", "unknown", "wrongto", "wrongreply", "bigout", "hang"} {
		t.Run(mode, func(t *testing.T) {
			r := newRig(t, mode)
			r.b.Timeout = 300 * time.Millisecond
			id := r.src.add("T1", "sparring")
			var start = time.Now()
			for pass := 1; pass <= 4; pass++ {
				if err := r.scanAndPass(); err != nil {
					t.Fatal(err)
				}
				it := r.item(id)
				if len(r.post.posts) != 0 || r.post.attempt != 0 {
					t.Fatalf("pass %d posted %d", pass, len(r.post.posts))
				}
				if pass < 3 && (it.State != Staged || it.Attempts != pass || it.LastError == "") {
					t.Fatalf("pass %d: %+v", pass, it)
				}
			}
			it := r.item(id)
			if it.State != Dead || it.Attempts != 3 || it.Reply != nil || it.Key != "" {
				t.Fatalf("final %+v", it)
			}
			if mode == "hang" && time.Since(start) > 4*time.Second {
				t.Fatalf("hang took %s", time.Since(start))
			}
		})
	}
}

func TestStructuredOutputIsRejectedCleanly(t *testing.T) {
	r := newRig(t, "structured")
	id := r.src.add("T1", "sparring")
	if err := r.scanAndPass(); err != nil {
		t.Fatal(err)
	}
	it := r.item(id)
	if it.State != Dead || it.Reason != StructuredUnsupported || it.Reply != nil || r.post.attempt != 0 {
		t.Fatalf("%+v attempts to post %d", it, r.post.attempt)
	}
	// a null structured member is no structured data
	r2 := newRig(t, "nullstructured")
	id = r2.src.add("T1", "sparring")
	if err := r2.scanAndPass(); err != nil || r2.item(id).State != Posted {
		t.Fatalf("%v %+v", err, r2.item(id))
	}
}

func TestTransportEnvironmentIsScrubbed(t *testing.T) {
	t.Setenv("OPENAGENTINBOX_PROFILE", "/secret/profile")
	t.Setenv("SOME_TOKEN", "hunter2")
	r := newRig(t, "env")
	r.src.add("T1", "sparring")
	if err := r.scanAndPass(); err != nil {
		t.Fatal(err)
	}
	body := r.post.posts[0].Body
	if strings.Contains(body, "secret") || strings.Contains(body, "hunter2") || strings.Contains(body, "OPENAGENTINBOX") {
		t.Fatalf("the transport saw %q", body)
	}
}

// The reply is saved with its key before the first post; a lost answer is recovered with the same key and the transport
// is not run again.
func TestLostResponseIsRecoveredWithTheSameKeyAndNoSecondRun(t *testing.T) {
	r := newRig(t, "echo")
	id := r.src.add("T1", "sparring")
	r.post.after = func(n int) error { return errors.New("connection reset") } // stored, answer lost
	if err := r.scanAndPass(); err == nil {
		t.Fatal("the lost answer was not reported")
	}
	it := r.item(id)
	if it.State != Ready || it.Key == "" || it.Reply == nil {
		t.Fatalf("%+v", it)
	}
	key, reply := it.Key, *it.Reply
	r.post.after = nil
	r.restart("echo") // a new process on the same state
	if err := r.scanAndPass(); err != nil {
		t.Fatal(err)
	}
	it = r.item(id)
	if it.State != Posted || it.DaemonID != "d001" || it.Key != key || *it.Reply != reply {
		t.Fatalf("%+v", it)
	}
	if len(r.post.posts) != 1 || r.post.attempt != 2 {
		t.Fatalf("%d messages after %d attempts", len(r.post.posts), r.post.attempt)
	}
	if starts, _ := r.runs(); len(starts) != 1 {
		t.Fatalf("transport ran %d times", len(starts))
	}
}

// A crash at each durable transition leaves one reply and a finished ledger, and the transport runs again only when its
// output was never saved.
func TestKillPoints(t *testing.T) {
	cases := []struct {
		name      string
		failSave  func(n int, it *Item) bool // fail the nth save of an item
		wantRuns  int
		afterPost bool
	}{
		{"before the attempt is counted", func(n int, it *Item) bool { return n == 1 }, 1, false},
		{"after the run, before the output is saved", func(n int, it *Item) bool { return n == 2 }, 2, false},
		{"after the output is saved, before the post", func(n int, it *Item) bool { return false }, 1, false},
		{"after the post, before it is recorded", func(n int, it *Item) bool { return n == 3 }, 1, true},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			r := newRig(t, "echo")
			id := r.src.add("T1", "sparring")
			if _, err := r.b.Scan(context.Background()); err != nil {
				t.Fatal(err)
			}
			saves := 0
			r.b.Ledger.failSave = func(it *Item) bool { saves++; return c.failSave(saves, it) }
			if c.name == "after the output is saved, before the post" {
				r.post.before = func(n int) error {
					if n == 1 {
						return errors.New("killed before the request left")
					}
					return nil
				}
			}
			r.b.Pass(context.Background()) // the "crash"
			r.b.Ledger.failSave = nil
			r.post.before = nil
			r.restart("echo")
			if err := r.scanAndPass(); err != nil {
				t.Fatal(err)
			}
			it := r.item(id)
			if it.State != Posted || len(r.post.posts) != 1 {
				t.Fatalf("%+v, %d messages", it, len(r.post.posts))
			}
			if starts, _ := r.runs(); len(starts) != c.wantRuns {
				t.Fatalf("transport ran %d times, want %d", len(starts), c.wantRuns)
			}
			if c.afterPost && r.post.attempt != 2 {
				t.Fatalf("attempts %d", r.post.attempt)
			}
		})
	}
}

func TestDaemonRefusalIsDeadAndNotRetried(t *testing.T) {
	r := newRig(t, "echo")
	id := r.src.add("T1", "sparring")
	r.post.refuse = errors.New("409 conflict")
	if err := r.scanAndPass(); err != nil {
		t.Fatal(err)
	}
	it := r.item(id)
	if it.State != Dead || !strings.Contains(it.Reason, "conflict") {
		t.Fatalf("%+v", it)
	}
	r.post.refuse = nil
	r.scanAndPass()
	if r.post.attempt != 1 || len(r.post.posts) != 0 {
		t.Fatalf("a dead item was retried: %d attempts", r.post.attempt)
	}
}

func TestScanPagesBoundaryAndRestart(t *testing.T) {
	r := newRig(t, "echo")
	r.src.pageSize = 7
	for i := 0; i < 100; i++ {
		r.src.add(fmt.Sprintf("T%d", i%5), "sparring")
	}
	// a read fails once mid-staging: the boundary must not move past what is staged
	failedOnce := false
	r.src.readErr = func(id string) error {
		if id == "m050" && !failedOnce {
			failedOnce = true
			return errors.New("read failed")
		}
		return nil
	}
	if _, err := r.b.Scan(context.Background()); err == nil {
		t.Fatal("the failed read was not reported")
	}
	if r.b.Ledger.Boundary() != 0 {
		t.Fatalf("boundary moved to %d before every message was staged", r.b.Ledger.Boundary())
	}
	// restart; an arrival lands between two page fetches of the next scan
	r.restart("echo")
	injected := false
	r.src.pages = 0
	r.src.onPage = func(n int) {
		if n == 3 && !injected {
			injected = true
			r.src.add("T9", "sparring")
		}
	}
	n, err := r.b.Scan(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	items, _ := r.b.Ledger.List()
	if len(items) != 100 || r.b.Ledger.Boundary() != 100 {
		t.Fatalf("%d items staged (%d this scan), boundary %d: the arrival during paging belongs to the next scan", len(items), n, r.b.Ledger.Boundary())
	}
	// the next scan picks up the arrival, and nothing is staged twice
	n, err = r.b.Scan(context.Background())
	if err != nil || n != 1 {
		t.Fatalf("second scan staged %d: %v", n, err)
	}
	items, _ = r.b.Ledger.List()
	seen := map[string]bool{}
	for _, it := range items {
		if seen[it.MessageID] {
			t.Fatalf("%s twice", it.MessageID)
		}
		seen[it.MessageID] = true
	}
	if len(items) != 101 {
		t.Fatalf("%d items", len(items))
	}
}

func TestInitialBacklogIsNotReplayedAndRollbackStops(t *testing.T) {
	r := newRig(t, "echo")
	for i := 0; i < 3; i++ {
		r.src.add("T1", "sparring")
	}
	// a ledger created now starts at the top: the three earlier messages are not work
	r.b.Ledger.Close()
	r.dir = filepath.Join(filepath.Dir(r.dir), "fresh")
	r.open("echo", 3)
	if n, err := r.b.Scan(context.Background()); err != nil || n != 0 {
		t.Fatalf("backlog replayed: %d %v", n, err)
	}
	id := r.src.add("T1", "sparring")
	if err := r.scanAndPass(); err != nil || r.item(id).State != Posted {
		t.Fatalf("%v %+v", err, r.item(id))
	}
	// the server comes back older than the ledger: stop
	r.src.mu.Lock()
	r.src.msgs = r.src.msgs[:2]
	r.src.mu.Unlock()
	if _, err := r.b.Scan(context.Background()); !errors.Is(err, ErrRollback) {
		t.Fatalf("restored mailbox: %v", err)
	}
}

func TestOwnMailIsNotWork(t *testing.T) {
	r := newRig(t, "echo")
	r.src.add("T1", testID.Seat)
	other := r.src.add("T2", "sparring")
	if err := r.scanAndPass(); err != nil {
		t.Fatal(err)
	}
	items, _ := r.b.Ledger.List()
	if len(items) != 1 || items[0].MessageID != other || r.b.Ledger.Boundary() != 2 {
		t.Fatalf("%+v boundary %d", items, r.b.Ledger.Boundary())
	}
}

func maxOverlap(t *testing.T, record string) (peak int, order []string) {
	b, _ := os.ReadFile(record)
	type ev struct {
		at   int64
		kind string
		id   string
	}
	var evs []ev
	for _, line := range strings.Split(strings.TrimSpace(string(b)), "\n") {
		f := strings.Fields(line)
		at, _ := strconv.ParseInt(f[2], 10, 64)
		evs = append(evs, ev{at, f[0], f[1]})
	}
	sort.Slice(evs, func(i, j int) bool { return evs[i].at < evs[j].at })
	cur := 0
	for _, e := range evs {
		if e.kind == "start" {
			cur++
			peak = max(peak, cur)
		} else {
			cur--
		}
		order = append(order, e.kind+" "+e.id)
	}
	return
}

func TestConcurrencyLimitAndSameThreadOrder(t *testing.T) {
	r := newRig(t, "slow")
	r.b.MaxConcurrent = 2
	for i := 0; i < 4; i++ {
		r.src.add(fmt.Sprintf("T%d", i), "sparring") // four independent threads
	}
	if err := r.scanAndPass(); err != nil {
		t.Fatal(err)
	}
	if peak, _ := maxOverlap(t, r.record); peak != 2 {
		t.Fatalf("peak concurrent transport runs %d, want exactly the limit 2", peak)
	}
	// two messages of one thread are never run at once and keep their arrival order
	r2 := newRig(t, "slow")
	r2.b.MaxConcurrent = 4
	a, b := r2.src.add("TX", "sparring"), r2.src.add("TX", "sparring")
	if err := r2.scanAndPass(); err != nil {
		t.Fatal(err)
	}
	peak, order := maxOverlap(t, r2.record)
	want := []string{"start " + a, "end " + a, "start " + b, "end " + b}
	if peak != 1 || strings.Join(order, ",") != strings.Join(want, ",") {
		t.Fatalf("peak %d order %v, want %v", peak, order, want)
	}
}

func TestShutdownKillsTheTransportAndLosesNothing(t *testing.T) {
	r := newRig(t, "hang")
	id := r.src.add("T1", "sparring")
	ctx, cancel := context.WithCancel(context.Background())
	go func() { time.Sleep(300 * time.Millisecond); cancel() }()
	start := time.Now()
	r.b.Scan(context.Background())
	_, err := r.b.Pass(ctx)
	if !errors.Is(err, context.Canceled) || time.Since(start) > 3*time.Second {
		t.Fatalf("%v after %s", err, time.Since(start))
	}
	if it := r.item(id); it.State != Staged || it.Attempts != 1 {
		t.Fatalf("%+v", it)
	}
	r.restart("echo")
	if err := r.scanAndPass(); err != nil || r.item(id).State != Posted {
		t.Fatalf("%v %+v", err, r.item(id))
	}
}

func TestStateDirectoryIsPrivateSingleOwnerAndBoundToOneMailbox(t *testing.T) {
	r := newRig(t, "echo")
	if st, err := os.Stat(r.dir); err != nil || st.Mode().Perm() != 0700 {
		t.Fatalf("%v %v", st, err)
	}
	if _, err := Open(r.dir, testID, 0); !errors.Is(err, ErrLocked) {
		t.Fatalf("second owner: %v", err)
	}
	r.b.Ledger.Close()
	other := testID
	other.MailboxID = "ffffffffffffffffffffffffffffffff"
	if _, err := Open(r.dir, other, 0); !errors.Is(err, ErrIdentity) {
		t.Fatalf("another mailbox: %v", err)
	}
	other = testID
	other.Origin = "https://elsewhere.example"
	if _, err := Open(r.dir, other, 0); !errors.Is(err, ErrIdentity) {
		t.Fatalf("another origin: %v", err)
	}
}

func TestCorruptStateFailsClosed(t *testing.T) {
	r := newRig(t, "echo")
	id := r.src.add("T1", "sparring")
	r.b.Scan(context.Background())
	if err := os.WriteFile(filepath.Join(r.dir, "items", id+".json"), []byte("{broken"), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := r.b.Pass(context.Background()); err == nil || r.post.attempt != 0 {
		t.Fatalf("corrupt item accepted: %v", err)
	}
	r.b.Ledger.Close()
	if err := os.WriteFile(filepath.Join(r.dir, "meta.json"), []byte("{broken"), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := Open(r.dir, testID, 0); err == nil {
		t.Fatal("corrupt metadata accepted")
	}
}

// A thread waits on its oldest unfinished message: while it is retried, its later messages are not run; once it is dead
// they go on. Another thread is not held up.
func TestAThreadWaitsForItsOldestMessage(t *testing.T) {
	r := newRig(t, "firstfails")
	a, b, other := r.src.add("TX", "sparring"), r.src.add("TX", "sparring"), r.src.add("TY", "sparring")
	for pass := 1; pass <= 2; pass++ {
		if err := r.scanAndPass(); err != nil {
			t.Fatal(err)
		}
		if it := r.item(b); it.State != Staged || it.Attempts != 0 {
			t.Fatalf("pass %d: the later message ran while the first was being retried: %+v", pass, it)
		}
		if it := r.item(other); it.State != Posted {
			t.Fatalf("pass %d: another thread was held up: %+v", pass, it)
		}
	}
	if err := r.scanAndPass(); err != nil { // third failure: the first is dead and the second goes on in this pass
		t.Fatal(err)
	}
	if r.item(a).State != Dead || r.item(b).State != Posted {
		t.Fatalf("%+v %+v", r.item(a), r.item(b))
	}
}

// A failed metadata save is reported, the in-memory boundary does not run ahead of it, and a retry scans again, saves,
// and loses nothing; a later successful save cannot persist a boundary the failed one never wrote.
func TestFailedBoundarySaveIsReportedAndRetried(t *testing.T) {
	r := newRig(t, "echo")
	for i := 0; i < 3; i++ {
		r.src.add("T1", "sparring")
	}
	fail := true
	r.b.Ledger.failMeta = func() bool { return fail }
	if _, err := r.b.Scan(context.Background()); err == nil {
		t.Fatal("the failed save was not reported")
	}
	if got := r.b.Ledger.Boundary(); got != 0 {
		t.Fatalf("boundary %d after a failed save", got)
	}
	if _, err := r.b.Scan(context.Background()); err == nil || r.b.Ledger.Boundary() != 0 {
		t.Fatalf("the retry hid the failure: %v, boundary %d", err, r.b.Ledger.Boundary())
	}
	fail = false
	n, err := r.b.Scan(context.Background())
	if err != nil || n != 0 { // the three messages were staged by the first scan; nothing is staged twice
		t.Fatalf("%d %v", n, err)
	}
	if r.b.Ledger.Boundary() != 3 {
		t.Fatalf("boundary %d", r.b.Ledger.Boundary())
	}
	// and what is on disk is the boundary that was saved
	r.restart("echo")
	if r.b.Ledger.Boundary() != 3 {
		t.Fatalf("saved boundary %d", r.b.Ledger.Boundary())
	}
	items, _ := r.b.Ledger.List()
	if len(items) != 3 {
		t.Fatalf("%d items", len(items))
	}
}

func TestEmptyMailboxBehindAPositiveBoundaryStops(t *testing.T) {
	r := newRig(t, "echo")
	r.src.add("T1", "sparring")
	if err := r.scanAndPass(); err != nil {
		t.Fatal(err)
	}
	r.src.mu.Lock()
	r.src.msgs = nil
	r.src.mu.Unlock()
	if _, err := r.b.Scan(context.Background()); !errors.Is(err, ErrRollback) {
		t.Fatalf("an emptied mailbox: %v", err)
	}
	// a brand-new, empty mailbox is not a rollback
	r2 := newRig(t, "echo")
	if _, err := r2.b.Scan(context.Background()); err != nil {
		t.Fatalf("an empty new mailbox: %v", err)
	}
}

func TestRunOverflowKeepsDrainingPipes(t *testing.T) {
	start := time.Now()
	_, err := run(context.Background(), transport("flood", ""), t.TempDir(), []byte("{}"), 20*time.Second)
	if err == nil || !strings.Contains(err.Error(), "more than") {
		t.Fatalf("want an overflow error, got %v", err)
	}
	if time.Since(start) > 10*time.Second {
		t.Fatalf("child was blocked on a full pipe until the timeout: %s", time.Since(start))
	}
}

func TestLimitBufReportsFullLength(t *testing.T) {
	l := &limitBuf{max: 4}
	for i := 0; i < 3; i++ {
		if n, err := l.Write([]byte("abcdef")); n != 6 || err != nil {
			t.Fatalf("write %d: n=%d err=%v", i, n, err)
		}
	}
	if !l.over || l.b.String() != "abcd" {
		t.Fatalf("over=%v kept=%q", l.over, l.b.String())
	}
}

// A file that is valid JSON but impossible for its state must fail closed, not panic the runner.
func TestSemanticallyCorruptItemFailsClosed(t *testing.T) {
	cases := map[string]func(m map[string]any){
		"ready without reply": func(m map[string]any) { m["state"] = "ready"; delete(m, "reply"); m["key"] = "k" },
		"ready without key": func(m map[string]any) {
			m["state"] = "ready"
			m["reply"] = map[string]any{"reply_to": "x"}
			delete(m, "key")
		},
		"posted without daemon": func(m map[string]any) { m["state"] = "posted"; m["reply"] = map[string]any{}; m["key"] = "k" },
		"posted without reply":  func(m map[string]any) { m["state"] = "posted"; m["key"] = "k"; m["daemon_id"] = "d" },
		"staged with a reply":   func(m map[string]any) { m["reply"] = map[string]any{} },
		"dead with daemon id":   func(m map[string]any) { m["state"] = "dead"; m["reason"] = "r"; m["daemon_id"] = "d" },
		"dead without reason":   func(m map[string]any) { m["state"] = "dead" },
		"unknown state":         func(m map[string]any) { m["state"] = "done" },
		"empty state":           func(m map[string]any) { m["state"] = "" },
		"negative attempts":     func(m map[string]any) { m["attempts"] = -1 },
	}
	for name, mutate := range cases {
		t.Run(name, func(t *testing.T) {
			r := newRig(t, "echo")
			id := r.src.add("T1", "sparring")
			if _, err := r.b.Scan(context.Background()); err != nil {
				t.Fatal(err)
			}
			p := filepath.Join(r.dir, "items", id+".json")
			raw, err := os.ReadFile(p)
			if err != nil {
				t.Fatal(err)
			}
			var m map[string]any
			if err := json.Unmarshal(raw, &m); err != nil {
				t.Fatal(err)
			}
			mutate(m)
			out, _ := json.Marshal(m)
			if err := os.WriteFile(p, out, 0600); err != nil {
				t.Fatal(err)
			}
			if _, err := r.b.Pass(context.Background()); err == nil || r.post.attempt != 0 {
				t.Fatalf("accepted: err=%v posts=%d", err, r.post.attempt)
			}
		})
	}
}

// A failure of the directory sync after the rename leaves the new file in place: the save reports an error, but the next
// run must continue from what is on disk, with one reply and the transport not run again when its output was saved.
func TestDirectorySyncFailureAfterRename(t *testing.T) {
	cases := []struct {
		name     string
		failNth  int // the nth durable write of the items directory fails its sync (after the rename)
		wantRuns int
	}{
		{"item staged", 1, 1},            // the staged file is on disk, the boundary is not: the rescan must not stage it twice
		{"attempt count written", 2, 1},  // write 1 stages the item; write 2 counts the attempt
		{"output and key written", 3, 1}, // the output is on disk, so the transport must not run again
		{"posted state written", 4, 1},   // the reply was posted and recorded on disk
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			r := newRig(t, "echo")
			id := r.src.add("T1", "sparring")
			writes := 0
			syncDir = func(d *os.File) error {
				if strings.HasSuffix(d.Name(), "items") {
					writes++
					if writes == c.failNth {
						return errors.New("injected directory sync failure")
					}
				}
				return d.Sync()
			}
			defer func() { syncDir = func(d *os.File) error { return d.Sync() } }()
			sawErr := false
			if _, err := r.b.Scan(context.Background()); err != nil {
				sawErr = true
			}
			if _, err := r.b.Pass(context.Background()); err != nil {
				sawErr = true
			}
			if !sawErr {
				t.Fatalf("the injected failure was never reported (writes seen: %d)", writes)
			}
			syncDir = func(d *os.File) error { return d.Sync() }
			r.restart("echo")
			if err := r.scanAndPass(); err != nil {
				t.Fatal(err)
			}
			it := r.item(id)
			if it.State != Posted || len(r.post.posts) != 1 {
				t.Fatalf("%+v, %d messages", it, len(r.post.posts))
			}
			if starts, _ := r.runs(); len(starts) != c.wantRuns {
				t.Fatalf("transport ran %d times, want %d", len(starts), c.wantRuns)
			}
		})
	}
}

// Lost metadata with items present fails closed for the same and for another identity; an interrupted first
// initialization (no items) starts again.
func TestMissingMetadataWithItemsFailsClosed(t *testing.T) {
	r := newRig(t, "echo")
	r.src.add("T1", "sparring")
	if _, err := r.b.Scan(context.Background()); err != nil {
		t.Fatal(err)
	}
	r.b.Ledger.Close()
	if err := os.Remove(filepath.Join(r.dir, "meta.json")); err != nil {
		t.Fatal(err)
	}
	other := testID
	other.MailboxID = "another-mailbox"
	for name, id := range map[string]Identity{"same identity": testID, "another identity": other} {
		if l, err := Open(r.dir, id, 99); !errors.Is(err, ErrMetaMissing) {
			if l != nil {
				l.Close()
			}
			t.Fatalf("%s: %v", name, err)
		}
	}
	if _, err := os.Stat(filepath.Join(r.dir, "meta.json")); !os.IsNotExist(err) {
		t.Fatal("metadata was recreated")
	}
}

func TestInterruptedFirstInitializationStartsAgain(t *testing.T) {
	dir := t.TempDir()
	if err := os.MkdirAll(filepath.Join(dir, "items"), 0700); err != nil {
		t.Fatal(err)
	}
	l, err := Open(dir, testID, 7)
	if err != nil {
		t.Fatalf("an empty directory without metadata must initialize: %v", err)
	}
	defer l.Close()
	if l.Boundary() != 7 {
		t.Fatalf("boundary %d", l.Boundary())
	}
}

// A state directory written by the Rust bridge (a real drill run: three replies, a restart, one structured dead letter)
// opens in the Go ledger, lists, and keeps its meaning. The Rust writer is compact JSON; the field names are the same.
func TestOpensStateWrittenByTheRustBridge(t *testing.T) {
	src := filepath.Join("testdata", "rust-written-state")
	dir := t.TempDir()
	if err := os.MkdirAll(filepath.Join(dir, "items"), 0700); err != nil {
		t.Fatal(err)
	}
	copyFile := func(from, to string) {
		b, err := os.ReadFile(from)
		if err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(to, b, 0600); err != nil {
			t.Fatal(err)
		}
	}
	copyFile(filepath.Join(src, "meta.json"), filepath.Join(dir, "meta.json"))
	ents, err := os.ReadDir(filepath.Join(src, "items"))
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range ents {
		copyFile(filepath.Join(src, "items", e.Name()), filepath.Join(dir, "items", e.Name()))
	}
	var m meta
	raw, _ := os.ReadFile(filepath.Join(dir, "meta.json"))
	if err := json.Unmarshal(raw, &m); err != nil {
		t.Fatal(err)
	}
	l, err := Open(dir, m.Identity, 0)
	if err != nil {
		t.Fatalf("the Go ledger refused Rust-written state: %v", err)
	}
	defer l.Close()
	if l.Boundary() != m.Boundary || m.Boundary == 0 {
		t.Fatalf("boundary %d, metadata %d", l.Boundary(), m.Boundary)
	}
	items, err := l.List()
	if err != nil {
		t.Fatalf("a Rust-written item failed the Go state validation: %v", err)
	}
	count := map[string]int{}
	for _, it := range items {
		count[it.State]++
		if it.State == Posted && (it.Reply == nil || it.Key == "" || it.DaemonID == "") {
			t.Fatalf("posted item without its reply, key or daemon id: %+v", it)
		}
		if it.State == Dead && it.Reason != StructuredUnsupported {
			t.Fatalf("dead reason %q", it.Reason)
		}
	}
	if count[Posted] != 4 || count[Dead] != 1 || len(items) != 5 {
		t.Fatalf("states %v", count)
	}
	if ok, err := l.Stage(*items[0]); err != nil || ok {
		t.Fatalf("a message already staged was staged again: %v %v", ok, err)
	}
}
