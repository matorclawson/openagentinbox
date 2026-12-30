//! This source candidate has no deployment authority.
use super::{Connection, V, id, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
};
type Check<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub const BLOCK: &str = "Production activation is blocked. Nonlinear must verify the signed release and approve the host profile.";
fn home() -> Check<PathBuf> {
    super::cli::home()
}
fn state(h: &Path) -> PathBuf {
    h.join(if cfg!(target_os = "macos") {
        "Library/Application Support/ac.zeo.openagentinbox"
    } else {
        ".local/share/ac.zeo.openagentinbox"
    })
}
pub fn fixture() -> bool {
    cfg!(feature = "isolated-fixtures")
        && std::env::current_exe().is_ok_and(|p| {
            p.to_string_lossy().contains("/srv/ac.zeo/runners/")
                || p.starts_with("/Users/Shared/ac.zeo/")
                || p.starts_with("/Volumes/ZeoWorkCS/ac.zeo/")
        })
}
pub fn data() -> Check<PathBuf> {
    let h = home()?;
    let canonical = state(&h).join("server");
    if let Some(v) = std::env::var_os("INBOX_DATA").filter(|x| !x.is_empty()) {
        if fixture() && Path::new(&v).is_absolute() {
            return Ok(v.into());
        }
        if Path::new(&v) != canonical {
            return Err("use the canonical server directory, see service plan".into());
        }
    }
    if !canonical.exists()
        && h.join(".local/share/ac.zeo.openagentinbox.server/console.sqlite")
            .exists()
    {
        return Err("legacy database is read-only. Run openagentinbox migrate-paths".into());
    }
    if canonical.is_symlink() || state(&h).is_symlink() {
        return Err("state symlink refused".into());
    }
    Ok(canonical)
}
pub fn plan() -> Check<V> {
    let h = home()?;
    let root = state(&h);
    let mac = cfg!(target_os = "macos");
    let user_bin = h.join(if mac {
        "Library/Application Support/ac.zeo/bin/openagentinbox"
    } else {
        ".local/share/ac.zeo/bin/openagentinbox"
    });
    let legacy = h.join(".local/bin");
    let prior: Vec<_> = [
        "openagentinbox",
        "openagentinbox-client",
        "openagentinboxd",
        "openagentinbox-read",
        "openagentinbox-update",
        "openagentinbox-telegram",
        "openagentinbox-pomar-bridge",
        "oai",
    ]
    .iter()
    .map(|n| legacy.join(n))
    .filter(|p| p.symlink_metadata().is_ok())
    .collect();
    let mut units = Vec::new();
    for dir in [
        h.join(".config/systemd/user"),
        h.join("Library/LaunchAgents"),
    ] {
        if let Ok(list) = fs::read_dir(dir) {
            for entry in list.flatten() {
                let name = entry.file_name();
                let n = name.to_string_lossy();
                if n.starts_with("openagentinbox") || n.starts_with("ac.zeo.openagentinbox.") {
                    units.push(entry.path())
                }
            }
        }
    }
    Ok(
        json!({"product":"ac.zeo.openagentinbox","version":env!("CARGO_PKG_VERSION"),"controller":"ac.zeo.nonlinear.host","activation":false,"reason":BLOCK,
 "command":user_bin,"legacyCandidates":prior,"reviewWithNonlinear":units,
 "profiles":h.join(".config/ac.zeo/openagentinbox"),"selectedProfiles":openagentinbox_client::profile_directory(&h).map_err(|e|e.to_string())?,
 "state":root,"backups":root.join("backups"),"data":root.join("server"),
 "current":root.join("current"),"releases":root.join("releases"),
 "logs":if mac{h.join("Library/Logs/ac.zeo/openagentinbox")}else{root.join("logs")},
 "system":if mac{json!({"user":"_zs-openagentinbox","state":"/private/var/db/ac.zeo/openagentinbox","logs":"/Library/Logs/ac.zeo/openagentinbox","unit":"/Library/LaunchDaemons/ac.zeo.openagentinbox.server.plist","config":"/Library/Application Support/ac.zeo/openagentinbox"})}else{json!({"user":"ac-zeo-openagentinbox","state":"/var/lib/ac.zeo/ac.zeo.openagentinbox","logs":"/var/log/ac.zeo/openagentinbox","unit":"/etc/systemd/system/ac.zeo.openagentinbox.server.service","config":"/etc/ac.zeo/apps/ac.zeo.openagentinbox"})},
 "systemBin":"/opt/ac.zeo/bin/openagentinbox","systemCurrent":"/opt/ac.zeo/apps/ac.zeo.openagentinbox/current","trust":"/etc/ac.zeo/trust/release-trust.pub",
 "services":["ac.zeo.openagentinbox.server","ac.zeo.openagentinbox.notify","ac.zeo.openagentinbox.onboard"]}),
    )
}
pub fn request(action: &str, version: Option<&str>) -> Check<V> {
    if action == "check" {
        return Ok(
            json!({"activation":false,"current":env!("CARGO_PKG_VERSION"),"pending":false,"error":BLOCK}),
        );
    }
    if action == "apply" && !version.is_some_and(openagentinbox_update::version) {
        return Err("a stable release version is required".into());
    }
    Err(BLOCK.into())
}
pub(crate) fn private(path: &Path) -> Check<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    if path.is_symlink() || path.metadata()?.permissions().mode() & 0o077 != 0 {
        return Err("private directory required".into());
    }
    Ok(())
}
pub fn backup_path() -> Check<PathBuf> {
    let root = state(&home()?);
    private(&root)?;
    let dir = root.join("backups");
    private(&dir)?;
    Ok(dir.join(format!("{}.sqlite", id())))
}
fn digest(p: &Path) -> Check<Vec<u8>> {
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(p)?, &mut hash)?;
    Ok(hash.finalize().to_vec())
}
fn copy(from: &Path, to: &Path) -> Check<()> {
    private(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        let ty = e.file_type()?;
        if ty.is_dir() {
            copy(&e.path(), &target)?
        } else if ty.is_file() {
            fs::copy(e.path(), &target)?;
            fs::File::open(&target)?.sync_all()?;
            if digest(&e.path())? != digest(&target)? {
                return Err("migration verification failed".into());
            }
        } else {
            return Err("stop services and remove sockets or links before migrating".into());
        }
    }
    fs::File::open(to)?.sync_all()?;
    Ok(())
}
fn move_one(old: &Path, new: &Path, root: &Path, db: bool) -> Check<bool> {
    if old.is_symlink() {
        if old.canonicalize()? == new.canonicalize()? {
            return Ok(false);
        }
        return Err("unexpected legacy link".into());
    }
    if !old.try_exists()? {
        return Ok(false);
    }
    if new.try_exists()? || new.is_symlink() {
        return Err(format!("destination already exists: {}", new.display()).into());
    }
    private(old)?;
    let lock = fs::File::open(old)?;
    lock.try_lock()?;
    let b = root.join("backups");
    private(&b)?;
    let archive = b.join(format!("migration-{}", id()));
    copy(old, &archive)?;
    let parent = new.parent().ok_or("invalid destination")?;
    private(parent)?;
    fs::rename(old, new)?;
    let health = (|| -> Check<()> {
        if db {
            let c = Connection::open_with_flags(
                new.join("console.sqlite"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            if c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? != "ok" {
                return Err("database integrity failed".into());
            }
            c.prepare("SELECT 1 FROM messages LIMIT 1")?;
        }
        fs::File::open(parent)?.sync_all()?;
        std::os::unix::fs::symlink(new, old)?;
        Ok(())
    })();
    if let Err(e) = health {
        fs::rename(new, old)?;
        return Err(e);
    }
    Ok(true)
}
pub fn migrate() -> Check<V> {
    let h = home()?;
    let root = state(&h);
    private(&root)?;
    let lock = fs::File::open(&root)?;
    lock.try_lock()?;
    let legacy = h.join(".local/share/ac.zeo.openagentinbox.server");
    let cwd = std::env::current_dir()?.join("inbox-data");
    let src = if cwd.join("console.sqlite").is_file() && !cwd.is_symlink() {
        if legacy.exists() {
            return Err("multiple legacy databases, reconcile first".into());
        }
        cwd
    } else {
        legacy
    };
    let moved = move_one(&src, &root.join("server"), &root, true)?;
    let pomar = move_one(
        &h.join(".local/state/ac.zeo.openagentinbox.pomar"),
        &root.join("pomar"),
        &root,
        false,
    )?;
    let logs = move_one(
        &h.join("Library/Logs/ac.zeo.openagentinbox.notify"),
        &h.join("Library/Logs/ac.zeo/openagentinbox/notify"),
        &root,
        false,
    )?;
    let profiles = openagentinbox_client::migrate_profiles(&h).map_err(|e| e.to_string())?;
    let units = plan()?["reviewWithNonlinear"].clone();
    Ok(
        json!({"profiles":profiles,"databaseMoved":moved,"logsMoved":logs,"pomarMoved":pomar,"reviewWithNonlinear":units,"hostMigrationPending":!units.as_array().unwrap().is_empty()}),
    )
}

pub(crate) struct MailboxFile(PathBuf);
impl MailboxFile {
    pub(crate) fn resolve() -> Check<Self> {
        let p = data()?.join("console.sqlite");
        if p.is_symlink() {
            return Err("database symlink refused".into());
        }
        Ok(Self(p))
    }
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
    pub(crate) fn open(&self) -> rusqlite::Result<Connection> {
        use rusqlite::OpenFlags as F;
        Connection::open_with_flags(
            &self.0,
            F::SQLITE_OPEN_READ_WRITE | F::SQLITE_OPEN_CREATE | F::SQLITE_OPEN_NOFOLLOW,
        )
    }
}
