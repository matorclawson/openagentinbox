package upgrade

import (
	"crypto/rand"
	"encoding/hex"
	"os"
	"strings"
)

// NewStageName supplies a random private staging name. A future helper must
// bind it durably to an attempt before creating the corresponding file.
func NewStageName() (string, error) {
	var b [16]byte
	if _, err := rand.Read(b[:]); err != nil {
		return "", err
	}
	return "stage-" + hex.EncodeToString(b[:]), nil
}

// CreateStage exclusively creates an empty file relative to an already-open
// staging root. The caller must establish that the root and its ancestors are
// trusted, private and protected against concurrent mutation; persist the
// attempt/name binding before calling; sync directory metadata; and reconcile
// or safely clean up the name after failure or crash. A successful return alone
// does not establish durable ownership, key trust, or authorization.
func CreateStage(root *os.Root, name string) (*os.File, error) {
	if root == nil || !strings.HasPrefix(name, "stage-") || len(name) != len("stage-")+32 {
		return nil, errInvalid
	}
	for _, c := range name[len("stage-"):] {
		if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f') {
			return nil, errInvalid
		}
	}
	return root.OpenFile(name, os.O_CREATE|os.O_EXCL|os.O_RDWR, 0600)
}
