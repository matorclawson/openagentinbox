package main

import (
	"bytes"
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

// A stand-in for tmux. The "socket" is a directory that holds the session list,
// the screen of the one pane and a record of what was typed and pressed. Enter
// takes the line once the file "takes" exists.
const fakeTmux = `#!/bin/sh
dir=$3
shift 3
case $1 in
list-sessions) cat "$dir/sessions" 2>/dev/null || exit 1 ;;
capture-pane) cat "$dir/screen" ;;
send-keys)
	if [ "$4" = -l ]; then
		printf '%s\n' "$6" >> "$dir/typed"
		printf '❯ %s\n' "$6" > "$dir/screen"
	else
		echo "$4" >> "$dir/pressed"
		if [ -e "$dir/takes" ]; then printf 'esc to interrupt\n❯ \n' > "$dir/screen"; fi
	fi ;;
esac
`

func fakePane(t *testing.T, screen string) (tmuxServer, string) {
	t.Helper()
	dir := t.TempDir()
	binary := filepath.Join(dir, "tmux")
	for name, body := range map[string]string{"tmux": fakeTmux, "screen": screen, "sessions": "one\n"} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o700); err != nil {
			t.Fatal(err)
		}
	}
	pause, checks := typePause, submitChecks
	typePause, submitChecks = time.Millisecond, []time.Duration{time.Millisecond, time.Millisecond}
	t.Cleanup(func() { typePause, submitChecks = pause, checks })
	return tmuxServer{binary, dir}, dir
}

func lines(path string) []string {
	raw, _ := os.ReadFile(path)
	if len(raw) == 0 {
		return nil
	}
	return strings.Split(strings.TrimSuffix(string(raw), "\n"), "\n")
}

func TestTmuxWakeTypesNothingIntoAPaneThatCannotTakeIt(t *testing.T) {
	for screen, reason := range map[string]string{
		"✻ Working (3s · esc to interrupt)\n❯ \n": "busy",
		"Do you want to proceed?\n❯ 1. Yes\n":     "busy",
		"Please run /login\n❯ \n":                 "blocked",
	} {
		pane, dir := fakePane(t, screen)
		_, e := pane.wake(t.Context(), "one", "1 new: client inbox")
		if r, ok := refusal(e); !ok || r.reason != reason {
			t.Errorf("%q: %v, want %s", screen, e, reason)
		}
		if got := append(lines(dir+"/typed"), lines(dir+"/pressed")...); len(got) != 0 {
			t.Errorf("%q: sent %q", screen, got)
		}
	}
}

func TestTmuxWakeTypesOnceAndThenOnlyPressesEnter(t *testing.T) {
	pane, dir := fakePane(t, "earlier output\n❯ \n")
	_, e := pane.wake(t.Context(), "one", "2 new:\nclient inbox")
	if r, ok := refusal(e); !ok || r.reason != "not-submitted" {
		t.Fatalf("a line that is never taken: %v", e)
	}
	want := []string{"[mail] 2 new: client inbox"}
	if got := lines(dir + "/typed"); !slices.Equal(got, want) {
		t.Fatalf("typed %q", got)
	}
	pressed := len(lines(dir + "/pressed"))
	if pressed != 1+len(submitChecks) {
		t.Fatalf("pressed %d times", pressed)
	}
	// The next try finds the line still waiting.
	if err := os.WriteFile(dir+"/takes", nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if _, e = pane.wake(t.Context(), "one", "3 new: client inbox"); e != nil {
		t.Fatal(e)
	}
	if got := lines(dir + "/typed"); !slices.Equal(got, want) {
		t.Fatalf("retyped: %q", got)
	}
	if len(lines(dir+"/pressed")) != pressed+1 {
		t.Fatalf("pressed %q", lines(dir+"/pressed"))
	}
}

// An empty prompt is the input line, whatever the history above it holds.
func TestTmuxWakeReadsTheLastPromptAsTheInput(t *testing.T) {
	for screen, waiting := range map[string]bool{
		"\u276f [mail] 1 new: x\nanswered\n\u276f":   false,
		"\u276f [mail] 1 new: x\nanswered\n\u276f ":  false,
		"answered\n\u276f\u00a0[mail] 1 new: x":      true,
		"answered\n  \u203a [mail] 1 new: x\nfooter": true,
		"\u276f half a sentence":                     false,
	} {
		if unsent(strings.Split(screen, "\n")) != waiting {
			t.Errorf("%q: want %v", screen, waiting)
		}
	}
}

func TestServeFindsProfilesAndWakesThem(t *testing.T) {
	every := superviseEvery
	superviseEvery = 20 * time.Millisecond
	t.Cleanup(func() { superviseEvery = every })
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		waiting := r.Header.Get("Authorization") == "Bearer "+strings.Repeat("a", 43)
		switch r.URL.Path {
		case "/api/agent/watch":
			if waiting && r.URL.Query().Get("after") == "0" {
				w.Write([]byte(`{"cursor":1}`))
				return
			}
			select {
			case <-r.Context().Done():
			case <-time.After(50 * time.Millisecond):
			}
			w.Write([]byte(`{"cursor":0}`))
		case "/api/agent/notice":
			w.Write([]byte(`{"cursor":1,"count":1}`))
		default:
			w.Write([]byte(`{}`))
		}
	}))
	defer server.Close()
	pane, dir := fakePane(t, "❯ \n")
	if err := os.WriteFile(dir+"/takes", nil, 0o600); err != nil {
		t.Fatal(err)
	}
	home := t.TempDir()
	profiles := filepath.Join(home, ".config/openagentinbox/seats")
	if err := os.MkdirAll(profiles, 0o700); err != nil {
		t.Fatal(err)
	}
	add := func(name, letter string) {
		t.Helper()
		if err := installProfile(filepath.Join(profiles, name+".json"), profile{server.URL, name, strings.Repeat(letter, 43)}); err != nil {
			t.Fatal(err)
		}
	}
	add("one", "a")
	add("two.b", "b")
	add("left-alone", "c")
	if err := os.WriteFile(filepath.Join(profiles, "broken.json"), []byte("{"), 0o600); err != nil {
		t.Fatal(err)
	}
	config, err := json.Marshal(serveConfig{Tmux: pane.binary, TmuxSockets: []string{dir}, Skip: []string{"left-alone"}})
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(serveBase(home)+".json", config, 0o600); err != nil {
		t.Fatal(err)
	}
	type report struct {
		Agents     struct{ Watched, Connected int }
		NotWatched map[string]string `json:"not_watched"`
	}
	await := func(what string, ok func(report, error) bool) {
		t.Helper()
		var last report
		var err error
		for end := time.Now().Add(10 * time.Second); time.Now().Before(end); time.Sleep(10 * time.Millisecond) {
			var out bytes.Buffer
			last = report{}
			err = serveReport(home, &out)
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
	ctx, cancel := context.WithCancel(t.Context())
	done := make(chan error, 1)
	go func() { done <- serve(ctx, home) }()
	defer func() {
		cancel()
		if err := <-done; err != nil {
			t.Error(err)
		}
	}()
	await("only the profile with a session is watched", func(r report, e error) bool {
		return e == nil && r.Agents.Watched == 1 && r.Agents.Connected == 1 && r.NotWatched["two.b"] != "" &&
			r.NotWatched["left-alone"] != "" && r.NotWatched["broken"] != ""
	})
	await("the waiting mail is typed", func(report, error) bool { return len(lines(dir+"/typed")) == 1 })
	if line := lines(dir + "/typed")[0]; !strings.HasPrefix(line, "[mail] 1 new: ") {
		t.Errorf("typed %q", line)
	}
	if err := serve(t.Context(), home); err == nil {
		t.Error("a second process started")
	}
	// A session appears for one profile, and a new profile with its session.
	add("three", "d")
	if err := os.WriteFile(dir+"/sessions", []byte("one\ntwo_b\nthree\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	await("new sessions and profiles", func(r report, e error) bool { return e == nil && r.Agents.Connected == 3 })
	if err := os.Remove(filepath.Join(profiles, "three.json")); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(dir+"/sessions", []byte("one\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	await("removed profile and session", func(r report, e error) bool { return e == nil && r.Agents.Watched == 1 })
}

func TestServeFindsPairedWorkspaces(t *testing.T) {
	home := t.TempDir()
	const origin = "https://inbox.example"
	if err := os.MkdirAll(filepath.Dir(hostPath(home, origin)), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := installProfile(hostPath(home, origin), profile{origin, "host", strings.Repeat("h", 43)}); err != nil {
		t.Fatal(err)
	}
	found, err := discover(t.Context(), home, serveConfig{Wake: []string{"/bin/true"}}, map[string][]string{})
	if err != nil || !slices.Equal(found.origins, []string{origin}) {
		t.Fatal(found.origins, err)
	}
	off := false
	found, err = discover(t.Context(), home, serveConfig{Wake: []string{"/bin/true"}, Onboard: &off}, map[string][]string{})
	if err != nil || len(found.origins) != 0 {
		t.Fatal(found.origins, err)
	}
}

func TestServeServiceDefinitions(t *testing.T) {
	const exe = "/Users/example/Space & Tools/client"
	_, path, body, err := serviceDefinition("darwin", "/Users/example", exe, "org.example.mail")
	if err != nil || !strings.HasSuffix(path, "/Library/LaunchAgents/org.example.mail.plist") || !ours(body) ||
		!strings.Contains(body, "<string>/Users/example/Space &amp; Tools/client</string><string>notify</string><string>serve</string>") {
		t.Fatal(path, body, err)
	}
	id, _, body, err := serviceDefinition("linux", "/home/example", "/opt/client", defaultLabel)
	if err != nil || id != defaultLabel+".service" || !ours(body) || !strings.Contains(body, `ExecStart="/opt/client" notify serve`) {
		t.Fatal(id, body, err)
	}
	for _, label := range []string{"", "../x", "a b"} {
		if _, _, _, err = serviceDefinition("darwin", "/Users/example", exe, label); err == nil {
			t.Errorf("accepted the label %q", label)
		}
	}
	file := filepath.Join(t.TempDir(), "service")
	if err = os.WriteFile(file, []byte("someone else's"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err = writeService(file, body); err == nil {
		t.Fatal("replaced another definition")
	}
	if err = os.Remove(file); err != nil {
		t.Fatal(err)
	}
	// Only services that run this client are installed again after an upgrade.
	home := t.TempDir()
	for _, platform := range []string{"darwin", "linux"} {
		for label, program := range map[string]string{"mine": "/opt/a & b/client", "other": "/opt/other/client"} {
			_, path, text, err := serviceDefinition(platform, home, program, label)
			if err == nil {
				err = writeService(path, text)
			}
			if err != nil {
				t.Fatal(err)
			}
		}
		if got := installedLabels(platform, home, "/opt/a & b/client"); !slices.Equal(got, []string{"mine"}) {
			t.Errorf("%s: %q", platform, got)
		}
	}
	for _, next := range []string{body, body + "# newer\n"} {
		if err = writeService(file, next); err != nil {
			t.Fatal(err)
		}
	}
}

func TestServeServiceIsNotInstalledFromAMountedVolume(t *testing.T) {
	const away = "/Volumes/No Such Disk/bin/client"
	if err := onLocalDisk("darwin", "the client", away); err == nil || !strings.Contains(err.Error(), "external or shared volume") {
		t.Error(err)
	}
	for platform, path := range map[string]string{"linux": away, "darwin": filepath.Join(t.TempDir(), "not/yet/there")} {
		if err := onLocalDisk(platform, "the client", path); err != nil {
			t.Error(platform, err)
		}
	}
}
