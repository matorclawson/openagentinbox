package main

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

func TestDeliverAdvancesOnlyAfterSuccessfulWake(t *testing.T) {
	path := filepath.Join(t.TempDir(), "fixture.json")
	var requests atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		requests.Add(1)
		if r.Method != http.MethodGet || r.URL.Path != "/api/agent/notice" || r.URL.Query().Get("after") != "0" {
			t.Errorf("unexpected notice request: %s %s", r.Method, r.URL.RequestURI())
			http.Error(w, "bad notice request", http.StatusBadRequest)
			return
		}
		json.NewEncoder(w).Encode(noticeHead{Cursor: 31, Count: 2})
	}))
	defer server.Close()
	p := profile{Origin: server.URL, Name: "fixture-seat"}
	wakeError := errors.New("fixture wake failed")
	if err := deliver(t.Context(), path, p, func(string) error { return wakeError }); !errors.Is(err, wakeError) {
		t.Fatalf("failed wake: %v", err)
	}
	assertCursor := func(want int64) {
		t.Helper()
		err := stateAt(path, func(s *noticeState) error {
			if s.Delivered != want {
				t.Errorf("recorded cursor = %d, want %d", s.Delivered, want)
			}
			return nil
		})
		if err != nil {
			t.Fatal(err)
		}
	}
	assertCursor(0)

	if err := deliver(t.Context(), path, p, func(notice string) error {
		if !strings.HasPrefix(notice, "2 new: OPENAGENTINBOX_PROFILE="+shellQuote(path)+" ") || !strings.HasSuffix(notice, " inbox") {
			t.Errorf("unexpected notification: %q", notice)
		}
		return nil
	}); err != nil {
		t.Fatalf("successful wake: %v", err)
	}
	assertCursor(31)

	if err := deliver(t.Context(), path, p, func(string) error {
		t.Error("sent another wake inside the cooldown")
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	if got := requests.Load(); got != 2 {
		t.Fatalf("notice requests = %d, want 2", got)
	}
}

func TestNoticeReadyFocusAndDigest(t *testing.T) {
	focus := noticeState{Mode: "focus", Until: 100}
	if focus.ready(99) || !focus.ready(100) || focus.Mode != "available" || focus.Until != 0 {
		t.Fatalf("unexpected focus transition: %+v", focus)
	}
	digest := noticeState{Mode: "digest", First: 100, Interval: 60, Last: 110}
	if digest.ready(159) || digest.ready(169) || !digest.ready(170) {
		t.Fatal("digest must respect both interval and cooldown")
	}
}

func TestNoticeForAStandardSeatNamesOnlyTheSeat(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	path := filepath.Join(home, ".config/openagentinbox/seats", "fixture-seat.json")
	got := noticeText(profile{Name: "fixture-seat"}, path, noticeHead{Cursor: 7, Count: 101})
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	if got != "100+ new: "+clientCommand(exe, home)+" --seat fixture-seat inbox" {
		t.Fatalf("notice = %q", got)
	}
}

func TestNoticeNamesTheRunningClientNotAnUnrelatedAlias(t *testing.T) {
	home := t.TempDir()
	bin := filepath.Join(home, ".local/bin")
	if err := os.MkdirAll(bin, 0o700); err != nil {
		t.Fatal(err)
	}
	exe := filepath.Join(bin, "openagentinbox-client")
	alias := filepath.Join(bin, "oai")
	for _, file := range []string{exe, alias} {
		if err := os.WriteFile(file, []byte(file), 0o700); err != nil {
			t.Fatal(err)
		}
	}
	// Something else already called oai is never named.
	if got := clientCommand(exe, home); got != "~/.local/bin/openagentinbox-client" {
		t.Fatalf("unrelated alias: %q", got)
	}
	if err := os.Remove(alias); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("openagentinbox-client", alias); err != nil {
		t.Fatal(err)
	}
	if got := clientCommand(exe, home); got != "~/.local/bin/oai" {
		t.Fatalf("own alias: %q", got)
	}
	if got := clientCommand(exe, "/elsewhere"); got != alias && got != shellQuote(alias) {
		t.Fatalf("outside home: %q", got)
	}
}

func TestAWakeThatKeepsFailingIsReportedOnce(t *testing.T) {
	path := filepath.Join(t.TempDir(), "fixture.json")
	var reports []map[string]any
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost || r.URL.Path != "/api/agent/wake-problem" {
			http.Error(w, "unexpected", http.StatusNotFound)
			return
		}
		var body map[string]any
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			t.Error(err)
		}
		reports = append(reports, body)
		w.Write([]byte(`{"ok":true}`))
	}))
	defer server.Close()
	p := profile{Origin: server.URL, Name: "fixture-seat"}
	track := func(at int64, outcome error) {
		t.Helper()
		if err := trackWake(t.Context(), path, p, at, outcome); err != nil {
			t.Fatal(err)
		}
	}
	blocked := wakeRefusal{"blocked"}
	track(1000, blocked)
	track(1179, blocked)
	track(1179, errors.New("some other failure"))
	if len(reports) != 0 {
		t.Fatalf("reported too early: %v", reports)
	}
	track(1180, blocked)
	track(5000, blocked)
	if len(reports) != 1 || reports[0]["reason"] != "blocked" || reports[0]["since"] != float64(1000) {
		t.Fatalf("reports = %v", reports)
	}
	track(5001, nil)
	busy := wakeRefusal{"busy"}
	track(6000, busy)
	track(6000+1799, busy)
	if len(reports) != 1 {
		t.Fatalf("a busy seat was reported before 30 minutes: %v", reports)
	}
	track(6000+1800, busy)
	if len(reports) != 2 || reports[1]["since"] != float64(6000) {
		t.Fatalf("reports = %v", reports)
	}
	// Another reason in the same episode is counted from its start and reported.
	track(6000+1801, blocked)
	track(6000+1802, blocked)
	if len(reports) != 3 || reports[2]["reason"] != "blocked" || reports[2]["since"] != float64(6000) {
		t.Fatalf("reports = %v", reports)
	}
	// A return to an earlier reason is reported again.
	track(6000+1803, busy)
	if len(reports) != 4 || reports[3]["reason"] != "busy" {
		t.Fatalf("reports = %v", reports)
	}
	// Recovery ends the episode: the next refusal starts a new clock.
	track(9000, nil)
	track(9001, blocked)
	track(9100, blocked)
	if len(reports) != 4 {
		t.Fatalf("reported within a new episode's limit: %v", reports)
	}
}

func TestWakeCommandExitCodesNameTheReason(t *testing.T) {
	for code, want := range map[string]string{"3": "no-session", "4": "busy", "7": "blocked", "8": "not-submitted", "1": ""} {
		err := exec.Command("sh", "-c", "exit "+code).Run()
		got, ok := refusal(err)
		if got.reason != want || ok != (want != "") {
			t.Errorf("exit %s: %q %v, want %q", code, got.reason, ok, want)
		}
	}
}

func TestAListenerKeepsCheckingInDuringALongWake(t *testing.T) {
	previous := heartbeatEvery
	heartbeatEvery = 10 * time.Millisecond
	defer func() { heartbeatEvery = previous }()
	var inWake atomic.Bool
	var beats atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/api/agent/listener":
			if inWake.Load() {
				beats.Add(1)
			}
			w.Write([]byte(`{"ok":true}`))
		default:
			json.NewEncoder(w).Encode(noticeHead{Cursor: 5, Count: 1})
		}
	}))
	defer server.Close()
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancel()
	path := filepath.Join(t.TempDir(), "fixture.json")
	err := listen(ctx, path, profile{Origin: server.URL, Name: "fixture-seat"}, func(string, *os.File) error {
		inWake.Store(true)
		for beats.Load() < 3 && ctx.Err() == nil {
			time.Sleep(5 * time.Millisecond)
		}
		cancel()
		return nil
	})
	if err != nil || beats.Load() < 3 {
		t.Fatalf("listen: %v, %d check-ins during the wake", err, beats.Load())
	}
}

// The notification state stays locked for the whole wake: the heartbeat and the
// report must not wait for it.
func TestAWakeThatNeverEndsIsReportedOnce(t *testing.T) {
	beat, long := heartbeatEvery, longWake
	heartbeatEvery, longWake = 10*time.Millisecond, 30*time.Millisecond
	defer func() { heartbeatEvery, longWake = beat, long }()
	var beats, reports atomic.Int32
	var reason atomic.Value
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/api/agent/wake-problem":
			var body struct{ Reason string }
			if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
				t.Error(err)
			}
			reason.Store(body.Reason)
			reports.Add(1)
			w.Write([]byte(`{"ok":true}`))
		case "/api/agent/listener":
			beats.Add(1)
			w.Write([]byte(`{"ok":true}`))
		default:
			json.NewEncoder(w).Encode(noticeHead{Cursor: 5, Count: 1})
		}
	}))
	defer server.Close()
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancel()
	path := filepath.Join(t.TempDir(), "fixture.json")
	var during int32
	err := listen(ctx, path, profile{Origin: server.URL, Name: "fixture-seat"}, func(string, *os.File) error {
		defer cancel()
		return locked(path+".notifications.lock", true, func() error {
			after := beats.Load() + 10
			for (reports.Load() == 0 || beats.Load() < after) && ctx.Err() == nil {
				time.Sleep(5 * time.Millisecond)
			}
			during = reports.Load()
			return nil
		})
	})
	if err != nil || during != 1 || reason.Load() != "long-turn" {
		t.Fatalf("listen: %v, %d reports during the wake, reason %v", err, during, reason.Load())
	}
}

func TestACheckInInFlightDoesNotHoldTheWake(t *testing.T) {
	previous := heartbeatEvery
	heartbeatEvery = 10 * time.Millisecond
	defer func() { heartbeatEvery = previous }()
	arrived, release := make(chan struct{}, 1), make(chan struct{})
	server := httptest.NewServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) {
		select {
		case arrived <- struct{}{}:
		default:
		}
		<-release
	}))
	defer server.Close()
	defer close(release)
	started := time.Now()
	err := beatWhile(t.Context(), profile{Origin: server.URL, Name: "fixture-seat"}, func() error {
		<-arrived
		return nil
	})
	if err != nil || time.Since(started) > 5*time.Second {
		t.Fatalf("wake: %v after %s", err, time.Since(started))
	}
}

// A reader that never reads must not leave the notification state locked.
func TestAStalledStatusReaderDoesNotHoldTheState(t *testing.T) {
	r, w, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	// Closing both ends releases anything still writing, so the cleanup below can wait for it.
	var running sync.WaitGroup
	stdout := os.Stdout
	t.Cleanup(func() {
		r.Close()
		w.Close()
		running.Wait()
		os.Stdout = stdout
	})
	// Fill the pipe, so that the next write waits for a reader.
	if err = w.SetWriteDeadline(time.Now().Add(200 * time.Millisecond)); err != nil {
		t.Fatal(err)
	}
	for block := make([]byte, 4096); err == nil; {
		_, err = w.Write(block)
	}
	for err = nil; err == nil; {
		err = w.SetWriteDeadline(time.Now().Add(50 * time.Millisecond))
		if err == nil {
			_, err = w.Write([]byte{0})
		}
	}
	if err = w.SetWriteDeadline(time.Time{}); err != nil {
		t.Fatal(err)
	}
	os.Stdout = w
	path := filepath.Join(t.TempDir(), "fixture.json")
	printed := make(chan error, 1)
	running.Add(2)
	go func() {
		defer running.Done()
		printed <- notifications(context.Background(), path, profile{Name: "fixture-seat"}, []string{"mute"})
	}()
	locked := make(chan error, 1)
	go func() {
		defer running.Done()
		// Wait for the command to have saved its change, then take the lock ourselves.
		for end := time.Now().Add(10 * time.Second); time.Now().Before(end); {
			var mode string
			if e := stateAt(path, func(s *noticeState) error { mode = s.Mode; return nil }); e != nil || mode == "mute" {
				locked <- e
				return
			}
			time.Sleep(10 * time.Millisecond)
		}
		locked <- errors.New("the change was never saved")
	}()
	select {
	case err = <-locked:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("the notification state stayed locked while the output could not be written")
	}
	running.Add(1)
	go func() {
		defer running.Done()
		io.Copy(io.Discard, r)
	}()
	select {
	case err = <-printed:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("the output was not written once it was read")
	}
}
