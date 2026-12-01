// One process keeps every listener on a host, so the host needs one service
// definition however many seats it runs.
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
	"time"
)

type superviseConfig struct {
	Wake    []string `json:"wake"`
	Seats   []string `json:"seats"`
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
	Seats       map[string]taskStatus `json:"seats"`
	Onboard     map[string]taskStatus `json:"onboard"`
}

var (
	// How often the configuration is read again and the status written.
	superviseEvery = 5 * time.Second
	// How soon to try again for a seat that another listener still holds.
	busyRetry = 3 * time.Second
)

// A seat counts as connected while the server has answered it this recently. An
// idle listener asks at least once a minute.
const connectedFor = 150 * time.Second

// The configuration names a command to run, so only its owner may write it.
func readSuperviseConfig(path string) (superviseConfig, error) {
	var c superviseConfig
	f, e := os.Open(path)
	if e != nil {
		return c, e
	}
	defer f.Close()
	info, e := f.Stat()
	if e != nil {
		return c, e
	}
	if info.Mode().Perm()&0022 != 0 {
		return c, errors.New("configuration must be writable by its owner only (chmod 600)")
	}
	d := json.NewDecoder(io.LimitReader(f, 1<<20))
	d.DisallowUnknownFields()
	if e = d.Decode(&c); e != nil {
		return c, fmt.Errorf("configuration: %w", e)
	}
	if _, e = d.Token(); e != io.EOF {
		return c, errors.New("configuration: unexpected data after the object")
	}
	if len(c.Seats) == 0 && len(c.Onboard) == 0 {
		return c, errors.New("configuration names no seats and no onboarding workspace")
	}
	if len(c.Seats) > 0 && (len(c.Wake) == 0 || !filepath.IsAbs(c.Wake[0])) {
		return c, errors.New("configuration: wake must start with an absolute path")
	}
	seen := map[string]bool{}
	for _, name := range c.Seats {
		if !safeName.MatchString(name) || seen[name] {
			return c, fmt.Errorf("configuration: invalid or repeated seat %q", name)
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
	cancel context.CancelFunc
	done   chan struct{}
	spec   string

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
func startTask(parent context.Context, label, spec string, run func(context.Context) error) *task {
	ctx, cancel := context.WithCancel(parent)
	t := &task{cancel: cancel, done: make(chan struct{}), spec: spec}
	ctx = context.WithValue(ctx, observeKey{}, t.saw)
	go func() {
		defer close(t.done)
		delay := time.Second
		for ctx.Err() == nil {
			started := time.Now()
			e := func() (e error) {
				// One seat's fault must not end the others.
				defer func() {
					if r := recover(); r != nil {
						e = fmt.Errorf("panic: %v", r)
					}
				}()
				return run(ctx)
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

func (t *task) stop() {
	t.cancel()
	<-t.done
}

func listenSeat(ctx context.Context, home, name string, wake []string) error {
	path := filepath.Join(home, ".config/openagentinbox/seats", name+".json")
	p, e := readProfile(path)
	if e != nil {
		return e
	}
	if p.Name != name {
		return errors.New("profile name differs from configured seat")
	}
	return listen(ctx, path, p, func(msg string, lease *os.File) error { return command(ctx, p, path, wake, msg, lease) })
}

// reconcile starts and stops tasks until they match what is wanted. A task whose
// spec changed is stopped before its replacement starts.
func reconcile(ctx context.Context, tasks map[string]*task, kind string, wanted []string, spec string, run func(context.Context, string) error) {
	for name, t := range tasks {
		if !slices.Contains(wanted, name) || t.spec != spec {
			t.cancel()
		}
	}
	for name, t := range tasks {
		if !slices.Contains(wanted, name) || t.spec != spec {
			t.stop()
			delete(tasks, name)
		}
	}
	for _, name := range wanted {
		if tasks[name] == nil {
			tasks[name] = startTask(ctx, kind+" "+name, spec, func(ctx context.Context) error { return run(ctx, name) })
		}
	}
}

func writeStatus(path string, s superviseStatus) error {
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
	return locked(path+".lock", false, func() error {
		seats, watchers := map[string]*task{}, map[string]*task{}
		defer func() {
			for _, tasks := range []map[string]*task{seats, watchers} {
				for _, t := range tasks {
					t.cancel()
				}
				for _, t := range tasks {
					<-t.done
				}
			}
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
			reconcile(ctx, seats, "seat", config.Seats, strings.Join(wake, "\x00"), func(ctx context.Context, name string) error {
				return listenSeat(ctx, home, name, wake)
			})
			reconcile(ctx, watchers, "onboarding", config.Onboard, "", func(ctx context.Context, origin string) error {
				return onboard(ctx, home, origin, true)
			})
			status := superviseStatus{Updated: time.Now().Unix(), PID: os.Getpid(), ConfigError: configError,
				Seats: map[string]taskStatus{}, Onboard: map[string]taskStatus{}}
			for name, t := range seats {
				status.Seats[name] = t.status()
			}
			for origin, t := range watchers {
				status.Onboard[origin] = t.status()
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
	})
}

// superviseReport compares what is configured with what the running supervisor
// last wrote. It fails unless everything configured is connected.
func superviseReport(path string, out io.Writer) error {
	config, e := readSuperviseConfig(path)
	if e != nil {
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
		return errors.New("supervisor is not running: its status is old")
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
		"seats":        map[string]int{"configured": len(config.Seats), "connected": count(config.Seats, s.Seats)},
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
