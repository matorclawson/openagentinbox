// One process keeps every listener on a host, so the host needs one service
// definition however many agents it runs.
package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"syscall"
	"time"
)

type superviseConfig struct {
	Wake    []string `json:"wake"`
	Agents  []string `json:"agents"`
	Onboard []string `json:"onboard,omitempty"`
}

type taskStatus struct {
	Connected bool   `json:"connected"`
	LastOK    int64  `json:"last_ok,omitempty"`
	Error     string `json:"error,omitempty"`
}

type superviseStatus struct {
	Updated     int64                 `json:"updated"`
	PID         int                   `json:"pid"`
	ConfigError string                `json:"config_error,omitempty"`
	Agents      map[string]taskStatus `json:"agents"`
	Onboard     map[string]taskStatus `json:"onboard"`
}

var (
	// How often the configuration is read again and the status written.
	superviseEvery = 5 * time.Second
	// How soon to try again for an agent that another listener still holds.
	busyRetry = 3 * time.Second
	// How long a stopping supervisor lets running wakes finish. A service manager
	// usually allows 20 seconds before it kills.
	drainFor = 15 * time.Second
)

// An agent counts as connected while a request of its own has succeeded (HTTP 200
// with valid JSON) this recently. An idle listener asks at least once a minute.
// This says the server can be reached, not that notices are being delivered.
const connectedFor = 150 * time.Second

// A configuration may name a command to run, so it must be a plain file, not a
// link, that belongs to the user running it and that nobody else may write.
func readPrivateConfig(path string, into any) error {
	// Without O_NONBLOCK, opening a named pipe would wait for its writer.
	f, e := os.OpenFile(path, os.O_RDONLY|syscall.O_NOFOLLOW|syscall.O_NONBLOCK, 0)
	if e != nil {
		return fmt.Errorf("configuration must be a readable file, not a link: %w", e)
	}
	defer f.Close()
	info, e := f.Stat()
	if e != nil {
		return e
	}
	if owner, ok := info.Sys().(*syscall.Stat_t); !info.Mode().IsRegular() || !ok || int(owner.Uid) != os.Geteuid() {
		return errors.New("configuration must be a regular file owned by the user running it")
	}
	if info.Mode().Perm()&0022 != 0 {
		return errors.New("configuration must be writable by its owner only (chmod 600)")
	}
	d := json.NewDecoder(io.LimitReader(f, 1<<20))
	d.DisallowUnknownFields()
	if e = d.Decode(into); e != nil {
		return fmt.Errorf("configuration: %w", e)
	}
	if _, e = d.Token(); e != io.EOF {
		return errors.New("configuration: unexpected data after the object")
	}
	return nil
}

func readSuperviseConfig(path string) (superviseConfig, error) {
	var c superviseConfig
	if e := readPrivateConfig(path, &c); e != nil {
		return c, e
	}
	if len(c.Agents) == 0 && len(c.Onboard) == 0 {
		return c, errors.New("configuration names no agents and no onboarding workspace")
	}
	if len(c.Agents) > 0 && (len(c.Wake) == 0 || !filepath.IsAbs(c.Wake[0])) {
		return c, errors.New("configuration: wake must start with an absolute path")
	}
	seen := map[string]bool{}
	for _, name := range c.Agents {
		if !safeName.MatchString(name) || seen[name] {
			return c, fmt.Errorf("configuration: invalid or repeated agent %q", name)
		}
		seen[name] = true
	}
	for _, origin := range c.Onboard {
		if !validOrigin(origin) || seen[origin] {
			return c, fmt.Errorf("configuration: invalid or repeated workspace %q", origin)
		}
		seen[origin] = true
	}
	return c, nil
}

// observeKey carries a function that hears the outcome of every server request
// made under a context.
type observeKey struct{}

type task struct {
	cancel context.CancelFunc // stops listening
	abort  context.CancelFunc // also ends a wake that is still running
	done   chan struct{}
	spec   string
	// Set and read by the supervising loop only.
	draining bool

	mu      sync.Mutex
	lastOK  time.Time
	lastErr string
}

func (t *task) saw(e error) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if e != nil {
		t.lastErr = brief(e)
		return
	}
	t.lastOK, t.lastErr = time.Now(), ""
}

// A stopped task is not connected, whatever it heard before.
func (t *task) stopped(e error) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.lastOK = time.Time{}
	if e != nil {
		t.lastErr = brief(e)
	}
}

func (t *task) status() taskStatus {
	t.mu.Lock()
	defer t.mu.Unlock()
	s := taskStatus{Error: t.lastErr}
	if !t.lastOK.IsZero() {
		s.LastOK = t.lastOK.Unix()
		s.Connected = time.Since(t.lastOK) < connectedFor
	}
	return s
}

func brief(e error) string {
	s := strings.Join(strings.Fields(e.Error()), " ")
	if len(s) > 200 {
		s = strings.ToValidUTF8(s[:200], "")
	}
	return s
}

// startTask runs one listener or onboarding watcher and restarts it when it ends.
// Stopping it is separate from ending a wake: a wake can be a whole agent turn,
// and killing one loses the record that its notice was delivered.
func startTask(parent context.Context, label, spec string, run func(ctx, wake context.Context) error) *task {
	ctx, cancel := context.WithCancel(parent)
	t := &task{cancel: cancel, done: make(chan struct{}), spec: spec}
	ctx = context.WithValue(ctx, observeKey{}, t.saw)
	wake, abort := context.WithCancel(context.WithoutCancel(ctx))
	t.abort = abort
	go func() {
		defer close(t.done)
		defer abort()
		delay := time.Second
		for ctx.Err() == nil {
			started := time.Now()
			e := func() (e error) {
				// One agent's fault must not end the others.
				defer func() {
					if r := recover(); r != nil {
						e = fmt.Errorf("panic: %v", r)
					}
				}()
				return run(ctx, wake)
			}()
			t.stopped(e)
			if ctx.Err() != nil {
				return
			}
			if errors.Is(e, errOccupied) {
				pause(ctx, busyRetry)
				continue
			}
			if time.Since(started) > time.Minute {
				delay = time.Second
			}
			fmt.Fprintf(os.Stderr, "%s stopped: %v; restarting in %s\n", label, e, delay)
			pause(ctx, delay)
			delay = min(time.Minute, 2*delay)
		}
	}()
	return t
}

// stopAll gives running wakes a moment to finish, then ends them. A task that
// still does not return, for one because another process holds a lock it waits
// for, is left to end with the process, which releases its locks.
func stopAll(tasks []*task) {
	for _, t := range tasks {
		t.cancel()
	}
	wait := func(d time.Duration) {
		limit, cancel := context.WithTimeout(context.Background(), d)
		defer cancel()
		for _, t := range tasks {
			select {
			case <-t.done:
			case <-limit.Done():
			}
		}
	}
	wait(drainFor)
	for _, t := range tasks {
		t.abort()
	}
	wait(time.Second)
}

func listenAgent(ctx, wakeCtx context.Context, home, name string, wake []string) error {
	path := filepath.Join(home, ".config/openagentinbox/seats", name+".json")
	p, e := readProfile(path)
	if e != nil {
		return e
	}
	if p.Name != name {
		return errors.New("profile name differs from configured agent")
	}
	return listen(ctx, path, p, func(msg string, lease *os.File) error {
		// A listener that is stopping starts no new wake.
		if e := ctx.Err(); e != nil {
			return e
		}
		return command(wakeCtx, p, path, wake, msg, lease)
	})
}

// reconcile moves tasks towards what is wanted without waiting for any of them.
// A task that is no longer wanted, or whose spec changed, stops listening and
// finishes the wake it is in; its replacement starts only after it has ended.
func reconcile(ctx context.Context, tasks map[string]*task, kind string, wanted []string, spec func(name string) string, run func(ctx, wake context.Context, name string) error) {
	for name, t := range tasks {
		if !t.draining && (!slices.Contains(wanted, name) || t.spec != spec(name)) {
			t.draining = true
			t.cancel()
		}
		if !t.draining {
			continue
		}
		select {
		case <-t.done:
			delete(tasks, name)
		default:
		}
	}
	for _, name := range wanted {
		if tasks[name] == nil {
			tasks[name] = startTask(ctx, kind+" "+name, spec(name), func(ctx, wake context.Context) error { return run(ctx, wake, name) })
		}
	}
}

func (t *task) report() taskStatus {
	if t.draining {
		return taskStatus{Error: "finishing before it restarts"}
	}
	return t.status()
}

func writeStatus(path string, s any) error {
	f, e := os.CreateTemp(filepath.Dir(path), ".supervise-*")
	if e != nil {
		return e
	}
	defer os.Remove(f.Name())
	e = json.NewEncoder(f).Encode(s)
	ce := f.Close()
	if e != nil {
		return e
	}
	if ce != nil {
		return ce
	}
	return os.Rename(f.Name(), path)
}

func supervise(ctx context.Context, home, path string) error {
	config, e := readSuperviseConfig(path)
	if e != nil {
		return e
	}
	run := func() error {
		// A status left by an earlier run says nothing about this one.
		if e := os.Remove(path + ".status"); e != nil && !os.IsNotExist(e) {
			return e
		}
		agents, watchers := map[string]*task{}, map[string]*task{}
		defer func() {
			var all []*task
			for _, tasks := range []map[string]*task{agents, watchers} {
				for _, t := range tasks {
					all = append(all, t)
				}
			}
			stopAll(all)
		}()
		configError, reported := "", ""
		ticker := time.NewTicker(superviseEvery)
		defer ticker.Stop()
		for ctx.Err() == nil {
			// An unreadable edit keeps the last good configuration running.
			if next, e := readSuperviseConfig(path); e != nil {
				configError = brief(e)
			} else {
				config, configError = next, ""
			}
			if configError != reported && configError != "" {
				fmt.Fprintln(os.Stderr, configError)
			}
			reported = configError
			wake := slices.Clone(config.Wake)
			spec := strings.Join(wake, "\x00")
			reconcile(ctx, agents, "agent", config.Agents, func(string) string { return spec }, func(ctx, wakeCtx context.Context, name string) error {
				return listenAgent(ctx, wakeCtx, home, name, wake)
			})
			reconcile(ctx, watchers, "onboarding", config.Onboard, func(string) string { return "" }, func(ctx, _ context.Context, origin string) error {
				return onboard(ctx, home, origin, true)
			})
			status := superviseStatus{Updated: time.Now().Unix(), PID: os.Getpid(), ConfigError: configError,
				Agents: map[string]taskStatus{}, Onboard: map[string]taskStatus{}}
			for name, t := range agents {
				status.Agents[name] = t.report()
			}
			for origin, t := range watchers {
				status.Onboard[origin] = t.report()
			}
			if e := writeStatus(path+".status", status); e != nil {
				fmt.Fprintln(os.Stderr, "status:", e)
			}
			select {
			case <-ctx.Done():
			case <-ticker.C:
			}
		}
		return nil
	}
	return holdAlone(ctx, path+".lock", run)
}

// A status command takes this lock for an instant to see whether it is held,
// so try for a moment before concluding that another such process runs.
func holdAlone(ctx context.Context, path string, run func() error) error {
	for end := time.Now().Add(time.Second); ; pause(ctx, 20*time.Millisecond) {
		e := locked(path, false, run)
		if !errors.Is(e, errOccupied) || ctx.Err() != nil || time.Now().After(end) {
			return e
		}
	}
}

// superviseReport compares what is configured with what the running supervisor
// last wrote. It fails unless everything configured is connected.
func superviseReport(path string, out io.Writer) error {
	config, e := readSuperviseConfig(path)
	if e != nil {
		return e
	}
	// Only a running supervisor holds this lock, however recent the status is.
	switch e = locked(path+".lock", false, func() error { return nil }); {
	case e == nil:
		return errors.New("supervisor is not running")
	case !errors.Is(e, errOccupied):
		return e
	}
	raw, e := os.ReadFile(path + ".status")
	if e != nil {
		return fmt.Errorf("no supervisor status: %w", e)
	}
	var s superviseStatus
	if e = json.Unmarshal(raw, &s); e != nil {
		return e
	}
	if time.Since(time.Unix(s.Updated, 0)) > 30*time.Second {
		return errors.New("supervisor is not responding: its status is old")
	}
	disconnected := map[string]string{}
	count := func(wanted []string, have map[string]taskStatus) (connected int) {
		for _, name := range wanted {
			t, ok := have[name]
			switch {
			case t.Connected:
				connected++
			case !ok:
				disconnected[name] = "not started"
			case t.Error != "":
				disconnected[name] = t.Error
			default:
				disconnected[name] = "no answer from the server yet"
			}
		}
		return connected
	}
	report := map[string]any{
		"pid":          s.PID,
		"agents":       map[string]int{"configured": len(config.Agents), "connected": count(config.Agents, s.Agents)},
		"onboarding":   map[string]int{"configured": len(config.Onboard), "connected": count(config.Onboard, s.Onboard)},
		"disconnected": disconnected,
	}
	if s.ConfigError != "" {
		report["config_error"] = s.ConfigError
	}
	if e = json.NewEncoder(out).Encode(report); e != nil {
		return e
	}
	if len(disconnected) > 0 || s.ConfigError != "" {
		return errors.New("not everything configured is connected")
	}
	return nil
}
