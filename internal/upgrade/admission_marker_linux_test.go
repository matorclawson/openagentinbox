//go:build linux

package upgrade

import (
	"context"
	"errors"
	"io/fs"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"syscall"
	"testing"
	"time"
)

// RLIMIT_FSIZE makes the kernel write a real prefix before refusing the rest.
// Use a subprocess so the limit and signal disposition cannot affect other tests.
func TestMarkerRealPartialWrite(t *testing.T) {
	if os.Getenv("OAI_PARTIAL_CHILD") == "1" {
		dir := os.Getenv("OAI_PARTIAL_DIR")
		signal.Ignore(syscall.SIGXFSZ)
		if err := syscall.Setrlimit(syscall.RLIMIT_FSIZE, &syscall.Rlimit{Cur: 5, Max: 5}); err != nil {
			t.Fatal(err)
		}
		root, err := os.OpenRoot(dir)
		if err != nil {
			t.Fatal(err)
		}
		defer root.Close()
		if err := MarkAdmissionPossible(root); !errors.Is(err, syscall.EFBIG) {
			t.Fatalf("expected EFBIG after partial write, got %v", err)
		}
		body, err := os.ReadFile(filepath.Join(dir, admissionMarkerName))
		if err != nil || string(body) != "admis" {
			t.Fatalf("partial marker = %q, %v", body, err)
		}
		if err := MarkAdmissionPossible(root); !errors.Is(err, fs.ErrExist) {
			t.Fatalf("expected existing marker refusal, got %v", err)
		}
		body, err = os.ReadFile(filepath.Join(dir, admissionMarkerName))
		if err != nil || string(body) != "admis" {
			t.Fatalf("marker after retry = %q, %v", body, err)
		}
		return
	}
	dir := t.TempDir()
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, os.Args[0], "-test.run=^TestMarkerRealPartialWrite$")
	// Bound pipe draining if a descendant inherits stdout or stderr. This does
	// not terminate descendants or provide containment after the parent dies.
	cmd.WaitDelay = 5 * time.Second
	cmd.Env = append(os.Environ(), "OAI_PARTIAL_CHILD=1", "OAI_PARTIAL_DIR="+dir)
	if out, err := cmd.CombinedOutput(); err != nil {
		if ctx.Err() != nil {
			t.Fatalf("partial-write child timed out: %v\n%s", ctx.Err(), out)
		}
		t.Fatalf("partial-write child: %v\n%s", err, out)
	}
}

func TestMarkerRefusesUnwritableAttemptDirectory(t *testing.T) {
	if os.Geteuid() == 0 {
		t.Skip("root bypasses directory permissions")
	}
	dir := t.TempDir()
	root, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	if err := os.Chmod(dir, 0500); err != nil {
		t.Fatal(err)
	}
	defer os.Chmod(dir, 0700)
	if err := MarkAdmissionPossible(root); !errors.Is(err, fs.ErrPermission) {
		t.Fatalf("expected permission error, got %v", err)
	}
	if _, err := os.Lstat(filepath.Join(dir, admissionMarkerName)); !os.IsNotExist(err) {
		t.Fatalf("unexpected marker: %v", err)
	}
}

// Run only under a syscall fault injector targeting a marker fsync.
func TestMarkerInjectedSyncFailureRetainsMarker(t *testing.T) {
	if os.Getenv("OAI_MARKER_SYNC_FAULT") != "1" {
		t.Skip("requires external fsync fault injection")
	}
	dir := t.TempDir()
	root, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	err = MarkAdmissionPossible(root)
	if !errors.Is(err, syscall.EIO) {
		t.Fatalf("expected injected EIO, got %v", err)
	}
	body, err := os.ReadFile(filepath.Join(dir, admissionMarkerName))
	if err != nil || string(body) != "admission-possible-v1\n" {
		t.Fatalf("uncertain marker = %q, %v", body, err)
	}
	if err := MarkAdmissionPossible(root); err == nil {
		t.Fatal("uncertain marker was reused")
	}
}

// Run only under a syscall injector targeting writes to the supplied directory.
func TestMarkerInjectedWriteFailureRetainsMarker(t *testing.T) {
	dir := os.Getenv("OAI_MARKER_WRITE_DIR")
	if dir == "" {
		t.Skip("requires external write fault injection")
	}
	root, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	err = MarkAdmissionPossible(root)
	if !errors.Is(err, syscall.ENOSPC) {
		t.Fatalf("expected injected ENOSPC, got %v", err)
	}
	body, err := os.ReadFile(filepath.Join(dir, admissionMarkerName))
	if err != nil || len(body) != 0 {
		t.Fatalf("uncertain marker = %q, %v", body, err)
	}
	if err := MarkAdmissionPossible(root); err == nil {
		t.Fatal("uncertain marker was reused")
	}
}

// The injector reports a short successful write without writing bytes.
func TestMarkerInjectedShortWriteRetainsMarker(t *testing.T) {
	dir := os.Getenv("OAI_MARKER_SHORT_DIR")
	if dir == "" {
		t.Skip("requires external short-write injection")
	}
	root, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	err = MarkAdmissionPossible(root)
	if !errors.Is(err, errMarkerReadback) {
		t.Fatalf("expected marker readback mismatch, got %v", err)
	}
	info, err := os.Stat(filepath.Join(dir, admissionMarkerName))
	if err != nil || info.Size() != 17 {
		t.Fatalf("unexpected marker: %v %v", info, err)
	}
	if err := MarkAdmissionPossible(root); err == nil {
		t.Fatal("uncertain marker was reused")
	}
}
