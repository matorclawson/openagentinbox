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

func TestVerifyAssetFile(t *testing.T) {
	key := ed25519.NewKeyFromSeed(make([]byte, ed25519.SeedSize))
	public := key.Public().(ed25519.PublicKey)
	asset := []byte("release artifact")
	digest := sha256.Sum256(asset)
	sums := []byte(fmt.Sprintf("%x  release.tar\n", digest))
	sig := ed25519.Sign(key, sums)
	file, err := os.OpenFile(filepath.Join(t.TempDir(), "stage"), os.O_CREATE|os.O_EXCL|os.O_RDWR, 0600)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	if err := VerifyAssetFile(public, sums, sig, "release.tar", bytes.NewReader(asset), file, int64(len(asset))); err != nil {
		t.Fatal(err)
	}
	got, err := io.ReadAll(file)
	if err != nil || !bytes.Equal(got, asset) {
		t.Fatalf("readback: %q %v", got, err)
	}
	if err := VerifyAssetFile(public, sums, sig, "release.tar", bytes.NewReader(asset), file, int64(len(asset))); err == nil {
		t.Fatal("non-empty file accepted")
	}
}

func TestVerifyAssetFileRejectsSharedMode(t *testing.T) {
	key := ed25519.NewKeyFromSeed(make([]byte, ed25519.SeedSize))
	asset := []byte("x")
	digest := sha256.Sum256(asset)
	sums := []byte(fmt.Sprintf("%x  release.tar\n", digest))
	sig := ed25519.Sign(key, sums)
	file, err := os.OpenFile(filepath.Join(t.TempDir(), "stage"), os.O_CREATE|os.O_EXCL|os.O_RDWR, 0600)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	if err := file.Chmod(0644); err != nil {
		t.Fatal(err)
	}
	if err := VerifyAssetFile(key.Public().(ed25519.PublicKey), sums, sig, "release.tar", bytes.NewReader(asset), file, 1); err == nil {
		t.Fatal("shared file accepted")
	}
}

func TestVerifyAssetFileFailureLeavesUntrustedStage(t *testing.T) {
	key := ed25519.NewKeyFromSeed(make([]byte, ed25519.SeedSize))
	asset := []byte("expected")
	digest := sha256.Sum256(asset)
	sums := []byte(fmt.Sprintf("%x  release.tar\n", digest))
	file, err := os.OpenFile(filepath.Join(t.TempDir(), "stage"), os.O_CREATE|os.O_EXCL|os.O_RDWR, 0600)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	if err := VerifyAssetFile(key.Public().(ed25519.PublicKey), sums, ed25519.Sign(key, sums), "release.tar", bytes.NewReader([]byte("tampered")), file, int64(len(asset))); err == nil {
		t.Fatal("mismatched artifact accepted")
	}
	info, err := file.Stat()
	if err != nil || info.Size() == 0 {
		t.Fatalf("caller must discard failed stage: %v %v", info, err)
	}
}
