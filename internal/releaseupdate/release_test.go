package releaseupdate

import (
	"crypto/ed25519"
	"crypto/sha256"
	"crypto/x509"
	"encoding/hex"
	"encoding/json"
	"encoding/pem"
	"testing"

	"github.com/google/uuid"
)

func signedFixture(t *testing.T, archive []byte) (Staged, ed25519.PublicKey, []byte, []byte) {
	t.Helper()
	public, private, err := ed25519.GenerateKey(nil)
	if err != nil {
		t.Fatal(err)
	}
	checksum := sha256.Sum256(archive)
	stage := Staged{Schema: Schema, Attempt: uuid.NewString(), Version: "v0.15.0",
		SHA256: hex.EncodeToString(checksum[:]), Size: int64(len(archive))}
	manifest, err := json.Marshal(map[string]any{
		"product": "openagentinbox", "version": "0.15.0",
		"files": map[string]string{PackageName(stage.Version): stage.SHA256},
	})
	if err != nil {
		t.Fatal(err)
	}
	return stage, public, manifest, ed25519.Sign(private, manifest)
}

func TestVerifyManifestUsesInstalledKeyAndReleaseIdentity(t *testing.T) {
	stage, key, manifest, sig := signedFixture(t, []byte("example release"))
	der, err := x509.MarshalPKIXPublicKey(key)
	if err != nil {
		t.Fatal(err)
	}
	decoded, err := PublicKey(pem.EncodeToMemory(&pem.Block{Type: "PUBLIC KEY", Bytes: der}))
	if err != nil {
		t.Fatal(err)
	}
	if got, err := VerifiedDigest(decoded, stage, manifest, sig); err != nil || got != stage.SHA256 {
		t.Fatalf("verified digest %q, error %v", got, err)
	}
	_, otherKey, _, _ := signedFixture(t, []byte("example release"))
	if _, err := VerifiedDigest(otherKey, stage, manifest, sig); err == nil {
		t.Fatal("accepted a signature under a different trust root")
	}
	if _, err := VerifiedDigest(decoded, stage, append(append([]byte(nil), manifest...), '\n'), sig); err == nil {
		t.Fatal("accepted modified signed manifest bytes")
	}
	wrongVersion := stage
	wrongVersion.Version = "v0.16.0"
	if _, err := VerifiedDigest(decoded, wrongVersion, manifest, sig); err == nil {
		t.Fatal("accepted a signed manifest for another tag")
	}
	wrongDigest := stage
	wrongDigest.SHA256 = hex.EncodeToString(make([]byte, 32))
	if _, err := VerifiedDigest(decoded, wrongDigest, manifest, sig); err == nil {
		t.Fatal("accepted a daemon-provided digest different from the signed digest")
	}
}
