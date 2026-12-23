// Package releaseupdate defines the handoff between the inbox and the native updater.
package releaseupdate

import (
	"bytes"
	"crypto/ed25519"
	"crypto/x509"
	"encoding/json"
	"encoding/pem"
	"errors"
	"regexp"
	"strings"

	"github.com/google/uuid"
)

const (
	Schema        = "openagentinbox.staged-release/v1"
	Archive       = "release.tar.gz"
	Record        = "staged-release.json"
	Manifest      = "MANIFEST.json"
	Signature     = "MANIFEST.json.sig"
	MaxArchive    = 256 << 20
	MaxManifest   = 4 << 20
	SignatureSize = ed25519.SignatureSize
)

var Tag = regexp.MustCompile(`^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$`)
var digest = regexp.MustCompile(`^[0-9a-f]{64}$`)

type Staged struct {
	Schema  string `json:"schema"`
	Attempt string `json:"attempt"`
	Version string `json:"version"`
	SHA256  string `json:"sha256"`
	Size    int64  `json:"size"`
}

func (s Staged) Valid() bool {
	return s.Schema == Schema && uuid.Validate(s.Attempt) == nil && len(s.Version) <= 64 &&
		Tag.MatchString(s.Version) && digest.MatchString(s.SHA256) && s.Size > 0 && s.Size <= MaxArchive
}

func PackageName(tag string) string {
	return "openagentinbox-" + strings.TrimPrefix(tag, "v") + "-release.tar.gz"
}

func Newer(tag, current string) bool {
	if len(tag) > 64 || !Tag.MatchString(tag) || !Tag.MatchString("v"+current) {
		return false
	}
	installed := strings.Split(current, ".")
	for i, part := range strings.Split(tag[1:], ".") {
		if len(part) != len(installed[i]) {
			return len(part) > len(installed[i])
		}
		if part != installed[i] {
			return part > installed[i]
		}
	}
	return false
}

func PublicKey(data []byte) (ed25519.PublicKey, error) {
	data = bytes.TrimSpace(data)
	if len(data) > 4096 || !bytes.HasPrefix(data, []byte("-----BEGIN PUBLIC KEY-----")) {
		return nil, errors.New("expected one Ed25519 public key in PEM format")
	}
	block, rest := pem.Decode(data)
	if block == nil || block.Type != "PUBLIC KEY" || len(bytes.TrimSpace(rest)) != 0 {
		return nil, errors.New("expected one Ed25519 public key in PEM format")
	}
	parsed, err := x509.ParsePKIXPublicKey(block.Bytes)
	if err != nil {
		return nil, err
	}
	key, ok := parsed.(ed25519.PublicKey)
	if !ok {
		return nil, errors.New("release verification requires an Ed25519 public key")
	}
	return key, nil
}

func VerifiedDigest(key ed25519.PublicKey, staged Staged, manifest, signature []byte) (string, error) {
	if !ed25519.Verify(key, manifest, signature) {
		return "", errors.New("invalid release manifest signature")
	}
	var release struct {
		Product string            `json:"product"`
		Version string            `json:"version"`
		Files   map[string]string `json:"files"`
	}
	if err := json.Unmarshal(manifest, &release); err != nil ||
		release.Product != "openagentinbox" || "v"+release.Version != staged.Version {
		return "", errors.New("signed manifest does not identify the staged OpenAgentInbox release")
	}
	expected := release.Files[PackageName(staged.Version)]
	if !digest.MatchString(expected) || expected != staged.SHA256 {
		return "", errors.New("staged package digest does not match the signed manifest")
	}
	return expected, nil
}
