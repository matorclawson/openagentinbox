// One process wakes every agent configured for a user on a host. It finds the
// profiles itself, so there is no list to keep.
package main

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"
)

// serveConfig is optional. Without the file every profile is woken through the
// tmux session that carries its name.
type serveConfig struct {
	// A command that wakes any agent, used instead of tmux.
	Wake []string `json:"wake,omitempty"`
	// The tmux program, and the sockets to look in, first match first.
	Tmux        string   `json:"tmux,omitempty"`
	TmuxSockets []string `json:"tmux_sockets,omitempty"`
	// Profiles this process leaves alone.
	Skip []string `json:"skip,omitempty"`
	// Whether paired workspaces are watched for new agents. On unless false.
	Onboard *bool `json:"onboard,omitempty"`
}

type serveStatus struct {
	Updated     int64                 `json:"updated"`
	PID         int                   `json:"pid"`
	ConfigError string                `json:"config_error,omitempty"`
	Agents      map[string]taskStatus `json:"agents"`
	// Profiles that are not watched, and why.
	Idle    map[string]string     `json:"idle"`
	Onboard map[string]taskStatus `json:"onboard"`
}

// loggedKey marks a listener whose wake outcomes are logged by its caller.
type loggedKey struct{}

func serveBase(home string) string { return filepath.Join(home, ".config/openagentinbox/serve") }

func readServeConfig(path string) (serveConfig, error) {
	var c serveConfig
	if _, e := os.Lstat(path); os.IsNotExist(e) {
		return c, nil
	}
	if e := readPrivateConfig(path, &c); e != nil {
		return c, e
	}
	for _, path := range append(slices.Clone(c.TmuxSockets), c.Tmux) {
		if path != "" && !filepath.IsAbs(path) {
			return c, fmt.Errorf("configuration: %q must be an absolute path", path)
		}
	}
	if len(c.Wake) > 0 && !filepath.IsAbs(c.Wake[0]) {
		return c, errors.New("configuration: wake must start with an absolute path")
	}
	return c, nil
}

// discovered is what one look at the host found.
type discovered struct {
	agents  []string
	spec    map[string]string
	socket  map[string]string
	idle    map[string]string
	origins []string
}

func discover(ctx context.Context, home string, c serveConfig, last map[string][]string) (discovered, error) {
	d := discovered{spec: map[string]string{}, socket: map[string]string{}, idle: map[string]string{}}
	dir := filepath.Join(home, ".config/openagentinbox/seats")
	entries, e := os.ReadDir(dir)
	if e != nil && !os.IsNotExist(e) {
		return d, e
	}
	binary := c.Tmux
	if binary == "" {
		binary = findTmux()
	}
	var found map[string][]string
	if len(c.Wake) == 0 && binary != "" {
		sockets := c.TmuxSockets
		if len(sockets) == 0 {
			sockets = userSockets()
		}
		found = sessions(ctx, binary, sockets, last)
	}
	// Two profiles that would be woken through one session name: neither is, until
	// one of them is skipped.
	claimed := map[string]int{}
	for _, entry := range entries {
		if name, ok := strings.CutSuffix(entry.Name(), ".json"); ok && safeName.MatchString(name) && !slices.Contains(c.Skip, name) {
			if p, e := readProfile(filepath.Join(dir, entry.Name())); e == nil && p.Name == name {
				claimed[sessionName(name)]++
			}
		}
	}
	for _, entry := range entries {
		name, ok := strings.CutSuffix(entry.Name(), ".json")
		if !ok || !safeName.MatchString(name) {
			continue
		}
		if slices.Contains(c.Skip, name) {
			d.idle[name] = "skipped by the configuration"
			continue
		}
		p, e := readProfile(filepath.Join(dir, entry.Name()))
		if e != nil {
			d.idle[name] = "unusable profile: " + brief(e)
			continue
		}
		if p.Name != name {
			d.idle[name] = "profile name differs from its file name"
			continue
		}
		// A changed profile or target restarts the listener.
		spec := []string{fmt.Sprintf("%x", sha256.Sum256([]byte(p.Origin+"\x00"+p.Token)))}
		if len(c.Wake) > 0 {
			spec = append(spec, c.Wake...)
		} else {
			on := found[sessionName(name)]
			// Watching it would tell the server that mail can reach it.
			switch {
			case binary == "":
				d.idle[name] = "tmux was not found and no wake command is configured"
			case claimed[sessionName(name)] > 1:
				d.idle[name] = "another profile has the same tmux session name; skip one of them"
			case len(on) == 0:
				d.idle[name] = "no tmux session with its name"
			case len(on) > 1 && len(c.TmuxSockets) == 0:
				d.idle[name] = "a session with its name is on more than one socket; list tmux_sockets in order"
			}
			if d.idle[name] != "" {
				continue
			}
			socket := on[0]
			d.socket[name] = socket
			spec = append(spec, binary, socket)
		}
		d.agents = append(d.agents, name)
		d.spec[name] = strings.Join(spec, "\x00")
	}
	if c.Onboard == nil || *c.Onboard {
		hosts, _ := filepath.Glob(filepath.Join(home, ".config/openagentinbox/hosts", "*", "host.json"))
		for _, path := range hosts {
			if p, e := readProfile(path); e == nil && hostPath(home, p.Origin) == path {
				d.origins = append(d.origins, p.Origin)
			}
		}
	}
	return d, nil
}

func logWake(out io.Writer, name, detail string, e error) {
	outcome := "submitted"
	if r, refused := refusal(e); refused {
		outcome = r.reason
	} else if e != nil {
		outcome = "failed: " + brief(e)
	}
	if detail != "" {
		outcome += " (" + detail + ")"
	}
	fmt.Fprintf(out, "%s %s wake %s\n", time.Now().UTC().Format(time.RFC3339), name, outcome)
}

func serveAgent(ctx, wakeCtx context.Context, home, name string, c serveConfig, binary, socket string) error {
	path := filepath.Join(home, ".config/openagentinbox/seats", name+".json")
	p, e := readProfile(path)
	if e != nil {
		return e
	}
	return listen(context.WithValue(ctx, loggedKey{}, true), path, p, func(msg string, lease *os.File) error {
		// A listener that is stopping starts no new wake.
		if e := ctx.Err(); e != nil {
			return e
		}
		var detail string
		var e error
		if len(c.Wake) > 0 {
			e = command(wakeCtx, p, path, c.Wake, msg, lease)
		} else {
			detail, e = tmuxServer{binary, socket}.wake(wakeCtx, sessionName(name), msg)
		}
		logWake(os.Stderr, name, detail, e)
		return e
	})
}

func serve(ctx context.Context, home string) error {
	base := serveBase(home)
	if e := os.MkdirAll(filepath.Dir(base), 0700); e != nil {
		return e
	}
	config, e := readServeConfig(base + ".json")
	if e != nil {
		return e
	}
	run := func() error {
		if e := os.Remove(base + ".status"); e != nil && !os.IsNotExist(e) {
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
		listed := map[string][]string{}
		reported := ""
		ticker := time.NewTicker(superviseEvery)
		defer ticker.Stop()
		for ctx.Err() == nil {
			problem := ""
			// An unreadable edit keeps the last good configuration running.
			if next, e := readServeConfig(base + ".json"); e != nil {
				problem = brief(e)
			} else {
				config = next
			}
			current := config
			if current.Tmux == "" {
				current.Tmux = findTmux()
			}
			d, e := discover(ctx, home, current, listed)
			if ctx.Err() != nil {
				break
			}
			if e != nil {
				// The profiles cannot be listed: keep what is running.
				problem = brief(e)
			} else {
				reconcile(ctx, agents, "agent", d.agents, func(name string) string { return d.spec[name] }, func(ctx, wake context.Context, name string) error {
					return serveAgent(ctx, wake, home, name, current, current.Tmux, d.socket[name])
				})
				reconcile(ctx, watchers, "onboarding", d.origins, func(string) string { return "" }, func(ctx, _ context.Context, origin string) error {
					return onboard(ctx, home, origin, true)
				})
			}
			if problem != reported && problem != "" {
				fmt.Fprintln(os.Stderr, problem)
			}
			reported = problem
			status := serveStatus{Updated: time.Now().Unix(), PID: os.Getpid(), ConfigError: problem,
				Agents: map[string]taskStatus{}, Idle: d.idle, Onboard: map[string]taskStatus{}}
			for name, t := range agents {
				status.Agents[name] = t.report()
			}
			for origin, t := range watchers {
				status.Onboard[origin] = t.report()
			}
			if e := writeStatus(base+".status", status); e != nil {
				fmt.Fprintln(os.Stderr, "status:", e)
			}
			select {
			case <-ctx.Done():
			case <-ticker.C:
			}
		}
		return nil
	}
	return holdAlone(ctx, base+".lock", run)
}

// serveReport says what the running process last wrote. It fails unless every
// agent and workspace it watches is connected.
func serveReport(home string, out io.Writer) error {
	base := serveBase(home)
	switch e := locked(base+".lock", false, func() error { return nil }); {
	case e == nil:
		return errors.New("notify serve is not running")
	case !errors.Is(e, errOccupied):
		return e
	}
	raw, e := os.ReadFile(base + ".status")
	if e != nil {
		return fmt.Errorf("no status yet: %w", e)
	}
	var s serveStatus
	if e = json.Unmarshal(raw, &s); e != nil {
		return e
	}
	if time.Since(time.Unix(s.Updated, 0)) > 30*time.Second {
		return errors.New("notify serve is not responding: its status is old")
	}
	disconnected := map[string]string{}
	count := func(tasks map[string]taskStatus) map[string]int {
		connected := 0
		for name, t := range tasks {
			switch {
			case t.Connected:
				connected++
			case t.Error != "":
				disconnected[name] = t.Error
			default:
				disconnected[name] = "no answer from the server yet"
			}
		}
		return map[string]int{"watched": len(tasks), "connected": connected}
	}
	report := map[string]any{"pid": s.PID, "agents": count(s.Agents), "onboarding": count(s.Onboard), "not_watched": s.Idle, "disconnected": disconnected}
	if s.ConfigError != "" {
		report["config_error"] = s.ConfigError
	}
	if e = json.NewEncoder(out).Encode(report); e != nil {
		return e
	}
	if len(disconnected) > 0 || s.ConfigError != "" {
		return errors.New("not everything watched is connected")
	}
	return nil
}

func serveCommand(ctx context.Context, home string, a []string) error {
	switch {
	case len(a) == 0:
		keepConnectionsAlive()
		return serve(ctx, home)
	case len(a) == 1 && a[0] == "status":
		return serveReport(home, os.Stdout)
	case len(a) == 1 && a[0] == "refresh":
		return refreshServices(ctx, home)
	case len(a) <= 2 && (a[0] == "install" || a[0] == "uninstall"):
		label := defaultLabel
		if len(a) == 2 {
			label = a[1]
		}
		if a[0] == "install" {
			return installService(ctx, home, label)
		}
		return uninstallService(ctx, home, label)
	}
	return errors.New(notifyHelp)
}
