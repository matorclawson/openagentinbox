// Package bridge is the host-side mail relay: it stages the mail a seat receives in a private ledger, hands each message
// to a transport command as one JSON envelope, validates the one JSON object the command prints, and posts it as a
// threaded reply with a send key that was made and saved before the first attempt.
//
// It knows nothing of any vendor, VM or orchestrator. Its guarantees, and their limits:
//   - A staged message is never lost and never staged twice (ledger files are written atomically and durably).
//   - The reply is posted with the same bytes and the same send key on every attempt, so a lost answer is recovered as
//     the daemon's original message while the daemon still holds the key (its operation record). A restored older
//     daemon store, or an expired key, can still produce a second reply; the bridge cannot detect that.
//   - The transport command runs at least once per message, not exactly once: a crash after it ran and before its output
//     was saved runs it again. Its envelope carries a stable input_id so the command can make its side effects idempotent.
package bridge

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"syscall"
	"time"
)

// States of a staged message.
const (
	Staged = "staged" // received and saved; the transport has not produced a valid output yet
	Ready  = "ready"  // a valid reply and its send key are saved; the post is not confirmed
	Posted = "posted" // the daemon accepted the reply; DaemonID is its message
	Dead   = "dead"   // refused or out of attempts; inspectable, never posted, never retried by itself
)

// Item is one staged message and everything the bridge decided about it.
type Item struct {
	MessageID string `json:"message_id"`
	Seq       int64  `json:"seq"`
	Thread    string `json:"thread"`
	From      string `json:"from"`
	Subject   string `json:"subject"`
	Body      string `json:"body"`
	State     string `json:"state"`
	Attempts  int    `json:"attempts"` // transport runs started
	LastError string `json:"last_error,omitempty"`
	Reply     *Reply `json:"reply,omitempty"`
	Key       string `json:"key,omitempty"`
	DaemonID  string `json:"daemon_id,omitempty"`
	Reason    string `json:"reason,omitempty"` // why a Dead item is dead
	Updated   string `json:"updated"`
}

// Reply is the validated transport output: always a plain threaded reply to the sender of the triggering message.
type Reply struct {
	ReplyTo string `json:"reply_to"`
	To      string `json:"to"`
	Subject string `json:"subject"`
	Body    string `json:"body"`
}

// Identity binds a state directory to one mailbox on one origin; a directory is never reused for another.
type Identity struct {
	Origin    string `json:"origin"`
	Seat      string `json:"seat"`
	MailboxID string `json:"mailbox_id"`
}

type meta struct {
	Identity Identity `json:"identity"`
	Boundary int64    `json:"boundary"` // highest inbox seq whose messages are all staged
}

// Ledger is the private state of one bridge process.
type Ledger struct {
	dir  string
	lock *os.File
	meta meta
	// failSave is a test hook: a true answer makes the save fail before it writes (a crash at that point).
	failSave func(*Item) bool
	// failMeta is a test hook: true makes the metadata save fail before it writes.
	failMeta func() bool
}

var idRE = regexp.MustCompile(`^[A-Za-z0-9._-]{1,128}$`)

// ErrLocked means another process owns the state directory.
var ErrLocked = errors.New("another bridge process owns this state directory")

// ErrMetaMissing means the directory holds staged items but no metadata: it is not initialized again.
var ErrMetaMissing = errors.New("state directory has items but no metadata; restore it or choose a new directory")

// ErrIdentity means the directory was made for another mailbox.
var ErrIdentity = errors.New("state directory belongs to another mailbox or origin")

// Open takes the directory's exclusive lock and checks (or records) its identity. top is the newest inbox seq now; a new
// ledger starts its boundary there, so mail that arrived before the bridge first ran is not replayed (see the design).
func Open(dir string, id Identity, top int64) (*Ledger, error) {
	if err := os.MkdirAll(filepath.Join(dir, "items"), 0700); err != nil {
		return nil, err
	}
	if err := os.Chmod(dir, 0700); err != nil {
		return nil, err
	}
	lock, err := os.OpenFile(filepath.Join(dir, "lock"), os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		return nil, err
	}
	if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		lock.Close()
		return nil, ErrLocked
	}
	l := &Ledger{dir: dir, lock: lock}
	b, err := os.ReadFile(filepath.Join(dir, "meta.json"))
	switch {
	case err == nil:
		if err := json.Unmarshal(b, &l.meta); err != nil {
			l.Close()
			return nil, fmt.Errorf("corrupt ledger metadata: %w", err)
		}
		if l.meta.Identity != id {
			l.Close()
			return nil, ErrIdentity
		}
	case os.IsNotExist(err):
		// The metadata is written before the first item is staged, so a directory that already holds items has lost its
		// metadata: binding a new identity and boundary would skip arrivals and re-own old items. An interrupted first
		// initialization has no items and starts again.
		if ents, rerr := os.ReadDir(filepath.Join(dir, "items")); rerr != nil {
			l.Close()
			return nil, rerr
		} else {
			for _, e := range ents {
				if !e.IsDir() && filepath.Ext(e.Name()) == ".json" {
					l.Close()
					return nil, ErrMetaMissing
				}
			}
		}
		l.meta = meta{Identity: id, Boundary: top}
		if err := l.saveMeta(); err != nil {
			l.Close()
			return nil, err
		}
	default:
		l.Close()
		return nil, err
	}
	return l, nil
}

func (l *Ledger) Close() error { return l.lock.Close() } // releases the lock

// Boundary is the highest inbox seq whose messages are all staged.
func (l *Ledger) Boundary() int64 { return l.meta.Boundary }

func (l *Ledger) saveMeta() error {
	if l.failMeta != nil && l.failMeta() {
		return errors.New("injected failure before the metadata save")
	}
	return writeJSON(filepath.Join(l.dir, "meta.json"), l.meta)
}

// SetBoundary advances (never lowers) the boundary, after every message up to it has been staged.
func (l *Ledger) SetBoundary(seq int64) error {
	if seq <= l.meta.Boundary {
		return nil
	}
	prev := l.meta.Boundary
	l.meta.Boundary = seq
	if err := l.saveMeta(); err != nil {
		l.meta.Boundary = prev // memory never runs ahead of what was saved, so a retry scans again and says so
		return err
	}
	return nil
}

func (l *Ledger) path(id string) string { return filepath.Join(l.dir, "items", id+".json") }

// Get returns an item, or nil when the message is not staged.
func (l *Ledger) Get(id string) (*Item, error) {
	if !idRE.MatchString(id) {
		return nil, fmt.Errorf("unsafe message id %q", id)
	}
	b, err := os.ReadFile(l.path(id))
	if os.IsNotExist(err) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	var it Item
	if err := json.Unmarshal(b, &it); err != nil || it.MessageID != id {
		return nil, fmt.Errorf("corrupt ledger item %s", id)
	}
	if err := it.validate(); err != nil {
		return nil, fmt.Errorf("corrupt ledger item %s: %w", id, err)
	}
	return &it, nil
}

// validate checks what each state requires, so a hand-edited or damaged file fails closed instead of reaching a nil
// reply in the runner.
func (it *Item) validate() error {
	if it.Attempts < 0 {
		return errors.New("negative attempts")
	}
	switch it.State {
	case Staged:
		if it.Reply != nil || it.DaemonID != "" {
			return errors.New("staged item carries a reply or daemon id")
		}
	case Ready:
		if it.Reply == nil || it.Key == "" || it.DaemonID != "" {
			return errors.New("ready item needs a reply and a key and no daemon id")
		}
	case Posted:
		if it.Reply == nil || it.Key == "" || it.DaemonID == "" {
			return errors.New("posted item needs a reply, a key and a daemon id")
		}
	case Dead:
		if it.Reason == "" && it.LastError == "" {
			return errors.New("dead item needs a reason")
		}
		if it.DaemonID != "" {
			return errors.New("dead item has a daemon id")
		}
	default:
		return fmt.Errorf("unknown state %q", it.State)
	}
	return nil
}

// Stage saves a received message once; a message already staged is left exactly as it is.
func (l *Ledger) Stage(it Item) (bool, error) {
	if !idRE.MatchString(it.MessageID) {
		return false, fmt.Errorf("unsafe message id %q", it.MessageID)
	}
	if old, err := l.Get(it.MessageID); err != nil || old != nil {
		return false, err
	}
	it.State = Staged
	return true, l.Save(&it)
}

// Save writes an item atomically and durably.
func (l *Ledger) Save(it *Item) error {
	if l.failSave != nil && l.failSave(it) {
		return errors.New("injected failure before save")
	}
	it.Updated = time.Now().UTC().Format(time.RFC3339Nano)
	return writeJSON(l.path(it.MessageID), it)
}

// List returns every item in arrival order (seq, then id).
func (l *Ledger) List() ([]*Item, error) {
	ents, err := os.ReadDir(filepath.Join(l.dir, "items"))
	if err != nil {
		return nil, err
	}
	var out []*Item
	for _, e := range ents {
		if e.IsDir() || filepath.Ext(e.Name()) != ".json" {
			continue
		}
		it, err := l.Get(e.Name()[:len(e.Name())-5])
		if err != nil {
			return nil, err
		}
		out = append(out, it)
	}
	sort.Slice(out, func(i, j int) bool {
		if out[i].Seq != out[j].Seq {
			return out[i].Seq < out[j].Seq
		}
		return out[i].MessageID < out[j].MessageID
	})
	return out, nil
}

// writeJSON replaces path with v: a private temporary file in the same directory, synced, renamed, and the directory
// synced, so a crash leaves the old file or the new one and never a partial one.
// syncDir makes a rename durable; a variable so a test can fail it after the rename happened.
var syncDir = func(d *os.File) error { return d.Sync() }

func writeJSON(path string, v any) error {
	b, err := json.MarshalIndent(v, "", " ")
	if err != nil {
		return err
	}
	dir := filepath.Dir(path)
	f, err := os.CreateTemp(dir, ".tmp-*")
	if err != nil {
		return err
	}
	defer os.Remove(f.Name())
	if _, err = f.Write(b); err == nil {
		err = f.Sync()
	}
	if ce := f.Close(); err == nil {
		err = ce
	}
	if err != nil {
		return err
	}
	if err = os.Rename(f.Name(), path); err != nil {
		return err
	}
	d, err := os.Open(dir)
	if err != nil {
		return err
	}
	defer d.Close()
	return syncDir(d)
}
