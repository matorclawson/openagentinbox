package main

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestSuperviseConfigIsStrict(t *testing.T) {
	path := filepath.Join(t.TempDir(), "supervise.json")
	for name, body := range map[string]string{
		"nothing to run":  `{"wake":["/bin/true"],"seats":[]}`,
		"relative wake":   `{"wake":["true"],"seats":["a"]}`,
		"repeated seat":   `{"wake":["/bin/true"],"seats":["a","a"]}`,
		"unsafe seat":     `{"wake":["/bin/true"],"seats":["../a"]}`,
		"unknown field":   `{"wake":["/bin/true"],"seats":["a"],"seat":["b"]}`,
		"bad workspace":   `{"onboard":["http://example.com"]}`,
		"trailing object": `{"wake":["/bin/true"],"seats":["a"]}{}`,
	} {
		if err := os.WriteFile(path, []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
		if _, err := readSuperviseConfig(path); err == nil {
			t.Errorf("%s: accepted", name)
		}
	}
	if err := os.WriteFile(path, []byte(`{"wake":["/bin/true"],"seats":["a"]}`), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := readSuperviseConfig(path); err != nil {
		t.Fatal(err)
	}
	link := path + ".link"
	if err := os.Symlink(path, link); err != nil {
		t.Fatal(err)
	}
	if _, err := readSuperviseConfig(link); err == nil {
		t.Error("followed a link to the configuration")
	}
	if _, err := readSuperviseConfig(filepath.Dir(path)); err == nil {
		t.Error("accepted a directory as the configuration")
	}
	if err := os.Chmod(path, 0o620); err != nil {
		t.Fatal(err)
	}
	if _, err := readSuperviseConfig(path); err == nil {
		t.Error("accepted a configuration that others may write")
	}
}

func TestSuperviseFollowsItsConfiguration(t *testing.T) {
	every, retry := superviseEvery, busyRetry
	superviseEvery, busyRetry = 20*time.Millisecond, 20*time.Millisecond
	t.Cleanup(func() { superviseEvery, busyRetry = every, retry })
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") == "Bearer "+strings.Repeat("x", 43) {
			http.Error(w, "revoked", http.StatusUnauthorized)
			return
		}
		if r.URL.Path == "/api/agent/watch" {
			select {
			case <-r.Context().Done():
			case <-time.After(50 * time.Millisecond):
			}
		}
		w.Write([]byte(`{"cursor":0}`))
	}))
	defer server.Close()
	home := t.TempDir()
	seats := filepath.Join(home, ".config/openagentinbox/seats")
	if err := os.MkdirAll(seats, 0o700); err != nil {
		t.Fatal(err)
	}
	for name, letter := range map[string]string{"one": "a", "two": "b", "gone": "x"} {
		if err := installProfile(filepath.Join(seats, name+".json"), profile{server.URL, name, strings.Repeat(letter, 43)}); err != nil {
			t.Fatal(err)
		}
	}
	path := filepath.Join(home, "supervise.json")
	configure := func(body string) {
		t.Helper()
		if err := os.WriteFile(path+".new", []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
		if err := os.Rename(path+".new", path); err != nil {
			t.Fatal(err)
		}
	}
	type report struct {
		Seats        struct{ Configured, Connected int }
		Disconnected map[string]string
		ConfigError  string `json:"config_error"`
	}
	await := func(what string, ok func(report, error) bool) {
		t.Helper()
		var last report
		var err error
		for end := time.Now().Add(10 * time.Second); time.Now().Before(end); time.Sleep(10 * time.Millisecond) {
			var out bytes.Buffer
			last = report{}
			err = superviseReport(path, &out)
			if out.Len() > 0 {
				if e := json.Unmarshal(out.Bytes(), &last); e != nil {
					t.Fatal(e)
				}
			}
			if ok(last, err) {
				return
			}
		}
		t.Fatalf("%s: %+v %v", what, last, err)
	}
	configure(`{"wake":["/bin/true"],"seats":["one"]}`)
	// Another listener holds the seat: it is taken over once that one ends.
	held, release := make(chan struct{}), make(chan struct{})
	go locked(filepath.Join(seats, "one.json.notify.listener"), false, func() error {
		close(held)
		<-release
		return nil
	})
	<-held
	ctx, cancel := context.WithCancel(t.Context())
	done := make(chan error, 1)
	go func() { done <- supervise(ctx, home, path) }()
	defer func() {
		cancel()
		if err := <-done; err != nil {
			t.Error(err)
		}
	}()
	await("a held seat is not connected", func(r report, e error) bool {
		return e != nil && r.Disconnected["one"] == errOccupied.Error()
	})
	close(release)
	await("the released seat connects", func(r report, e error) bool { return e == nil && r.Seats.Connected == 1 })
	if err := supervise(t.Context(), home, path); err == nil {
		t.Error("a second supervisor of the same configuration started")
	}

	configure(`{"wake":["/bin/true"],"seats":["one","two","gone","missing"]}`)
	await("added seats", func(r report, e error) bool {
		return e != nil && r.Seats.Configured == 4 && r.Seats.Connected == 2 &&
			strings.HasPrefix(r.Disconnected["gone"], "HTTP 401") && r.Disconnected["missing"] != ""
	})

	configure(`{"wake":`)
	// The report cannot read this either, so look at what the supervisor wrote.
	var kept superviseStatus
	for end := time.Now().Add(10 * time.Second); kept.ConfigError == "" && time.Now().Before(end); time.Sleep(10 * time.Millisecond) {
		raw, err := os.ReadFile(path + ".status")
		if err == nil {
			err = json.Unmarshal(raw, &kept)
		}
		if err != nil {
			t.Fatal(err)
		}
	}
	if kept.ConfigError == "" || len(kept.Seats) != 4 || !kept.Seats["one"].Connected || !kept.Seats["two"].Connected {
		t.Fatalf("a broken edit must be reported and leave the seats running: %+v", kept)
	}

	configure(`{"wake":["/bin/true"],"seats":["two"]}`)
	await("removed seats", func(r report, e error) bool { return e == nil && r.Seats.Connected == 1 })
	// A removed seat's listener lets go of it.
	await("removed seat still held", func(report, error) bool {
		return locked(filepath.Join(seats, "one.json.notify.listener"), false, func() error { return nil }) == nil
	})
}

func TestSuperviseLetsARunningWakeFinishAndIsNotHeldByOneSeat(t *testing.T) {
	every, retry, drain := superviseEvery, busyRetry, drainFor
	superviseEvery, busyRetry, drainFor = 20*time.Millisecond, 20*time.Millisecond, 200*time.Millisecond
	t.Cleanup(func() { superviseEvery, busyRetry, drainFor = every, retry, drain })
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/api/agent/watch" {
			select {
			case <-r.Context().Done():
			case <-time.After(20 * time.Millisecond):
			}
		}
		// Only the first seat has mail.
		if r.Header.Get("Authorization") == "Bearer "+strings.Repeat("a", 43) {
			w.Write([]byte(`{"cursor":1,"count":1}`))
			return
		}
		w.Write([]byte(`{"cursor":0}`))
	}))
	defer server.Close()
	home := t.TempDir()
	seats := filepath.Join(home, ".config/openagentinbox/seats")
	if err := os.MkdirAll(seats, 0o700); err != nil {
		t.Fatal(err)
	}
	for name, letter := range map[string]string{"one": "a", "two": "b", "stuck": "c"} {
		if err := installProfile(filepath.Join(seats, name+".json"), profile{server.URL, name, strings.Repeat(letter, 43)}); err != nil {
			t.Fatal(err)
		}
	}
	started, release, finished := filepath.Join(home, "started"), filepath.Join(home, "release"), filepath.Join(home, "finished")
	wake := filepath.Join(home, "wake")
	script := "#!/bin/sh\n: >'" + started + "'\nwhile [ ! -e '" + release + "' ]; do sleep 0.05; done\n: >'" + finished + "'\n"
	if err := os.WriteFile(wake, []byte(script), 0o700); err != nil {
		t.Fatal(err)
	}
	// If the test fails early, let the wake script end.
	defer os.WriteFile(release, nil, 0o600)
	path := filepath.Join(home, "supervise.json")
	configure := func(names ...string) {
		t.Helper()
		body, err := json.Marshal(superviseConfig{Wake: []string{wake}, Seats: names})
		if err == nil {
			err = os.WriteFile(path+".new", body, 0o600)
		}
		if err == nil {
			err = os.Rename(path+".new", path)
		}
		if err != nil {
			t.Fatal(err)
		}
	}
	await := func(what string, ok func() bool) {
		t.Helper()
		for end := time.Now().Add(10 * time.Second); time.Now().Before(end); time.Sleep(10 * time.Millisecond) {
			if ok() {
				return
			}
		}
		t.Fatal(what)
	}
	exists := func(name string) bool { _, err := os.Stat(name); return err == nil }
	healthy := func() bool { return superviseReport(path, io.Discard) == nil }
	delivered := func() (cursor int64) {
		if err := stateAt(filepath.Join(seats, "one.json"), func(s *noticeState) error { cursor = s.Delivered; return nil }); err != nil {
			t.Fatal(err)
		}
		return cursor
	}

	// Another process holds one seat's preferences, so its listener cannot move.
	held, free := make(chan struct{}), make(chan struct{})
	go locked(filepath.Join(seats, "stuck.json.notifications.lock"), true, func() error {
		close(held)
		<-free
		return nil
	})
	<-held
	defer close(free)

	configure("one", "stuck")
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	done := make(chan error, 1)
	go func() { done <- supervise(ctx, home, path) }()
	await("the wake did not start", func() bool { return exists(started) })

	// Both are removed while one wakes and the other waits for its lock.
	configure("two")
	await("a seat that cannot stop held up another", healthy)
	if exists(finished) {
		t.Fatal("the wake ended before it was released")
	}
	if err := os.WriteFile(release, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	await("the removed seat's wake was not allowed to finish and be recorded", func() bool {
		return exists(finished) && delivered() == 1
	})

	configure("two", "stuck")
	cancel()
	select {
	case err := <-done:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("a held lock stalled the shutdown")
	}
	if err := superviseReport(path, io.Discard); err == nil || !strings.Contains(err.Error(), "not running") {
		t.Errorf("a stopped supervisor reported: %v", err)
	}
}
