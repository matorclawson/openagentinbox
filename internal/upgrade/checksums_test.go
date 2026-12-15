package upgrade

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"fmt"
	"io"
	"strings"
	"testing"
)

type badReader struct{}

func (badReader) Read([]byte) (int, error) { return 0, io.ErrUnexpectedEOF }

type shortWriter struct{}

func (shortWriter) Write(p []byte) (int, error) { return len(p) / 2, nil }

type badSeeker struct{ io.Reader }

func (badSeeker) Seek(int64, int) (int64, error) { return 0, io.ErrUnexpectedEOF }

func TestVerifyAsset(t *testing.T) {
	private := ed25519.NewKeyFromSeed(make([]byte, ed25519.SeedSize))
	public := private.Public().(ed25519.PublicKey)
	asset := []byte("release contents")
	digest := sha256.Sum256(asset)
	line := fmt.Sprintf("%x  release.tar\n", digest)
	otherKey := ed25519.NewKeyFromSeed(bytes.Repeat([]byte{1}, ed25519.SeedSize)).Public().(ed25519.PublicKey)
	for _, tc := range []struct {
		name, sums, assetName string
		key                   ed25519.PublicKey
		data                  io.Reader
		tamper, wantOK        bool
	}{
		{"valid", line, "release.tar", public, bytes.NewReader(asset), false, true},
		{"asset changed", line, "release.tar", public, strings.NewReader("different"), false, false},
		{"wrong key", line, "release.tar", otherKey, bytes.NewReader(asset), false, false},
		{"tampered signature", line, "release.tar", public, bytes.NewReader(asset), true, false},
		{"duplicate", line + line, "release.tar", public, bytes.NewReader(asset), false, false},
		{"missing", line, "other.tar", public, bytes.NewReader(asset), false, false},
		{"unsafe entry", line + fmt.Sprintf("%x  ../escape\n", digest), "release.tar", public, bytes.NewReader(asset), false, false},
		{"unsafe request", line, "../release.tar", public, bytes.NewReader(asset), false, false},
		{"missing newline", strings.TrimSuffix(line, "\n"), "release.tar", public, bytes.NewReader(asset), false, false},
		{"read failure", line, "release.tar", public, badReader{}, false, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			sums := []byte(tc.sums)
			sig := ed25519.Sign(private, sums)
			if tc.tamper {
				sig[0] ^= 1
			}
			err := VerifyAsset(tc.key, sums, sig, tc.assetName, tc.data, int64(len(asset)))
			if (err == nil) != tc.wantOK {
				t.Fatalf("VerifyAsset returned %v", err)
			}
		})
	}
	sig := ed25519.Sign(private, []byte(line))
	if err := VerifyAsset(public, []byte(line), sig, "release.tar", bytes.NewReader(asset), int64(len(asset)-1)); err == nil {
		t.Fatal("oversized asset accepted")
	}
	if err := VerifyAsset(public, []byte(line), sig, "release.tar", bytes.NewReader(asset), 0); err == nil {
		t.Fatal("zero size limit accepted")
	}
	// A checksum list cannot be altered after signing, even if the replacement
	// digest is correct for the attacker-supplied asset.
	changed := []byte("substituted contents")
	changedDigest := sha256.Sum256(changed)
	changedSums := []byte(fmt.Sprintf("%x  release.tar\n", changedDigest))
	if err := VerifyAsset(public, changedSums, sig, "release.tar", bytes.NewReader(changed), int64(len(changed))); err == nil {
		t.Fatal("modified checksum list accepted under old signature")
	}
}

func TestVerifyAssetToStagesVerifiedBytes(t *testing.T) {
	key := ed25519.NewKeyFromSeed(make([]byte, ed25519.SeedSize))
	public := key.Public().(ed25519.PublicKey)
	asset := []byte("verified contents")
	digest := sha256.Sum256(asset)
	sums := []byte(fmt.Sprintf("%x  release.tar\n", digest))
	sig := ed25519.Sign(key, sums)
	var staged bytes.Buffer
	if err := VerifyAssetTo(public, sums, sig, "release.tar", bytes.NewReader(asset), &staged, int64(len(asset))); err != nil || !bytes.Equal(staged.Bytes(), asset) {
		t.Fatalf("staging: %v, %q", err, staged.Bytes())
	}
	if err := VerifyAssetTo(public, sums, sig, "release.tar", bytes.NewReader(asset), shortWriter{}, int64(len(asset))); err == nil {
		t.Fatal("short staging write accepted")
	}
	staged.Reset()
	if err := VerifyAssetTo(public, sums, sig, "release.tar", strings.NewReader("untrusted"), &staged, int64(len(asset))); err == nil {
		t.Fatal("wrong bytes accepted")
	}
	// A failed check may have written untrusted bytes; callers must discard it.
	if staged.Len() == 0 {
		t.Fatal("expected failed staging to contain bytes")
	}
	staged.Reset()
	badSig := bytes.Clone(sig)
	badSig[0] ^= 1
	if err := VerifyAssetTo(public, sums, badSig, "release.tar", bytes.NewReader(asset), &staged, int64(len(asset))); err == nil || staged.Len() != 0 {
		t.Fatal("invalid signature must be refused before staging")
	}
	staged.Reset()
	limit := int64(len(asset) - 1)
	if err := VerifyAssetTo(public, sums, sig, "release.tar", bytes.NewReader(asset), &staged, limit); err == nil || int64(staged.Len()) != limit+1 {
		t.Fatalf("overflow probe: err=%v staged=%d", err, staged.Len())
	}
}

func TestVerifyStagedAssetReadback(t *testing.T) {
	key := ed25519.NewKeyFromSeed(make([]byte, ed25519.SeedSize))
	public := key.Public().(ed25519.PublicKey)
	asset := []byte("verified contents")
	digest := sha256.Sum256(asset)
	sums := []byte(fmt.Sprintf("%x  release.tar\n", digest))
	sig := ed25519.Sign(key, sums)
	staged := bytes.NewReader(asset)
	_, _ = staged.Seek(4, io.SeekStart)
	if err := VerifyStagedAsset(public, sums, sig, "release.tar", staged, int64(len(asset))); err != nil {
		t.Fatal(err)
	}
	if pos, _ := staged.Seek(0, io.SeekCurrent); pos != 0 {
		t.Fatalf("success did not rewind: %d", pos)
	}
	if err := VerifyStagedAsset(public, sums, sig, "release.tar", bytes.NewReader([]byte("corrupted")), int64(len(asset))); err == nil {
		t.Fatal("corrupted readback accepted")
	}
	if err := VerifyStagedAsset(public, sums, sig, "release.tar", badSeeker{bytes.NewReader(asset)}, int64(len(asset))); err == nil {
		t.Fatal("seek failure accepted")
	}
}
