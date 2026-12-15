package upgrade

import "crypto/ed25519"

// VerifyManifestSignature checks the proposed shared signature profile only.
// The caller must establish key trust and validate the authenticated manifest;
// this function does not authorize a release or an installation.
func VerifyManifestSignature(key ed25519.PublicKey, raw, signature []byte) bool {
	const domain = "zeo.release-manifest/v1\x00"
	if len(key) != ed25519.PublicKeySize || len(signature) != ed25519.SignatureSize || len(raw) == 0 || len(raw) > 1<<20 {
		return false
	}
	message := make([]byte, 0, len(domain)+len(raw))
	message = append(message, domain...)
	message = append(message, raw...)
	return ed25519.Verify(key, message, signature)
}
