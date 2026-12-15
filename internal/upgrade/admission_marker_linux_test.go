//go:build linux

package upgrade

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"syscall"
	"testing"
)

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
