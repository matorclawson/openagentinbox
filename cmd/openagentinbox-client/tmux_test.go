package main

import (
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"testing"
	"time"
)

// The adapter against a real tmux, where one is installed. The session runs a
// prompt that records each line it is given.
func TestTmuxWakeAgainstARealServer(t *testing.T) {
	binary := findTmux()
	if binary == "" {
		t.Skip("tmux is not installed")
	}
	// A socket path must be short.
	dir, err := os.MkdirTemp("/tmp", "oai-tmux")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	for _, name := range []string{"LANG", "LC_ALL", "LC_CTYPE", "TMUX"} {
		t.Setenv(name, "")
		os.Unsetenv(name)
	}
	pane := tmuxServer{binary, filepath.Join(dir, "s")}
	script := filepath.Join(dir, "prompt")
	taken := filepath.Join(dir, "taken")
	if err := os.WriteFile(script, []byte(boxedPrompt(shellQuote(taken))), 0o700); err != nil {
		t.Fatal(err)
	}
	for _, session := range []string{"two_b-more", "two_b"} {
		out := taken
		if session != "two_b" {
			out = "/dev/null"
		}
		command := "/bin/sh " + shellQuote(script)
		if out == "/dev/null" {
			command = "sleep 600"
		}
		if b, err := exec.Command(binary, "-u", "-f", "/dev/null", "-S", pane.socket, "new-session", "-d", "-x", "120", "-y", "20", "-s", session, command).CombinedOutput(); err != nil {
			t.Fatal(err, string(b))
		}
	}
	t.Cleanup(func() { exec.Command(binary, "-S", pane.socket, "kill-server").Run() })
	found := sessions(t.Context(), binary, []string{pane.socket, filepath.Join(dir, "absent")}, map[string][]string{})
	if !slices.Equal(found[sessionName("two.b")], []string{pane.socket}) || len(found) != 2 {
		t.Fatal(found)
	}
	for end := time.Now().Add(5 * time.Second); ; time.Sleep(50 * time.Millisecond) {
		screen, err := pane.screen(t.Context(), "=two_b:")
		if _, ok := editor(screen); err == nil && ok {
			break
		}
		if time.Now().After(end) {
			t.Fatal("no prompt", screen, err)
		}
	}
	pauseBefore, checks := typePause, submitChecks
	typePause, submitChecks = 200*time.Millisecond, []time.Duration{500 * time.Millisecond, time.Second}
	t.Cleanup(func() { typePause, submitChecks = pauseBefore, checks })
	const notice = `1 new: ~/.local/bin/oai --seat two.b inbox; $HOME 'quoted' Enter`
	for range 2 {
		if detail, err := pane.wake(t.Context(), "two_b", notice); err != nil {
			t.Fatal(detail, err)
		}
	}
	if got, want := lines(taken), []string{noticePrefix + notice, noticePrefix + notice}; !slices.Equal(got, want) {
		t.Fatalf("the session was given %q", got)
	}
	// Words typed at the prompt and not sent are left alone.
	if b, err := exec.Command(binary, "-S", pane.socket, "send-keys", "-t", "=two_b:", "-l", "half a sentence").CombinedOutput(); err != nil {
		t.Fatal(err, string(b))
	}
	time.Sleep(200 * time.Millisecond)
	if detail, err := pane.wake(t.Context(), "two_b", notice); detail != "text at the prompt" || err == nil {
		t.Fatal(detail, err)
	}
	if len(lines(taken)) != 2 {
		t.Fatalf("a draft was sent: %q", lines(taken))
	}
	if _, err := pane.wake(t.Context(), "two", notice); err == nil {
		t.Fatal("woke a session by a prefix of its name")
	}
}

// A shell prompt drawn as a box between two rules, with the cursor left inside it.
func boxedPrompt(taken string) string {
	return `#!/bin/sh
rule='────────────────────'
while printf '\033[H\033[2J%s\n\342\235\257 \n%s\n  footer\033[2;3H' "$rule" "$rule" && IFS= read -r line; do
	printf '%s\n' "$line" >> ` + taken + `
done
`
}
