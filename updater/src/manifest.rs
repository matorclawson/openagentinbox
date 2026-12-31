//! The signed release manifest, `zeo.release-manifest/v1`. Nothing in a release is used before its
//! signature and digest are checked here.
use ring::{digest, signature};
use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::{fmt, fs, io::Read, os::unix::fs::OpenOptionsExt, path::Path};

const SCHEMA: &str = "zeo.release-manifest/v1";
const PRODUCT: &str = "openagentinbox";
const PLATFORMS: [&str; 4] = ["linux-amd64", "linux-arm64", "darwin-amd64", "darwin-arm64"];
/// DER of an Ed25519 SubjectPublicKeyInfo, up to the 32 key bytes.
const SPKI: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

/// Far above what a release holds; a larger file is not one.
const MANIFEST_LIMIT: u64 = 64 * 1024;
const SIGNATURE_LIMIT: u64 = 1024;
const TARBALL_LIMIT: u64 = 512 * 1024 * 1024;

pub type Result<T> = std::result::Result<T, String>;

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

/// Release identifiers exclude build metadata to keep a unique artifact per precedence.
fn release_version(value: &str) -> Option<semver::Version> {
    if value.len() > 48 || value.contains('+') {
        return None;
    }
    semver::Version::parse(value).ok()
}
pub fn version(value: &str) -> bool {
    release_version(value).is_some()
}
pub fn compare_versions(left: &str, right: &str) -> Option<std::cmp::Ordering> {
    Some(release_version(left)?.cmp(&release_version(right)?))
}
#[test]
fn release_precedence() {
    use std::cmp::Ordering::Less;
    for pair in [
        "0.17.0-alpha.8",
        "0.17.0-alpha.9",
        "0.17.0-alpha.10",
        "0.17.0",
    ]
    .windows(2)
    {
        assert_eq!(compare_versions(pair[0], pair[1]), Some(Less));
    }
    for bad in [
        "01.2.3",
        "1.0.0-01",
        "1.0.0-",
        "1.0.0-../abc",
        "1.0.0+build",
        "1.2",
    ] {
        assert!(!version(bad))
    }
}

/// A regular file, not a link to one, opened for reading. The open follows no link and does not wait
/// on a pipe, and the type is that of what was opened, so nothing can be swapped in between.
pub fn open(path: &Path) -> Result<fs::File> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    let irregular = || format!("{}: not a regular file", path.display());
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| match e.raw_os_error() {
            Some(libc::ELOOP) => irregular(),
            _ => fail(e),
        })?;
    if !file.metadata().map_err(fail)?.is_file() {
        return Err(irregular());
    }
    Ok(file)
}

/// Hand every chunk of the file to `take`, refusing it once it passes `limit` bytes.
fn each_chunk(path: &Path, limit: u64, mut take: impl FnMut(&[u8])) -> Result<()> {
    let mut file = open(path)?.take(limit + 1);
    let (mut chunk, mut total) = ([0u8; 8192], 0u64);
    loop {
        let n = file
            .read(&mut chunk)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if n == 0 {
            return Ok(());
        }
        total += n as u64;
        if total > limit {
            return Err(format!("{}: larger than {limit} bytes", path.display()));
        }
        take(&chunk[..n]);
    }
}

fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    each_chunk(path, limit, |chunk| out.extend_from_slice(chunk))?;
    Ok(out)
}

pub fn read_text(path: &Path) -> Result<String> {
    String::from_utf8(read(path, SIGNATURE_LIMIT)?)
        .map_err(|_| format!("{}: not text", path.display()))
}

pub fn sha256(path: &Path) -> Result<String> {
    let mut hash = digest::Context::new(&digest::SHA256);
    each_chunk(path, TARBALL_LIMIT, |chunk| hash.update(chunk))?;
    Ok(hash
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// JSON with every object's member names distinct: a plain `Value` keeps the last of two.
struct Unique(Value);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        d.deserialize_any(UniqueVisitor)
    }
}

struct UniqueVisitor;

impl<'de> Visitor<'de> for UniqueVisitor {
    type Value = Unique;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON without duplicate members")
    }
    fn visit_unit<E>(self) -> std::result::Result<Unique, E> {
        Ok(Unique(Value::Null))
    }
    fn visit_bool<E>(self, v: bool) -> std::result::Result<Unique, E> {
        Ok(Unique(v.into()))
    }
    fn visit_i64<E>(self, v: i64) -> std::result::Result<Unique, E> {
        Ok(Unique(v.into()))
    }
    fn visit_u64<E>(self, v: u64) -> std::result::Result<Unique, E> {
        Ok(Unique(v.into()))
    }
    fn visit_f64<E>(self, v: f64) -> std::result::Result<Unique, E> {
        Ok(Unique(v.into()))
    }
    fn visit_str<E>(self, v: &str) -> std::result::Result<Unique, E> {
        Ok(Unique(v.into()))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Unique, A::Error> {
        let mut out = Vec::new();
        while let Some(Unique(v)) = seq.next_element()? {
            out.push(v);
        }
        Ok(Unique(Value::Array(out)))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Unique, A::Error> {
        let mut out = Map::new();
        while let Some((name, Unique(v))) = map.next_entry::<String, Unique>()? {
            if out.insert(name, v).is_some() {
                return Err(A::Error::custom("duplicate member"));
            }
        }
        Ok(Unique(Value::Object(out)))
    }
}

pub fn verify_release(dir: &Path) -> Result<Value> {
    use std::os::unix::fs::MetadataExt;
    let trust = Path::new("/etc/ac.zeo/trust/release-trust.pub");
    let mut descriptor = open(trust)?;
    let m = descriptor
        .metadata()
        .map_err(|_| "release trust key unavailable")?;
    if !m.is_file() || m.uid() != 0 || m.mode() & 0o022 != 0 {
        return Err("unsafe trust key ownership or permissions".into());
    }
    let mut pem = String::new();
    descriptor
        .by_ref()
        .take(SIGNATURE_LIMIT + 1)
        .read_to_string(&mut pem)
        .map_err(|_| "cannot read trust key")?;
    if pem.len() as u64 > SIGNATURE_LIMIT {
        return Err("trust key too large".into());
    }
    inspect(dir, &public_key(&pem)?)
}
fn inspect(dir: &Path, key: &[u8]) -> Result<Value> {
    let raw = read(&dir.join("MANIFEST.json"), MANIFEST_LIMIT)?;
    signed(
        key,
        &raw,
        &read_text(&dir.join("MANIFEST.json.sig"))?,
        "MANIFEST.json",
    )?;
    let Unique(v) = serde_json::from_slice(&raw).map_err(|_| "invalid or ambiguous manifest")?;
    let m = members(
        &v,
        &["schema", "product", "version", "artifacts"],
        "manifest",
    )?;
    let ver = text(m, "version")?;
    if text(m, "schema")? != SCHEMA
        || text(m, "product")? != PRODUCT
        || !version(ver)
        || ver.len() > 48
    {
        return Err("unexpected schema, product or version".into());
    }
    let artifacts = m["artifacts"]
        .as_object()
        .filter(|a| !a.is_empty())
        .ok_or("missing artifacts")?;
    let mut expected = std::collections::BTreeSet::from([
        "MANIFEST.json".to_string(),
        "MANIFEST.json.sig".to_string(),
    ]);
    for (platform, entry) in artifacts {
        if !PLATFORMS.contains(&platform.as_str()) {
            return Err("unsupported target".into());
        }
        let entry = members(entry, &["file", "sha256"], "tarball")?;
        let file = format!("{PRODUCT}-{ver}-{platform}.tar.gz");
        let hash = text(entry, "sha256")?;
        if text(entry, "file")? != file || !hex(hash, 64) || sha256(&dir.join(&file))? != hash {
            return Err(format!("invalid artifact for {platform}"));
        }
        expected.insert(file);
    }
    for file in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let name = file
            .map_err(|e| e.to_string())?
            .file_name()
            .into_string()
            .map_err(|_| "invalid filename")?;
        if !expected.remove(&name) {
            return Err("unlisted artifact".into());
        }
    }
    if !expected.is_empty() {
        return Err("missing artifact".into());
    }
    Ok(
        serde_json::json!({"product":PRODUCT,"version":ver,"verifiedArtifacts":artifacts,"activation":false}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    #[test]
    fn signed_bundle_rejects_tamper_and_extras() {
        let d = std::env::temp_dir().join(format!("release-{}", std::process::id()));
        fs::create_dir(&d).unwrap();
        let pair = Ed25519KeyPair::from_seed_unchecked(&[42; 32]).unwrap();
        let name = "openagentinbox-0.17.0-alpha.9-linux-amd64.tar.gz";
        let file = d.join(name);
        fs::write(&file, b"fixture").unwrap();
        let raw=serde_json::to_vec(&serde_json::json!({"schema":SCHEMA,"product":PRODUCT,"version":"0.17.0-alpha.9","artifacts":{"linux-amd64":{"file":name,"sha256":sha256(&file).unwrap()}}})).unwrap();
        fs::write(d.join("MANIFEST.json"), &raw).unwrap();
        let sig = pair.sign(&raw);
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut encoded = vec![];
        for c in sig.as_ref().chunks(3) {
            let n = (u32::from(c[0]) << 16)
                | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
                | u32::from(*c.get(2).unwrap_or(&0));
            for i in 0..4 {
                encoded.push(if i > c.len() {
                    b'='
                } else {
                    alphabet[((n >> (18 - 6 * i)) & 63) as usize]
                })
            }
        }
        fs::write(d.join("MANIFEST.json.sig"), encoded).unwrap();
        let check = || inspect(&d, pair.public_key().as_ref());
        check().unwrap();
        assert!(inspect(&d, &[1; 32]).is_err());
        fs::write(d.join("helper"), b"x").unwrap();
        assert!(check().is_err());
        fs::remove_file(d.join("helper")).unwrap();
        fs::write(file, b"altered").unwrap();
        assert!(check().is_err());
        fs::remove_dir_all(d).unwrap();
    }
}
