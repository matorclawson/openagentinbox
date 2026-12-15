package upgrade

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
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
