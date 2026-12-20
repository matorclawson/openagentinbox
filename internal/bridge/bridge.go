package bridge

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"sync"
	"time"

	"github.com/google/uuid"
)

// Row is one inbox listing entry.
type Row struct {
	Seq int64
	ID  string
	Src string
}

// Message is a received message as read.
type Message struct {
	ID, Thread, From, Subject, Body string
}

// Source reads the seat's mailbox. Page lists newest first: before 0 starts at the newest, and next is 0 at the end.
type Source interface {
	Page(ctx context.Context, before int64) (rows []Row, next int64, err error)
	Read(ctx context.Context, id string) (*Message, error)
}

// ErrRefused is wrapped by a Poster when the daemon answered and said no (a definite outcome); any other error means the
// outcome is unknown and the same request is sent again with the same key.
var ErrRefused = errors.New("refused by the daemon")

// Poster posts one threaded reply with a caller-chosen send key.
type Poster interface {
	Post(ctx context.Context, r Reply, key string) (daemonID string, err error)
}

// ErrRollback means the mailbox is behind the ledger: the server was restored or replaced. The bridge stops rather than
// guess which of its records still exist there.
var ErrRollback = errors.New("mailbox is behind the ledger boundary: the server may have been restored; reset the state directory after checking")

// Bridge ties a ledger to a mailbox, a transport command and a poster.
type Bridge struct {
	Ledger        *Ledger
	Source        Source
	Poster        Poster
	Seat, Origin  string
	Command       []string
	Timeout       time.Duration // per transport run
	MaxConcurrent int           // transport runs at once, across threads
	MaxAttempts   int           // transport runs per message before it is dead
	Log           func(format string, a ...any)
}

func (b *Bridge) logf(f string, a ...any) {
	if b.Log != nil {
		b.Log(f, a...)
	}
}

// Scan stages every message newer than the ledger's boundary and then moves the boundary. A crash before the move only
// repeats the scan: staging is idempotent.
func (b *Bridge) Scan(ctx context.Context) (staged int, err error) {
	bound := b.Ledger.Boundary()
	var rows []Row
	seen := map[string]bool{}
	var before int64
	first := true
done:
	for {
		page, next, err := b.Source.Page(ctx, before)
		if err != nil {
			return 0, err
		}
		// A mailbox whose newest message is older than the boundary, or that is empty although the ledger has seen mail,
		// is not the one the ledger was built from.
		if first && (len(page) == 0 && bound > 0 || len(page) > 0 && page[0].Seq < bound) {
			return 0, ErrRollback
		}
		first = false
		for _, r := range page {
			if r.Seq <= bound {
				break done
			}
			if !seen[r.ID] {
				seen[r.ID] = true
				rows = append(rows, r)
			}
		}
		if next == 0 {
			break
		}
		before = next
	}
	sort.Slice(rows, func(i, j int) bool { return rows[i].Seq < rows[j].Seq })
	top := bound
	for _, r := range rows {
		if r.Seq > top {
			top = r.Seq
		}
		if r.Src == b.Seat {
			continue // a seat's own mail is not work for itself
		}
		m, err := b.Source.Read(ctx, r.ID)
		if err != nil {
			return staged, err
		}
		it := Item{MessageID: m.ID, Seq: r.Seq, Thread: m.Thread, From: m.From, Subject: m.Subject, Body: m.Body}
		if m.ID != r.ID || m.From == "" || m.Thread == "" {
			return staged, fmt.Errorf("message %s read back inconsistently", r.ID)
		}
		ok, err := b.Ledger.Stage(it)
		if err != nil {
			return staged, err
		}
		if ok {
			staged++
		}
	}
	return staged, b.Ledger.SetBoundary(top)
}

func (b *Bridge) inputID(id string) string {
	h := sha256.Sum256([]byte(b.Origin + "\x00" + b.Seat + "\x00" + id))
	return hex.EncodeToString(h[:])
}

// Pass advances every thread as far as it can go once: the oldest unfinished message of each thread is handled, in
// arrival order, and a thread's later messages wait for it. Threads run in parallel, with transport runs bounded by
// MaxConcurrent across all of them. It reports whether anything moved and the first error that is worth showing.
func (b *Bridge) Pass(ctx context.Context) (moved bool, err error) {
	items, err := b.Ledger.List()
	if err != nil {
		return false, err
	}
	threads := map[string][]*Item{}
	var order []string
	for _, it := range items {
		if it.State == Posted || it.State == Dead {
			continue
		}
		if _, ok := threads[it.Thread]; !ok {
			order = append(order, it.Thread)
		}
		threads[it.Thread] = append(threads[it.Thread], it)
	}
	slots := make(chan struct{}, max(1, b.MaxConcurrent))
	var mu sync.Mutex
	var wg sync.WaitGroup
	for _, t := range order {
		wg.Add(1)
		go func(list []*Item) {
			defer wg.Done()
			for _, it := range list {
				m, e := b.step(ctx, it, slots)
				mu.Lock()
				moved = moved || m
				if e != nil && err == nil {
					err = e
				}
				mu.Unlock()
				if e != nil || it.State != Posted && it.State != Dead {
					return // this thread waits on its oldest message
				}
			}
		}(threads[t])
	}
	wg.Wait()
	return moved, err
}

func (b *Bridge) dead(it *Item, reason string) error {
	it.State, it.Reason = Dead, reason
	b.logf("dead %s: %s", it.MessageID, reason)
	return b.Ledger.Save(it)
}

// step takes one item as far as it goes in this pass.
func (b *Bridge) step(ctx context.Context, it *Item, slots chan struct{}) (moved bool, err error) {
	if it.State == Staged {
		if it.Attempts >= b.MaxAttempts {
			return true, b.dead(it, fmt.Sprintf("out of attempts: %s", it.LastError))
		}
		select {
		case slots <- struct{}{}:
		case <-ctx.Done():
			return false, ctx.Err()
		}
		defer func() { <-slots }()
		// Count the run before it starts, so a crash during it is visible in the ledger.
		it.Attempts++
		if err := b.Ledger.Save(it); err != nil {
			return false, err
		}
		in := Envelope{Event: "oai.message.received", Seat: b.Seat, MessageID: it.MessageID, ThreadID: it.Thread, From: it.From, Subject: it.Subject, Body: it.Body, InputID: b.inputID(it.MessageID), Attempt: it.Attempts}
		input, _ := json.Marshal(in)
		work := filepath.Join(b.Ledger.dir, "work", it.MessageID)
		if err := os.MkdirAll(work, 0700); err != nil {
			return true, err
		}
		out, rerr := run(ctx, b.Command, work, input, b.Timeout)
		if ctx.Err() != nil {
			return true, ctx.Err() // shutdown: the run is not a failure of the message
		}
		var reply *Reply
		if rerr == nil {
			reply, rerr = parseOutput(out, in)
		}
		if errors.Is(rerr, errStructured) {
			return true, b.dead(it, StructuredUnsupported)
		}
		if rerr != nil {
			it.LastError = rerr.Error()
			b.logf("transport for %s failed (attempt %d): %v", it.MessageID, it.Attempts, rerr)
			if it.Attempts >= b.MaxAttempts {
				return true, b.dead(it, "out of attempts: "+it.LastError)
			}
			return true, b.Ledger.Save(it)
		}
		// The validated output and its send key are saved together, before any post.
		it.Reply, it.Key, it.State, it.LastError = reply, uuid.NewString(), Ready, ""
		if err := b.Ledger.Save(it); err != nil {
			return true, err
		}
	}
	if it.State == Ready {
		id, err := b.Poster.Post(ctx, *it.Reply, it.Key)
		switch {
		case err == nil:
			it.State, it.DaemonID = Posted, id
			return true, b.Ledger.Save(it)
		case errors.Is(err, ErrRefused):
			return true, b.dead(it, err.Error())
		default:
			it.LastError = err.Error() // outcome unknown: the same bytes and key go again
			if e := b.Ledger.Save(it); e != nil {
				return true, e
			}
			return true, err
		}
	}
	return false, nil
}
