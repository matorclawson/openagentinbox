//go:build linux

package upgrade

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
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
