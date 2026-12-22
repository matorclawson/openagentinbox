package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"syscall"
	"time"
)

// migrateUserService stops the old label before starting the canonical one.
// Keep the old definition available until the manager accepts the new job.
func migrateUserService(ctx context.Context, legacyID, legacyPath, id, path string, owns func(string) bool, start func() error) error {
	dir := filepath.Dir(path)
	if err := os.MkdirAll(dir, 0700); err != nil {
		return err
	}
	lock, err := os.Open(dir)
	if err != nil {
		return err
	}
	defer lock.Close()
	if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		return fmt.Errorf("another service operation is using %s: %w", dir, err)
	}
	body, err := os.ReadFile(legacyPath)
	if os.IsNotExist(err) {
		return start()
	}
	if err != nil {
		return err
	}
	if !owns(string(body)) {
		return fmt.Errorf("existing service definition differs: %s", legacyPath)
	}
	_, err = os.Lstat(path)
	if err == nil {
		return fmt.Errorf("both %s and %s exist; resolve the duplicate definitions before migrating", legacyPath, path)
	}
	if !os.IsNotExist(err) {
		return err
	}
	test := func(name string, args ...string) bool {
		return exec.CommandContext(ctx, name, args...).Run() == nil
	}
	domain := "gui/" + strconv.Itoa(os.Getuid())
	var restore func(context.Context) error
	var stopNew func(context.Context) error
	if runtime.GOOS == "linux" {
		enabled := test("systemctl", "--user", "is-enabled", "--quiet", legacyID)
		active := test("systemctl", "--user", "is-active", "--quiet", legacyID)
		restore = func(ctx context.Context) error {
			var enableErr, startErr error
			if enabled {
				enableErr = serviceRun(ctx, "systemctl", "--user", "enable", legacyID)
			}
			if active {
				startErr = serviceRun(ctx, "systemctl", "--user", "start", legacyID)
			}
			return errors.Join(enableErr, startErr)
		}
		if err = serviceRun(ctx, "systemctl", "--user", "disable", "--now", legacyID); err != nil {
			cleanup, cancel := context.WithTimeout(context.WithoutCancel(ctx), 30*time.Second)
			defer cancel()
			return errors.Join(err, restore(cleanup))
		}
		stopNew = func(ctx context.Context) error {
			return serviceRun(ctx, "systemctl", "--user", "disable", "--now", id)
		}
	} else {
		active := test("launchctl", "print", domain+"/"+legacyID)
		if active {
			if err = serviceRun(ctx, "launchctl", "bootout", domain+"/"+legacyID); err != nil {
				return err
			}
		}
		restore = func(ctx context.Context) error {
			if active {
				return serviceRun(ctx, "launchctl", "bootstrap", domain, legacyPath)
			}
			return nil
		}
		stopNew = func(ctx context.Context) error {
			if exec.CommandContext(ctx, "launchctl", "print", domain+"/"+id).Run() == nil {
				return serviceRun(ctx, "launchctl", "bootout", domain+"/"+id)
			}
			return nil
		}
	}
	err = start()
	if err == nil {
		err = os.Remove(legacyPath)
		if err == nil || os.IsNotExist(err) {
			return nil
		}
	}
	// The caller may have cancelled the install. Finish restoring service state.
	cleanup, cancel := context.WithTimeout(context.WithoutCancel(ctx), 30*time.Second)
	defer cancel()
	if _, statErr := os.Lstat(path); !os.IsNotExist(statErr) {
		if stopErr := stopNew(cleanup); stopErr != nil {
			return errors.Join(err, stopErr)
		}
		err = errors.Join(err, os.Remove(path))
	}
	return errors.Join(err, restore(cleanup))
}
