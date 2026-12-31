//! Artifact inspection only. Deployment authority belongs to Nonlinear.
mod manifest;
pub use manifest::{compare_versions, verify_release, version};
pub fn root() -> bool {
    unsafe { libc::geteuid() == 0 }
}
pub fn identity_signature(key: &[u8], body: &[u8], signature: &[u8]) -> bool {
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
        .verify(body, signature)
        .is_ok()
}
