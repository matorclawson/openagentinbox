package upgrade

import (
	"crypto/ed25519"
	"io"
	"os"
)

// VerifyAssetFile stages and rereads an asset using the same file descriptor.
// The caller must create the file exclusively in a trusted private directory,
// prevent all concurrent writers, bound read time, discard the file on error,
// and preserve the descriptor and identity through use. It must also durably
// record or clean up incomplete attempts after crashes. This primitive does
// not establish directory trust, key trust, release identity or installation.
func VerifyAssetFile(key ed25519.PublicKey, sums, signature []byte, name string, source io.Reader, file *os.File, maxBytes int64) error {
	if file == nil {
		return errInvalid
	}
	info, err := file.Stat()
	if err != nil || !info.Mode().IsRegular() || info.Mode().Perm()&0077 != 0 || info.Size() != 0 {
		return errInvalid
	}
	if _, err := file.Seek(0, io.SeekStart); err != nil {
		return errInvalid
	}
	if err := VerifyAssetTo(key, sums, signature, name, source, file, maxBytes); err != nil {
		return err
	}
	if err := file.Sync(); err != nil {
		return errInvalid
	}
	return VerifyStagedAsset(key, sums, signature, name, file, maxBytes)
}
