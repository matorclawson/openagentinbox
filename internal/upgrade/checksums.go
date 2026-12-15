// Package upgrade contains building blocks for a future signed release helper.
package upgrade

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"errors"
	"io"
)

var errInvalid = errors.New("invalid signed checksums or asset")

// VerifyAsset verifies raw Ed25519 signature over exact SHA256SUMS bytes and
// compares one size-bounded asset. The caller must separately pin a trusted
// key, bound read time, bind release identity and preserve the verified bytes.
func VerifyAsset(key ed25519.PublicKey, sums, signature []byte, name string, asset io.Reader, maxBytes int64) error {
	if len(key) != ed25519.PublicKeySize || len(signature) != ed25519.SignatureSize || len(sums) == 0 || len(sums) > 1<<20 || !safeName(name) || asset == nil || maxBytes < 1 || maxBytes > 4<<30 {
		return errInvalid
	}
	if !ed25519.Verify(key, sums, signature) || sums[len(sums)-1] != '\n' {
		return errInvalid
	}
	seen := map[string]bool{}
	var expected []byte
	for _, line := range bytes.Split(sums[:len(sums)-1], []byte{'\n'}) {
		if len(line) < 67 || line[64] != ' ' || line[65] != ' ' {
			return errInvalid
		}
		filename := string(line[66:])
		if !safeName(filename) || seen[filename] {
			return errInvalid
		}
		seen[filename] = true
		digest, err := hex.DecodeString(string(line[:64]))
		if err != nil || len(digest) != sha256.Size || !bytes.Equal([]byte(hex.EncodeToString(digest)), line[:64]) {
			return errInvalid
		}
		if filename == name {
			expected = digest
		}
	}
	if expected == nil {
		return errInvalid
	}
	h := sha256.New()
	if n, err := io.Copy(h, io.LimitReader(asset, maxBytes+1)); err != nil || n > maxBytes || subtle.ConstantTimeCompare(expected, h.Sum(nil)) != 1 {
		return errInvalid
	}
	return nil
}

func safeName(s string) bool {
	if len(s) == 0 || len(s) > 255 || s == "." || s == ".." {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if !(c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '.' || c == '_' || c == '-') {
			return false
		}
	}
	return true
}
