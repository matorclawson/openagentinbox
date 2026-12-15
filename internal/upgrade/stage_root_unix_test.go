//go:build darwin || linux

package upgrade

import (
	"os"
	"testing"
)

func TestCheckStageRoot(t *testing.T) {
	dir := t.TempDir()
	if err := os.Chmod(dir, 0700); err != nil {
		t.Fatal(err)
	}
	root, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	uid := uint32(os.Geteuid())
	if err := CheckStageRoot(root, uid); err != nil {
		t.Fatalf("private root: %v", err)
	}
	if err := CheckStageRoot(root, uid+1); err == nil {
		t.Fatal("wrong owner accepted")
	}
	if err := os.Chmod(dir, 0755); err != nil {
		t.Fatal(err)
	}
	if err := CheckStageRoot(root, uid); err == nil {
		t.Fatal("shared root accepted")
	}
	if err := os.Chmod(dir, 0700|os.ModeSticky); err != nil {
		t.Fatal(err)
	}
	if err := CheckStageRoot(root, uid); err == nil {
		t.Fatal("special mode accepted")
	}
	if err := CheckStageRoot(nil, uid); err == nil {
		t.Fatal("nil root accepted")
	}
}
