package upgrade

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/hex"
	"testing"
)

func TestManifestSignatureProfile(t *testing.T) {
	key := ed25519.NewKeyFromSeed(make([]byte, ed25519.SeedSize))
	public := key.Public().(ed25519.PublicKey)
	raw := []byte(`{"schema":"zeo.release-manifest/v1"}`)
	domain := []byte("zeo.release-manifest/v1\x00")
	message := append(bytes.Clone(domain), raw...)
	signature := ed25519.Sign(key, message)
	if !VerifyManifestSignature(public, raw, signature) {
		t.Fatal("valid signature refused")
	}
	changed := append(bytes.Clone(raw), ' ')
	if VerifyManifestSignature(public, changed, signature) {
		t.Fatal("changed bytes accepted")
	}
	if VerifyManifestSignature(public, message, signature) {
		t.Fatal("double prefix accepted")
	}
	prehash := sha256.Sum256(message)
	if VerifyManifestSignature(public, raw, ed25519.Sign(key, prehash[:])) {
		t.Fatal("prehash accepted")
	}
	if VerifyManifestSignature(public, raw, signature[:63]) || VerifyManifestSignature(public[:31], raw, signature) {
		t.Fatal("invalid lengths accepted")
	}
	if VerifyManifestSignature(public, nil, signature) || VerifyManifestSignature(public, make([]byte, 1<<20+1), signature) {
		t.Fatal("invalid size accepted")
	}
}

func TestManifestSignatureOpenSSLVector(t *testing.T) {
	// Shared Nonlinear candidate vector, generated independently with OpenSSL
	// 3.6.4 over the proposed domain and these exact raw manifest bytes.
	public, err := hex.DecodeString("3b6a27bcceb6a42d62a3a8d02a6f0d73653215771de243a63ac048a18b59da29")
	if err != nil {
		t.Fatal(err)
	}
	signature, err := hex.DecodeString("d608bca6852e2458a5ea6aee8a0438ed6cdf8183638d3b8e3e41b86d243e08b68fdd746a1400471573e7a747f8d97dc850e2fc71ccbddd9368b232783be9f403")
	if err != nil {
		t.Fatal(err)
	}
	raw := []byte(`{"schema":"zeo.release-manifest/v1"}`)
	if !VerifyManifestSignature(public, raw, signature) {
		t.Fatal("OpenSSL vector refused")
	}
	if VerifyManifestSignature(public, append(raw, ' '), signature) {
		t.Fatal("changed vector accepted")
	}
}

func TestManifestSignatureSizeBoundary(t *testing.T) {
	key := ed25519.NewKeyFromSeed(make([]byte, ed25519.SeedSize))
	public := key.Public().(ed25519.PublicKey)
	for _, size := range []int{0, 1 << 20, 1<<20 + 1} {
		raw := bytes.Repeat([]byte{'a'}, size)
		message := append([]byte("zeo.release-manifest/v1\x00"), raw...)
		sig := ed25519.Sign(key, message)
		if got, want := VerifyManifestSignature(public, raw, sig), size == 1<<20; got != want {
			t.Fatalf("size %d: got %v, want %v", size, got, want)
		}
	}
}
