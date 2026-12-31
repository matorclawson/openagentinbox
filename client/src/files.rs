//! Profiles and the small files beside them. A replaced file is always replaced whole.

use crate::{json, text, Result};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

#[derive(Clone, PartialEq, Default)]
pub struct Profile {
    pub origin: String,
    pub name: String,
    pub token: String,
    /// Where `read --peek` and `export` go, if not to `origin`: a read-only service on the same host.
    pub read_origin: String,
}

impl Profile {
    fn encode(&self) -> String {
        let mut fields = vec![
            ("origin", json::quote(&self.origin)),
            ("name", json::quote(&self.name)),
            ("token", json::quote(&self.token)),
        ];
        // A profile rewritten under another name keeps where it reads.
        if !self.read_origin.is_empty() {
            fields.push(("read_origin", json::quote(&self.read_origin)));
        }
        json::object(&fields) + "\n"
    }
}

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0; N];
    getrandom::fill(&mut b).map_err(|e| format!("random source: {e}"))?;
    Ok(b)
}

pub fn private_dir(dir: &Path) -> Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    Ok(())
}

pub fn parent(path: &Path) -> PathBuf {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// A new private file beside the one it will become, removed again unless it was moved.
pub struct Temporary {
    pub path: PathBuf,
}

impl Temporary {
    pub fn write(
        dir: &crate::paths::CanonicalPath,
        prefix: &str,
        content: &[u8],
        sync: bool,
    ) -> Result<Self> {
        loop {
            let path = dir
                .path()
                .join(format!("{prefix}{}", u64::from_le_bytes(random()?)));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
            {
                Ok(mut f) => {
                    let made = Temporary { path };
                    f.write_all(content)?;
                    if sync {
                        f.sync_all()?;
                    }
                    return Ok(made);
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// The profile at `path`, or None if there is no file.
pub fn find_profile(path: &Path) -> Result<Option<Profile>> {
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("open {}: {e}", path.display()).into()),
    };
    if f.metadata()?.permissions().mode() & 0o077 != 0 {
        return Err("profile must be private (chmod 600)".into());
    }
    let mut raw = Vec::new();
    f.take(1 << 20).read_to_end(&mut raw)?;
    // The first document counts; anything after it is not read.
    let end = json::value_end(&raw, 0).ok_or("invalid profile")?;
    let members = json::members(&raw[..end]).ok_or("invalid profile")?;
    let field = |name| json::string_field(&members, name).ok_or("invalid profile");
    let p = Profile {
        origin: field("origin")?,
        name: field("name")?,
        token: field("token")?,
        read_origin: field("read_origin")?,
    };
    if !text::valid_origin(&p.origin) || !text::safe_name(&p.name) || p.token.len() != 43 {
        return Err("invalid profile".into());
    }
    Ok(Some(p))
}

pub fn read_profile(path: &Path) -> Result<Profile> {
    find_profile(path)?
        .ok_or_else(|| format!("open {}: no such file or directory", path.display()).into())
}

/// The profile for this inbox, made with a new private key if there is none.
pub fn ensure(target: &crate::paths::CanonicalPath, origin: &str, name: &str) -> Result<Profile> {
    let path = target.path();
    if !text::valid_origin(origin) || !text::safe_name(name) {
        return Err("supply an HTTPS origin (or loopback HTTP) and valid inbox name".into());
    }
    let p = match find_profile(path)? {
        Some(p) => p,
        None => {
            let dir = parent(path);
            private_dir(&dir)?;
            use base64::Engine;
            let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random::<32>()?);
            let new = Profile {
                origin: origin.into(),
                name: name.into(),
                token,
                read_origin: String::new(),
            };
            // A signal waits here until the private file is linked or removed again.
            let _held = crate::COMMIT.lock().map_err(|_| "lock poisoned")?;
            let made = Temporary::write(
                &crate::paths::writable(&dir)?,
                ".profile-",
                new.encode().as_bytes(),
                true,
            )?;
            // A link never replaces a profile that appeared meanwhile.
            match fs::hard_link(&made.path, path) {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
                _ => read_profile(path)?,
            }
        }
    };
    if p.origin != origin || p.name != name {
        return Err("profile belongs to a different inbox; set OPENAGENTINBOX_PROFILE".into());
    }
    Ok(p)
}

/// Installs a verified profile without replacing a different one.
pub fn install_profile(target: &crate::paths::CanonicalPath, p: &Profile) -> Result<()> {
    let path = target.path();
    if matches!(find_profile(path), Ok(Some(existing)) if existing == *p) {
        return Ok(());
    }
    let dir = parent(path);
    private_dir(&dir)?;
    let _held = crate::COMMIT.lock().map_err(|_| "lock poisoned")?;
    let made = Temporary::write(
        &crate::paths::writable(&dir)?,
        ".bind-",
        p.encode().as_bytes(),
        true,
    )?;
    fs::hard_link(&made.path, path)
        .map_err(|e| format!("cannot install profile at {}: {e}", path.display()))?;
    Ok(())
}
