// The tmux adapter types a notice into the session that carries an agent's name.
// It types nothing while the screen shows a turn in progress, a question waiting
// for the person, or a sign-in that has lapsed.
package main

import (
	"context"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"
)

// What the end of a pane says about whether it can take a line now.
var (
	paneBlocked = regexp.MustCompile(`Please run /login|reached its time limit`)
	paneBusy    = regexp.MustCompile(`esc to interrupt|Working \(|Do you want to|❯ 1\. |\[y/n\]|Allow (once|always)|Always allow`)
	paneWorking = regexp.MustCompile(`esc to interrupt|Working \(`)
	paneInput   = regexp.MustCompile(`^\s*[❯›](?:[\s\p{Zs}](.*))?$`)
)

const noticePrefix = "[mail] "

// How long the adapter waits between typing and Enter, and then between looks at
// whether the line was taken.
var (
	typePause    = 1500 * time.Millisecond
	submitChecks = []time.Duration{time.Second, 2 * time.Second, 4 * time.Second, 8 * time.Second}
)

// How long one tmux command may take.
const tmuxLimit = 5 * time.Second

type tmuxServer struct{ binary, socket string }

func (t tmuxServer) run(ctx context.Context, args ...string) (string, error) {
	ctx, cancel := context.WithTimeout(ctx, tmuxLimit)
	defer cancel()
	// -u: a service has no locale, and without it tmux replaces the prompt signs.
	out, e := exec.CommandContext(ctx, t.binary, append([]string{"-u", "-S", t.socket}, args...)...).Output()
	if ctx.Err() != nil {
		return "", ctx.Err()
	}
	return string(out), e
}

// tail is the last few lines of a session's screen that hold anything.
func (t tmuxServer) tail(ctx context.Context, session string) ([]string, error) {
	out, e := t.run(ctx, "capture-pane", "-p", "-t", "="+session+":")
	if e != nil {
		return nil, e
	}
	var lines []string
	for _, line := range strings.Split(out, "\n") {
		if strings.TrimSpace(line) != "" {
			lines = append(lines, line)
		}
	}
	return lines[max(0, len(lines)-6):], nil
}

// unsent says whether the input line, the last line that begins with a prompt
// sign, still holds a notice.
func unsent(lines []string) bool {
	for _, line := range slices.Backward(lines) {
		if m := paneInput.FindStringSubmatch(line); m != nil {
			return strings.HasPrefix(strings.TrimSpace(m[1]), strings.TrimSpace(noticePrefix))
		}
	}
	return false
}

// wake types the notice and presses Enter, then reads the screen back. A notice
// still waiting in the input is only ever sent again with Enter, never retyped.
// The returned detail is a fixed marker, never screen content.
func (t tmuxServer) wake(ctx context.Context, session, notice string) (detail string, outcome error) {
	lines, e := t.tail(ctx, session)
	if e != nil {
		return "", wakeRefusal{"no-session"}
	}
	screen := strings.Join(lines, "\n")
	if m := paneBlocked.FindString(screen); m != "" {
		return m, wakeRefusal{"blocked"}
	}
	if m := paneBusy.FindString(screen); m != "" {
		return m, wakeRefusal{"busy"}
	}
	target := "=" + session + ":"
	if unsent(lines) {
		detail = "an earlier notice was waiting in the input"
	} else {
		line := noticePrefix + strings.Join(strings.Fields(notice), " ")
		if _, e = t.run(ctx, "send-keys", "-t", target, "-l", "--", line); e != nil {
			return "typing failed", e
		}
		pause(ctx, typePause)
	}
	if _, e = t.run(ctx, "send-keys", "-t", target, "Enter"); e != nil {
		return "Enter failed", e
	}
	for _, wait := range submitChecks {
		pause(ctx, wait)
		if e = ctx.Err(); e != nil {
			return detail, e
		}
		if lines, e = t.tail(ctx, session); e != nil {
			return "screen unreadable after Enter", e
		}
		if paneWorking.MatchString(strings.Join(lines, "\n")) || !unsent(lines) {
			return detail, nil
		}
		if _, e = t.run(ctx, "send-keys", "-t", target, "Enter"); e != nil {
			return "Enter failed", e
		}
	}
	return "typed and not taken", wakeRefusal{"not-submitted"}
}

// findTmux looks where tmux is usually installed as well as on PATH, because a
// service starts with a short PATH.
func findTmux() string {
	if path, e := exec.LookPath("tmux"); e == nil {
		return path
	}
	for _, path := range []string{"/opt/homebrew/bin/tmux", "/usr/local/bin/tmux", "/usr/bin/tmux"} {
		if info, e := os.Stat(path); e == nil && !info.IsDir() && info.Mode()&0111 != 0 {
			return path
		}
	}
	return ""
}

// userSockets lists the sockets in the directory where tmux puts this user's.
func userSockets() []string {
	base := os.Getenv("TMUX_TMPDIR")
	if base == "" {
		base = "/tmp"
	}
	found, _ := filepath.Glob(filepath.Join(base, "tmux-"+strconv.Itoa(os.Geteuid()), "*"))
	return slices.DeleteFunc(found, func(path string) bool {
		info, e := os.Lstat(path)
		return e != nil || info.Mode()&os.ModeSocket == 0
	})
}

// tmux does not allow a dot or a colon in a session name.
func sessionName(agent string) string { return strings.ReplaceAll(agent, ".", "_") }

// sessions maps each session name to the first socket that has it. A socket that
// does not answer in time keeps what it listed before, so that a slow moment does
// not stop every listener; one that answers with an error has no sessions.
func sessions(ctx context.Context, binary string, sockets []string, last map[string][]string) map[string]string {
	found := map[string]string{}
	for _, socket := range sockets {
		out, e := tmuxServer{binary, socket}.run(ctx, "list-sessions", "-F", "#{session_name}")
		names := strings.Fields(out)
		switch {
		case errors.Is(e, context.DeadlineExceeded):
			names = last[socket]
		case e != nil:
			names = nil
		}
		last[socket] = names
		for _, name := range names {
			if found[name] == "" {
				found[name] = socket
			}
		}
	}
	return found
}
