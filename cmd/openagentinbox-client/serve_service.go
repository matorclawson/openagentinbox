// Installing notify serve as one user service, and installing it again after an upgrade.
package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"strconv"
	"strings"
	"time"
)

const notifyLabel = "ac.zeo.openagentinbox.notify"
const legacyNotifyLabel = "openagentinbox-client"

var serviceLabel = regexp.MustCompile(`^[a-z0-9][a-z0-9._-]{0,127}$`)

func notifyServiceLabels(label string) (canonical, legacy string) {
	switch {
	case label == notifyLabel || label == legacyNotifyLabel:
		return notifyLabel, legacyNotifyLabel
	case strings.HasPrefix(label, notifyLabel+"."):
		return label, strings.TrimPrefix(label, notifyLabel+".")
	default:
		return notifyLabel + "." + label, label
	}
}

// serviceLog is where the macOS service writes.
func serviceLog(home, label string) string {
	return filepath.Join(home, "Library/Logs", label+".log")
}

// serviceDefinition returns the service's identifier, its file and the file's text.
func serviceDefinition(platform, home, exe, label string) (string, string, string, error) {
	if !serviceLabel.MatchString(strings.ToLower(label)) {
		return "", "", "", errors.New("a service label holds letters, digits, dots, dashes and underscores")
	}
	switch platform {
	case "darwin":
		args := ""
		for _, v := range []string{exe, "notify", "serve"} {
			args += xmlArg(v)
		}
		log := serviceLog(home, label)
		body := `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>Label</key>` + xmlArg(label) +
			`<key>ProgramArguments</key><array>` + args + `</array><key>EnvironmentVariables</key><dict><key>HOME</key>` + xmlArg(home) + `</dict><key>RunAtLoad</key><true/><key>KeepAlive</key><true/><key>ThrottleInterval</key><integer>10</integer>` +
			`<key>ExitTimeOut</key><integer>30</integer><key>StandardOutPath</key>` + xmlArg(log) + `<key>StandardErrorPath</key>` + xmlArg(log) + `</dict></plist>`
		return label, filepath.Join(home, "Library/LaunchAgents", label+".plist"), body, nil
	case "linux":
		// A stop signals the main process alone first, so that it can let running wakes finish.
		// The service reads the home it was installed from.
		env := "Environment=" + strconv.Quote(strings.ReplaceAll("HOME="+home, "%", "%%"))
		body := "[Unit]\nDescription=OpenAgentInbox mail wake service\n[Service]\n" + env + "\nExecStart=" + unitArg(exe) + " notify serve\nRestart=always\nRestartSec=10\nTimeoutStopSec=30\nKillMode=mixed\nUMask=0077\n[Install]\nWantedBy=default.target\n"
		return label + ".service", filepath.Join(home, ".config/systemd/user", label+".service"), body, nil
	default:
		return "", "", "", errors.New("run notify serve under this host’s process supervisor")
	}
}

// ours says whether a definition on disk is one this command wrote.
func ours(body string) bool {
	return strings.Contains(body, "<string>notify</string><string>serve</string>") || strings.Contains(body, "Description=OpenAgentInbox mail wake service\n")
}

func serviceRun(ctx context.Context, name string, args ...string) error {
	cmd := exec.CommandContext(ctx, name, args...)
	cmd.Stdout, cmd.Stderr = os.Stdout, os.Stderr
	return cmd.Run()
}

// writeService puts the definition in place whole. It replaces only its own.
func writeService(path, body string) error {
	old, e := os.ReadFile(path)
	if e == nil && !ours(string(old)) {
		return fmt.Errorf("%s exists and was not written by this command", path)
	}
	if e != nil && !os.IsNotExist(e) {
		return e
	}
	if e = os.MkdirAll(filepath.Dir(path), 0700); e != nil {
		return e
	}
	f, e := os.CreateTemp(filepath.Dir(path), ".serve-*")
	if e != nil {
		return e
	}
	defer os.Remove(f.Name())
	_, e = f.WriteString(body)
	if e == nil {
		e = f.Sync()
	}
	if ce := f.Close(); e == nil {
		e = ce
	}
	if e != nil {
		return e
	}
	return os.Rename(f.Name(), path)
}

// onLocalDisk refuses, on macOS, a path that lives on a mounted volume: a login
// service there fails to start. Links are followed as far as the path exists.
func onLocalDisk(platform, what, path string) error {
	if platform != "darwin" {
		return nil
	}
	rest := ""
	for at := filepath.Clean(path); ; at = filepath.Dir(at) {
		real, e := filepath.EvalSymlinks(at)
		if e == nil {
			path = filepath.Join(real, rest)
			break
		}
		if !os.IsNotExist(e) || at == filepath.Dir(at) {
			return fmt.Errorf("%s: %w", what, e)
		}
		rest = filepath.Join(filepath.Base(at), rest)
	}
	if strings.HasPrefix(path, "/Volumes/") {
		return fmt.Errorf("%s is on an external or shared volume (%s); macOS does not start a login service from one: put the client in ~/.local/bin on the startup disk", what, path)
	}
	return nil
}

// installService writes the definition and starts the service, restarting one
// that runs so that it picks up a new client.
func installService(ctx context.Context, home, label string) error {
	if os.Geteuid() == 0 {
		return errors.New("run as the user whose agents it wakes, without sudo")
	}
	label, legacy := notifyServiceLabels(label)
	exe, e := os.Executable()
	if e != nil {
		return e
	}
	id, path, body, e := serviceDefinition(runtime.GOOS, home, exe, label)
	if e != nil {
		return e
	}
	for what, used := range map[string]string{"the client": exe, "the service definition": path, "the log": serviceLog(home, label)} {
		if e = onLocalDisk(runtime.GOOS, what, used); e != nil {
			return e
		}
	}
	// launchd does not start a job whose log directory is missing.
	if runtime.GOOS == "darwin" {
		if e = os.MkdirAll(filepath.Dir(serviceLog(home, label)), 0700); e != nil {
			return e
		}
	}
	legacyID, legacyPath, _, e := serviceDefinition(runtime.GOOS, home, exe, legacy)
	if e != nil {
		return e
	}
	return migrateUserService(ctx, legacyID, legacyPath, id, path, ours, func() error {
		if e := writeService(path, body); e != nil {
			return e
		}
		fmt.Println("User service:", path)
		return startNotifyService(ctx, id, path)
	})
}

func startNotifyService(ctx context.Context, id, path string) error {
	if runtime.GOOS == "linux" {
		for _, args := range [][]string{{"daemon-reload"}, {"enable", id}, {"restart", id}} {
			if e := serviceRun(ctx, "systemctl", append([]string{"--user"}, args...)...); e != nil {
				return e
			}
		}
		return nil
	}
	domain := "gui/" + strconv.Itoa(os.Getuid())
	if exec.CommandContext(ctx, "launchctl", "print", domain+"/"+id).Run() == nil {
		if e := serviceRun(ctx, "launchctl", "bootout", domain+"/"+id); e != nil {
			return e
		}
	}
	// launchd finishes removing the old job after bootout has returned.
	for end := time.Now().Add(45 * time.Second); ; pause(ctx, time.Second) {
		e := exec.CommandContext(ctx, "launchctl", "bootstrap", domain, path).Run()
		if e == nil || ctx.Err() != nil || time.Now().After(end) {
			if e != nil {
				return fmt.Errorf("launchctl bootstrap %s %s: %w", domain, path, e)
			}
			return nil
		}
	}
}

// installedLabels names the services of this command that run the given client.
func installedLabels(platform, home, exe string) []string {
	pattern, suffix, program := "Library/LaunchAgents/*.plist", ".plist", xmlArg(exe)
	if platform == "linux" {
		pattern, suffix, program = ".config/systemd/user/*.service", ".service", "ExecStart="+unitArg(exe)+" "
	}
	files, _ := filepath.Glob(filepath.Join(home, pattern))
	var labels []string
	for _, file := range files {
		if body, e := os.ReadFile(file); e == nil && ours(string(body)) && strings.Contains(string(body), program) {
			labels = append(labels, strings.TrimSuffix(filepath.Base(file), suffix))
		}
	}
	return labels
}

// refreshServices installs each of those again, which restarts it on the client
// that is now in place. With none installed it does nothing.
func refreshServices(ctx context.Context, home string) error {
	exe, e := os.Executable()
	if e != nil {
		return e
	}
	refreshed := map[string]bool{}
	for _, label := range installedLabels(runtime.GOOS, home, exe) {
		canonical, _ := notifyServiceLabels(label)
		if refreshed[canonical] {
			continue
		}
		refreshed[canonical] = true
		if e = installService(ctx, home, canonical); e != nil {
			return e
		}
	}
	return nil
}

func uninstallService(ctx context.Context, home, label string) error {
	label, legacy := notifyServiceLabels(label)
	id, path, _, e := serviceDefinition(runtime.GOOS, home, "unused", label)
	if e != nil {
		return e
	}
	old, e := os.ReadFile(path)
	if os.IsNotExist(e) {
		id, path, _, e = serviceDefinition(runtime.GOOS, home, "unused", legacy)
		if e != nil {
			return e
		}
		old, e = os.ReadFile(path)
	}
	if e != nil {
		return e
	}
	if !ours(string(old)) {
		return fmt.Errorf("%s was not written by this command", path)
	}
	if runtime.GOOS == "linux" {
		if e = serviceRun(ctx, "systemctl", "--user", "disable", "--now", id); e != nil {
			return e
		}
	} else {
		domain := "gui/" + strconv.Itoa(os.Getuid())
		if exec.CommandContext(ctx, "launchctl", "print", domain+"/"+id).Run() == nil {
			if e := serviceRun(ctx, "launchctl", "bootout", domain+"/"+id); e != nil {
				return e
			}
		}
	}
	return os.Remove(path)
}
