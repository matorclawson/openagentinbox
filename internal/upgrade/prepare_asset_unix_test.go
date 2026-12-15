//go:build darwin || linux

package upgrade

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"testing"
)

func TestPrepareAsset(t *testing.T) {
	dir := t.TempDir()
	if err := os.Chmod(dir, 0700); err != nil {
		t.Fatal(err)
	}
	root, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	key := ed25519.NewKeyFromSeed(make([]byte, ed25519.SeedSize))
	asset := []byte("release bytes")
	digest := sha256.Sum256(asset)
	sums := []byte(fmt.Sprintf("%x  release.tar\n", digest))
	sig := ed25519.Sign(key, sums)
	name, err := NewStageName()
	if err != nil {
		t.Fatal(err)
	}
	file, err := PrepareAsset(root, name, uint32(os.Geteuid()), key.Public().(ed25519.PublicKey), sums, sig, "release.tar", bytes.NewReader(asset), int64(len(asset)))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	got, err := io.ReadAll(file)
	if err != nil || !bytes.Equal(got, asset) {
		t.Fatalf("prepared bytes: %q, %v", got, err)
	}
	if _, err := PrepareAsset(root, name, uint32(os.Geteuid()), key.Public().(ed25519.PublicKey), sums, sig, "release.tar", bytes.NewReader(asset), int64(len(asset))); err == nil {
		t.Fatal("existing stage reused")
	}

	failed, err := NewStageName()
	if err != nil {
		t.Fatal(err)
	}
	if _, err := PrepareAsset(root, failed, uint32(os.Geteuid()), key.Public().(ed25519.PublicKey), sums, sig, "release.tar", bytes.NewReader([]byte("wrong")), int64(len(asset))); err == nil {
		t.Fatal("wrong asset accepted")
	}
	if _, err := root.Stat(failed); err != nil {
		t.Fatalf("failed stage not retained for recovery: %v", err)
	}
}

func TestPreparedAssetPathReplacementAndMutation(t *testing.T) {
	dir := t.TempDir()
	if err := os.Chmod(dir, 0700); err != nil {
		t.Fatal(err)
	}
	root, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	key := ed25519.NewKeyFromSeed(make([]byte, ed25519.SeedSize))
	public := key.Public().(ed25519.PublicKey)
	asset := []byte("release bytes")
	digest := sha256.Sum256(asset)
	sums := []byte(fmt.Sprintf("%x  release.tar\n", digest))
	sig := ed25519.Sign(key, sums)
	name, err := NewStageName()
	if err != nil {
		t.Fatal(err)
	}
	file, err := PrepareAsset(root, name, uint32(os.Geteuid()), public, sums, sig, "release.tar", bytes.NewReader(asset), int64(len(asset)))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	if err := os.Rename(filepath.Join(dir, name), filepath.Join(dir, "moved")); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, name), []byte("replacement"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := VerifyStagedAsset(public, sums, sig, "release.tar", file, int64(len(asset))); err != nil {
		t.Fatalf("held descriptor changed after pathname replacement: %v", err)
	}
	if _, err := file.WriteAt([]byte("X"), 0); err != nil {
		t.Fatal(err)
	}
	if err := VerifyStagedAsset(public, sums, sig, "release.tar", file, int64(len(asset))); err == nil {
		t.Fatal("modified held file accepted")
	}
}
