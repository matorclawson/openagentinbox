//! The signed release manifest, `zeo.release-manifest/v1`. Nothing in a release is used before its
//! signature and digest are checked here.
use ring::{digest, signature};
use serde_json::{Map, Value};
use std::{fs, path::Path};

const SCHEMA: &str = "zeo.release-manifest/v1";
const PRODUCT: &str = "openagentinbox";
const PLATFORMS: [&str; 2] = ["linux-amd64", "linux-arm64"];
/// DER of an Ed25519 SubjectPublicKeyInfo, up to the 32 key bytes.
const SPKI: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

pub type Result<T> = std::result::Result<T, String>;

#[derive(Debug)]
pub struct Release {
    pub version: String,
    pub commit: String,
    pub released_at: String,
    pub platforms: Vec<String>,
}

fn base64(text: &str) -> Result<Vec<u8>> {
    let bad = || "not base64".to_string();
    let body = text.trim_end_matches('=');
    if !text.len().is_multiple_of(4) || text.len() - body.len() > 2 {
        return Err(bad());
    }
    let (mut out, mut bits, mut count) = (Vec::new(), 0u32, 0);
    for byte in body.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(bad()),
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    // Only the canonical spelling: the unused bits of the last character are zero.
    if bits & ((1 << count) - 1) != 0 {
        return Err(bad());
    }
    Ok(out)
}

/// The 32 key bytes of an Ed25519 public key in PEM.
pub fn public_key(pem: &str) -> Result<Vec<u8>> {
    let body: String = pem
        .trim()
        .strip_prefix("-----BEGIN PUBLIC KEY-----")
        .and_then(|rest| rest.strip_suffix("-----END PUBLIC KEY-----"))
        .ok_or("the key is not a PEM public key")?
        .split_whitespace()
        .collect();
    match base64(&body)?.strip_prefix(&SPKI) {
        Some(key) if key.len() == 32 => Ok(key.to_vec()),
        _ => Err("the key is not an Ed25519 public key".into()),
    }
}

fn signed(key: &[u8], bytes: &[u8], sig: &str, what: &str) -> Result<()> {
    signature::UnparsedPublicKey::new(&signature::ED25519, key)
        .verify(bytes, &base64(sig.trim())?)
        .map_err(|_| format!("{what}: the signature does not verify"))
}

fn members<'a>(value: &'a Value, names: &[&str], what: &str) -> Result<&'a Map<String, Value>> {
    value
        .as_object()
        .filter(|m| m.len() == names.len() && names.iter().all(|n| m.contains_key(*n)))
        .ok_or_else(|| format!("{what} does not have exactly: {}", names.join(", ")))
}

fn text<'a>(map: &'a Map<String, Value>, name: &str) -> Result<&'a str> {
    map[name]
        .as_str()
        .ok_or_else(|| format!("{name} is not text"))
}

fn hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Three dot-separated numbers: the version names files, so nothing else is allowed in it.
fn version(value: &str) -> bool {
    value.split('.').count() == 3
        && value
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn instant(value: &str) -> bool {
    value.len() == 20
        && value.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            10 => b == b'T',
            13 | 16 => b == b':',
            19 => b == b'Z',
            _ => b.is_ascii_digit(),
        })
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn read_text(path: &Path) -> Result<String> {
    String::from_utf8(read(path)?).map_err(|_| format!("{}: not text", path.display()))
}

/// Check the manifest in `dir`, then every artifact it lists. The manifest is parsed only after
/// its signature over the exact bytes verifies.
pub fn verify(dir: &Path, key: &[u8]) -> Result<Release> {
    let bytes = read(&dir.join("MANIFEST.json"))?;
    let sig = read_text(&dir.join("MANIFEST.json.sig"))?;
    signed(key, &bytes, &sig, "MANIFEST.json")?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| "the manifest is not JSON")?;
    let names = [
        "schema",
        "product",
        "version",
        "commit",
        "released_at",
        "artifacts",
    ];
    let m = members(&value, &names, "the manifest")?;
    if text(m, "schema")? != SCHEMA {
        return Err("unknown manifest version".into());
    }
    if text(m, "product")? != PRODUCT {
        return Err("the manifest is for another product".into());
    }
    let release = text(m, "version")?;
    let commit = text(m, "commit")?;
    let released_at = text(m, "released_at")?;
    if !version(release) || !hex(commit, 40) || !instant(released_at) {
        return Err("version, commit or released_at is not valid".into());
    }
    let artifacts = m["artifacts"]
        .as_object()
        .filter(|a| !a.is_empty())
        .ok_or("the manifest lists no artifact")?;
    let installer = format!("openagentinbox-install-{release}.sh");
    for (platform, entry) in artifacts {
        if !PLATFORMS.contains(&platform.as_str()) {
            return Err(format!("unknown platform: {platform}"));
        }
        let a = members(entry, &["file", "sha256", "sig_file"], platform)?;
        let sig_file = format!("{installer}.sig");
        if text(a, "file")? != installer || text(a, "sig_file")? != sig_file {
            return Err(format!(
                "{platform} does not name {installer} and its signature"
            ));
        }
        let expected = text(a, "sha256")?;
        let actual: String = digest::digest(&digest::SHA256, &read(&dir.join(&installer))?)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if !hex(expected, 64) || actual != expected {
            return Err(format!("{installer}: the SHA-256 does not match"));
        }
        let statement =
            format!("openagentinbox.release.1\n{installer}\n{release}\n{commit}\n{expected}\n");
        signed(
            key,
            statement.as_bytes(),
            &read_text(&dir.join(&sig_file))?,
            &installer,
        )?;
    }
    Ok(Release {
        version: release.into(),
        commit: commit.into(),
        released_at: released_at.into(),
        platforms: artifacts.keys().cloned().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::base64;

    #[test]
    fn base64_takes_only_the_canonical_spelling() {
        assert_eq!(base64("AA==").unwrap(), [0]);
        assert_eq!(base64("AAA=").unwrap(), [0, 0]);
        for other in ["AB==", "AAB=", "A===", "AA=A", "AA"] {
            assert!(base64(other).is_err(), "{other}");
        }
    }
}
