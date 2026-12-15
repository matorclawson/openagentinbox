//go:build darwin || linux

package upgrade

import (
	"crypto/ed25519"
	"io"
	"os"
)

// PrepareAsset creates and verifies a private staged file, returning its open
// descriptor rewound on success. Before calling, the helper must durably bind
// name and root identity to the authorized attempt, establish trusted ancestors
// and authorized expectedUID, exclude same-UID writers, and bound read time.
// On any failure after creation, the file is closed but deliberately retained;
// recovery must inspect and remove only the attempt-owned object. The caller
// must preserve the verified descriptor and exclude mutation through extraction.
// This function does not authorize, publish or install a release.
func PrepareAsset(root *os.Root, name string, expectedUID uint32, key ed25519.PublicKey, sums, signature []byte, assetName string, source io.Reader, maxBytes int64) (*os.File, error) {
	if err := CheckStageRoot(root, expectedUID); err != nil {
		return nil, err
	}
	file, err := CreateStage(root, name)
	if err != nil {
		return nil, err
	}
	ok := false
	defer func() {
		if !ok {
			_ = file.Close()
		}
	}()
	dir, err := root.Open(".")
	if err != nil {
		return nil, errInvalid
	}
	err = dir.Sync()
	closeErr := dir.Close()
	if err != nil || closeErr != nil {
		return nil, errInvalid
	}
	if err := VerifyAssetFile(key, sums, signature, assetName, source, file, maxBytes); err != nil {
		return nil, err
	}
	ok = true
	return file, nil
}
