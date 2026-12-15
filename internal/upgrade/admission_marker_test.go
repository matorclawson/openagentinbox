package upgrade

import (
	"os"
	"path/filepath"
	"testing"
)

func TestMarkAdmissionPossibleIsExclusive(t *testing.T) {
	dir := t.TempDir()
	root, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	if err := MarkAdmissionPossible(root); err != nil {
		t.Fatal(err)
	}
	body, err := os.ReadFile(filepath.Join(dir, admissionMarkerName))
	if err != nil || string(body) != "admission-possible-v1\n" {
		t.Fatalf("marker = %q, %v", body, err)
	}
	if err := MarkAdmissionPossible(root); err == nil {
		t.Fatal("duplicate accepted")
	}
}

func TestMarkAdmissionPossibleRefusesSymlinkAndClosedRoot(t *testing.T) {
	dir := t.TempDir()
	root, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("missing", filepath.Join(dir, admissionMarkerName)); err != nil {
		t.Fatal(err)
	}
	if err := MarkAdmissionPossible(root); err == nil {
		t.Fatal("symlink accepted")
	}
	if err := root.Close(); err != nil {
		t.Fatal(err)
	}
	if err := MarkAdmissionPossible(root); err == nil {
		t.Fatal("closed root accepted")
	}
}
