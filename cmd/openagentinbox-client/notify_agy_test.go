package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

type failingHookWriter struct{}

func (failingHookWriter) Write([]byte) (int, error) { return 0, errors.New("output failed") }

type partialHookWriter struct{ bytes.Buffer }

func (w *partialHookWriter) Write(p []byte) (int, error) {
	n, _ := w.Buffer.Write(p[:len(p)/2])
	return n, errors.New("partial output failed")
}

func TestAgyHookStopPartialOutputDoesNotAdvanceCursor(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		json.NewEncoder(w).Encode(noticeHead{Cursor: 31, Count: 2})
	}))
	defer server.Close()
	path := filepath.Join(t.TempDir(), "profile")
	p := profile{Origin: server.URL, Name: "fixture"}
	input := `{"hookEventName":"Stop","fullyIdle":true,"continuationActive":false,"terminationReason":"NO_TOOL_CALL"}`
	var partial partialHookWriter
	if err := agyHook(t.Context(), path, p, strings.NewReader(input), &partial); err == nil || partial.Len() == 0 {
		t.Fatalf("expected partial output failure: output=%q err=%v", partial.String(), err)
	}
	if err := stateAt(path, func(s *noticeState) error {
		if s.Delivered != 0 {
			t.Errorf("cursor advanced to %d", s.Delivered)
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	var output bytes.Buffer
	if err := agyHook(t.Context(), path, p, strings.NewReader(input), &output); err != nil || !strings.Contains(output.String(), `"continue"`) {
		t.Fatalf("retry: output=%q err=%v", output.String(), err)
	}
}

func TestAgyHookDefersWhileWakeHoldsDelivery(t *testing.T) {
	var requests atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		requests.Add(1)
		json.NewEncoder(w).Encode(noticeHead{Cursor: 31, Count: 2})
	}))
	defer server.Close()
	path := filepath.Join(t.TempDir(), "profile")
	p := profile{Origin: server.URL, Name: "fixture"}
	entered, release := make(chan struct{}), make(chan struct{})
	done := make(chan error, 1)
	wakeFailure := errors.New("wake deferred")
	go func() {
		done <- deliver(t.Context(), path, p, func(string) error {
			close(entered)
			<-release
			return wakeFailure
		})
	}()
	select {
	case <-entered:
	case err := <-done:
		t.Fatalf("wake did not enter callback: %v", err)
	case <-time.After(5 * time.Second):
		close(release)
		t.Fatal("wake did not enter callback")
	}
	var output bytes.Buffer
	input := `{"hookEventName":"PreInvocation","invocationNum":0}`
	err := agyHook(t.Context(), path, p, strings.NewReader(input), &output)
	close(release)
	if wakeErr := <-done; !errors.Is(wakeErr, wakeFailure) {
		t.Fatalf("wake error = %v", wakeErr)
	}
	if err != nil || strings.TrimSpace(output.String()) != "{}" || requests.Load() != 1 {
		t.Fatalf("contending hook: output=%q requests=%d err=%v", output.String(), requests.Load(), err)
	}
	if err := stateAt(path, func(s *noticeState) error {
		if s.Delivered != 0 {
			t.Errorf("cursor advanced to %d", s.Delivered)
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	output.Reset()
	if err := agyHook(t.Context(), path, p, strings.NewReader(input), &output); err != nil || !strings.Contains(output.String(), "injectSteps") || requests.Load() != 2 {
		t.Fatalf("retry: output=%q requests=%d err=%v", output.String(), requests.Load(), err)
	}
}

func TestAgyHookCommandShellQuoting(t *testing.T) {
	dir := t.TempDir()
	exe := filepath.Join(dir, "fixture ' executable")
	path := filepath.Join(dir, "profile ' $(false)")
	if err := os.WriteFile(exe, []byte("#!/bin/sh\nprintf '%s\\n' \"$OPENAGENTINBOX_PROFILE\" \"$@\"\n"), 0700); err != nil {
		t.Fatal(err)
	}
	output, err := exec.Command("sh", "-c", agyHookCommand(exe, path)).Output()
	if err != nil {
		t.Fatal(err)
	}
	if want := path + "\nnotify\nhook\n--harness\nagy\n"; string(output) != want {
		t.Fatalf("command output = %q, want %q", output, want)
	}
}

func TestAgyHooksConfig(t *testing.T) {
	path := "/fixture path/seat's profile"
	reader, writer, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	old := os.Stdout
	os.Stdout = writer
	err = notifications(t.Context(), path, profile{}, []string{"hooks-config", "--harness", "agy"})
	os.Stdout = old
	writer.Close()
	defer reader.Close()
	if err != nil {
		t.Fatal(err)
	}
	var config map[string]struct {
		PreInvocation []struct {
			Type    string `json:"type"`
			Command string `json:"command"`
			Timeout int    `json:"timeout"`
		} `json:"PreInvocation"`
		Stop []struct {
			Type    string `json:"type"`
			Command string `json:"command"`
			Timeout int    `json:"timeout"`
		} `json:"Stop"`
	}
	decoder := json.NewDecoder(reader)
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(&config); err != nil {
		t.Fatal(err)
	}
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	want := "OPENAGENTINBOX_PROFILE=" + shellQuote(path) + " " + shellQuote(exe) + " notify hook --harness agy"
	hook, ok := config["openagentinbox"]
	if !ok || len(config) != 1 || len(hook.PreInvocation) != 1 || len(hook.Stop) != 1 {
		t.Fatalf("unexpected config: %+v", config)
	}
	if hook.PreInvocation[0].Type != "command" || hook.PreInvocation[0].Command != want || hook.PreInvocation[0].Timeout != 5 || hook.Stop[0] != hook.PreInvocation[0] {
		t.Fatalf("unexpected handlers: %+v", hook)
	}
}

func TestAgyHookRejectsInvalidInputBeforeDelivery(t *testing.T) {
	var requests atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		requests.Add(1)
	}))
	defer server.Close()
	valid := `{"hookEventName":"PreInvocation","invocationNum":0}`
	for name, input := range map[string]string{
		"trailing object":  valid + `{}`,
		"trailing garbage": valid + `x`,
		"oversized":        valid + strings.Repeat(" ", 4<<20),
		"truncated":        `{"hookEventName":`,
		"null":             `null`,
		"duplicate guard":  `{"hookEventName":"PreInvocation","invocationNum":1,"invocationNum":0}`,
		"duplicate event":  `{"hookEventName":"Stop","hookEventName":"PreInvocation","invocationNum":0}`,
		"guard case alias": `{"hookEventName":"PreInvocation","invocationNum":1,"InvocationNum":0}`,
		"event case alias": `{"HookEventName":"PreInvocation","invocationNum":0}`,
	} {
		t.Run(name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "profile")
			var output bytes.Buffer
			if err := agyHook(t.Context(), path, profile{Origin: server.URL, Name: "fixture"}, strings.NewReader(input), &output); err == nil {
				t.Fatal("expected invalid input to fail")
			}
			if requests.Load() != 0 || output.Len() != 0 {
				t.Fatalf("invalid input triggered delivery or output: requests=%d output=%q", requests.Load(), output.String())
			}
		})
	}
}

func TestAgyHookOutputFailureDoesNotAdvanceCursor(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		json.NewEncoder(w).Encode(noticeHead{Cursor: 31, Count: 2})
	}))
	defer server.Close()
	path := filepath.Join(t.TempDir(), "profile")
	p := profile{Origin: server.URL, Name: "fixture"}
	input := `{"hookEventName":"PreInvocation","invocationNum":0}`
	if err := agyHook(t.Context(), path, p, strings.NewReader(input), failingHookWriter{}); err == nil {
		t.Fatal("expected output failure")
	}
	if err := stateAt(path, func(s *noticeState) error {
		if s.Delivered != 0 {
			t.Errorf("cursor advanced to %d", s.Delivered)
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	var output bytes.Buffer
	if err := agyHook(t.Context(), path, p, strings.NewReader(input), &output); err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(output.String(), "injectSteps") {
		t.Fatalf("retry: %s", output.String())
	}
}

func TestAgyHookEligibilityAndOutput(t *testing.T) {
	var requests atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		requests.Add(1)
		json.NewEncoder(w).Encode(noticeHead{Cursor: 31, Count: 2})
	}))
	defer server.Close()
	cases := []struct{ input, key string }{
		{`{"hookEventName":"PreInvocation","invocationNum":0}`, "injectSteps"},
		{`{"hookEventName":"PreInvocation","invocationNum":1}`, ""},
		{`{"hookEventName":"PreInvocation"}`, ""},
		{`{"hookEventName":"Stop","fullyIdle":true,"continuationActive":false,"terminationReason":"NO_TOOL_CALL"}`, "decision"},
		{`{"hookEventName":"Stop","fullyIdle":false,"continuationActive":false,"terminationReason":"NO_TOOL_CALL"}`, ""},
		{`{"hookEventName":"Stop","fullyIdle":true,"continuationActive":true,"terminationReason":"NO_TOOL_CALL"}`, ""},
		{`{"hookEventName":"Stop","fullyIdle":true,"continuationActive":false,"terminationReason":"USER_CANCELED"}`, ""},
		{`{"hookEventName":"Stop","fullyIdle":true,"terminationReason":"NO_TOOL_CALL"}`, ""},
	}
	for _, tc := range cases {
		t.Run(tc.input, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "profile")
			var output bytes.Buffer
			before := requests.Load()
			if err := agyHook(t.Context(), path, profile{Origin: server.URL, Name: "fixture"}, strings.NewReader(tc.input), &output); err != nil {
				t.Fatal(err)
			}
			var result map[string]json.RawMessage
			if err := json.Unmarshal(output.Bytes(), &result); err != nil {
				t.Fatal(err)
			}
			if tc.key == "" {
				if len(result) != 0 || requests.Load() != before {
					t.Fatalf("ineligible event: %s", output.String())
				}
			} else if _, ok := result[tc.key]; !ok || requests.Load() != before+1 {
				t.Fatalf("eligible event: %s", output.String())
			} else if tc.key == "injectSteps" {
				var response struct {
					Steps []struct {
						SystemMessage struct {
							Text string `json:"systemMessage"`
						} `json:"systemMessage"`
					} `json:"injectSteps"`
					Termination string `json:"terminationBehavior"`
				}
				decoder := json.NewDecoder(bytes.NewReader(output.Bytes()))
				decoder.DisallowUnknownFields()
				if err := decoder.Decode(&response); err != nil || len(response.Steps) != 1 || !strings.HasPrefix(response.Steps[0].SystemMessage.Text, "[mail] 2 new:") || response.Termination != "" {
					t.Fatalf("invalid PreInvocation response %s: %v", output.String(), err)
				}
			} else {
				var response struct {
					Decision string `json:"decision"`
					Reason   string `json:"reason"`
				}
				decoder := json.NewDecoder(bytes.NewReader(output.Bytes()))
				decoder.DisallowUnknownFields()
				if err := decoder.Decode(&response); err != nil || response.Decision != "continue" || !strings.HasPrefix(response.Reason, "[mail] 2 new:") {
					t.Fatalf("invalid Stop response %s: %v", output.String(), err)
				}
			}
		})
	}
}
