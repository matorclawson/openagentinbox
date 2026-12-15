package upgrade

import (
	"os"
	"path/filepath"
	"testing"
)

func TestCreateStageExclusive(t *testing.T) {
	dir := t.TempDir()
	root, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	name, err := NewStageName()
	if err != nil {
		t.Fatal(err)
	}
	f, err := CreateStage(root, name)
	if err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(filepath.Join(dir, name))
	if err != nil || !info.Mode().IsRegular() || info.Mode().Perm()&0077 != 0 || info.Size() != 0 {
		t.Fatalf("stage: %v %v", info, err)
	}
	if f, err := CreateStage(root, name); err == nil {
		f.Close()
		t.Fatal("existing file overwritten")
	}
	for _, bad := range []string{"../escape", "stage-../../escape", "stage-0000000000000000000000000000000g"} {
		if f, err := CreateStage(root, bad); err == nil {
			f.Close()
			t.Fatalf("invalid name accepted: %q", bad)
		}
	}
	if err := os.Symlink("target", filepath.Join(dir, "stage-00000000000000000000000000000000")); err != nil {
		t.Fatal(err)
	}
	if f, err := CreateStage(root, "stage-00000000000000000000000000000000"); err == nil {
		f.Close()
		t.Fatal("existing symlink accepted")
	}
	if _, err := os.Stat(filepath.Join(dir, "target")); !os.IsNotExist(err) {
		t.Fatalf("symlink target created: %v", err)
	}
}
