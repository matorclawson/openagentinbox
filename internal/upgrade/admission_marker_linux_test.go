//go:build linux

package upgrade

import (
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
	if err := MarkAdmissionPossible(root); err == nil {
		t.Fatal("unwritable directory accepted")
	}
	if _, err := os.Lstat(filepath.Join(dir, admissionMarkerName)); !os.IsNotExist(err) {
		t.Fatalf("unexpected marker: %v", err)
	}
}
