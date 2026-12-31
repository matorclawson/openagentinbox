//! Where the client keeps its files: `~/.config/ac.zeo/openagentinbox`.
//! Legacy roots are read-only outside explicit migration.

use crate::{files, Result};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::Once;

const CURRENT: &str = ".config/ac.zeo/openagentinbox";
const LEGACY: &str = ".config/openagentinbox";
/// The link left at the old place, relative to `~/.config`.
const LINK: &str = "ac.zeo/openagentinbox";
/// Where the older wake scripts write, the place for those logs, and the link between them.
const OLD_LOGS: &str = "Library/Logs/openagentinbox-wake";
const LOGS: &str = "Library/Logs/ac.zeo/openagentinbox/wake";
const LOGS_LINK: &str = "ac.zeo/openagentinbox/wake";
/// Where the copies taken before a move are kept.
#[cfg(target_os = "macos")]
const BACKUPS: &str = "Library/Application Support/ac.zeo.openagentinbox/backups";
#[cfg(not(target_os = "macos"))]
const BACKUPS: &str = ".local/share/ac.zeo.openagentinbox/backups";

static NOTICE: Once = Once::new();

/// Whether the old place is a directory of its own that holds something. One that cannot be looked
/// into may.
fn holds_other_files(current: &Path, legacy: &Path) -> bool {
    if !legacy.is_dir() {
        return false;
    }
    let same = std::fs::canonicalize(legacy)
        .and_then(|old| std::fs::canonicalize(current).map(|new| old == new));
    !matches!(same, Ok(true))
        && std::fs::read_dir(legacy).map_or(true, |mut entries| entries.next().is_some())
}

const PREVIOUS: &str = ".config/ac.zeo.openagentinbox.cli";
fn source(home: &Path) -> Result<PathBuf> {
    let a = home.join(PREVIOUS);
    let b = home.join(LEGACY);
    if a.is_dir() && holds_other_files(&a, &b) {
        return Err(format!(
            "conflicting profiles in {} and {}",
            a.display(),
            b.display()
        )
        .into());
    }
    Ok(if a.is_dir() { a } else { b })
}
// Only this module constructs a writable profile capability. A legacy
// read handle has no conversion to a write handle.
#[derive(Debug)]
pub(crate) struct CanonicalPath(PathBuf);
pub(crate) struct LegacyReadOnlyPath(PathBuf);
pub(crate) enum ProfileRoot {
    Current(CanonicalPath),
    Legacy(LegacyReadOnlyPath),
}
impl CanonicalPath {
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}
pub(crate) fn writable(path: &Path) -> Result<CanonicalPath> {
    use std::path::Component;
    if path.components().any(|p| p == Component::ParentDir) {
        return Err("ambiguous write destination".into());
    }
    let full = std::path::absolute(path)?;
    for ancestor in full.ancestors() {
        if ancestor.ends_with(LEGACY) || ancestor.ends_with(PREVIOUS) {
            return Err("legacy profiles are read-only, run openagentinbox migrate-paths".into());
        }
        if ancestor.is_symlink()
            && !(cfg!(target_os = "macos") && matches!(ancestor.to_str(), Some("/var" | "/tmp")))
        {
            return Err("profile destination crosses a symbolic link".into());
        }
    }
    Ok(CanonicalPath(full))
}
pub fn config_dir(home: &Path) -> Result<PathBuf> {
    Ok(match select(home)? {
        ProfileRoot::Current(p) => p.0,
        ProfileRoot::Legacy(p) => p.0,
    })
}
pub(crate) fn select(home: &Path) -> Result<ProfileRoot> {
    let current = home.join(CURRENT);
    if current.is_symlink() {
        return Err("canonical profile root must not be a symlink".into());
    }
    if current.is_dir() {
        return Ok(ProfileRoot::Current(writable(&current)?));
    }
    let old = source(home)?;
    if old.is_dir() {
        NOTICE.call_once(|| {
            eprintln!(
                "using legacy profiles in {}, run openagentinbox migrate-paths",
                old.display()
            )
        });
        return Ok(ProfileRoot::Legacy(LegacyReadOnlyPath(old)));
    }
    Ok(ProfileRoot::Current(writable(&current)?))
}

fn kind(path: &Path) -> Result<Option<std::fs::FileType>> {
    match std::fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m.file_type())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display()).into()),
    }
}

/// Copies directories, files with their permissions, and links. Sockets and pipes hold nothing to keep.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    files::private_dir(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (kind, target) = (entry.file_type()?, to.join(entry.file_name()));
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(entry.path())?, target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Every directory, file and link under `dir`, with what it holds, by its path from there.
fn contents(dir: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut left = vec![PathBuf::new()];
    while let Some(under) = left.pop() {
        for entry in std::fs::read_dir(dir.join(&under))? {
            let entry = entry?;
            let (kind, name) = (entry.file_type()?, under.join(entry.file_name()));
            if kind.is_dir() {
                left.push(name.clone());
                found.insert(name, Vec::new());
            } else if kind.is_symlink() {
                let to = std::fs::read_link(entry.path())?;
                found.insert(name, to.into_os_string().into_encoded_bytes());
            } else if kind.is_file() {
                found.insert(name, std::fs::read(entry.path())?);
            }
        }
    }
    Ok(found)
}

/// A new private directory in `parent`, never one that was there before, so that it may be removed.
fn new_dir(parent: &Path, prefix: &str) -> Result<PathBuf> {
    files::private_dir(parent)?;
    loop {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let dir = parent.join(format!("{prefix}{}-{stamp}", std::process::id()));
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("{}: {e}", dir.display()).into()),
        }
    }
}

/// A private copy of `dir` that holds what it holds. Running listeners write there, so a copy that
/// differs is taken again before this gives up.
fn back_up(home: &Path, dir: &Path) -> Result<PathBuf> {
    let mut failed = String::from("the files kept changing");
    for _ in 0..5 {
        let to = new_dir(&home.join(BACKUPS), "config-")?;
        match copy_tree(dir, &to).and_then(|()| Ok(contents(dir)? == contents(&to)?)) {
            Ok(true) => return Ok(to),
            Ok(false) => {}
            Err(e) => failed = e.to_string(),
        }
        let _ = std::fs::remove_dir_all(&to);
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    Err(format!(
        "could not back up {}: {failed}; nothing was moved",
        dir.display()
    )
    .into())
}

/// Where each link under `dir` leads, as the filesystem resolves it: inside `dir`, by the path from
/// there, or outside it.
fn links(dir: &Path) -> Result<BTreeMap<PathBuf, Option<(bool, PathBuf)>>> {
    let root = std::fs::canonicalize(dir)?;
    let mut found = BTreeMap::new();
    for name in contents(dir)?.into_keys() {
        if !std::fs::symlink_metadata(dir.join(&name))?.is_symlink() {
            continue;
        }
        let leads =
            std::fs::canonicalize(dir.join(&name))
                .ok()
                .map(|to| match to.strip_prefix(&root) {
                    Ok(inside) => (true, inside.to_path_buf()),
                    Err(_) => (false, to),
                });
        found.insert(name, leads);
    }
    Ok(found)
}

/// A link that reached something before and does not reach the same from `dir`.
fn broken_link(
    before: &BTreeMap<PathBuf, Option<(bool, PathBuf)>>,
    dir: &Path,
) -> Result<Option<PathBuf>> {
    let after = links(dir)?;
    Ok(before
        .iter()
        .find(|(name, leads)| leads.is_some() && after.get(*name) != Some(*leads))
        .map(|(name, _)| name.clone()))
}

/// The first link the move would break, found on a copy as deep as the new place, so that nothing
/// has to move to find out.
fn would_break(
    current: &Path,
    before: &BTreeMap<PathBuf, Option<(bool, PathBuf)>>,
    legacy: &Path,
) -> Result<Option<PathBuf>> {
    let trial = new_dir(&files::parent(current), ".trial-")?;
    let broken = copy_tree(legacy, &trial).and_then(|()| broken_link(before, &trial));
    let _ = std::fs::remove_dir_all(&trial);
    broken
}

/// The profiles under `dir` that can be read, by their path from there.
fn profiles(dir: &Path) -> Vec<PathBuf> {
    let seats = std::fs::read_dir(dir.join("seats"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| Path::new("seats").join(e.file_name()));
    std::iter::once(PathBuf::from("agent.json"))
        .chain(seats)
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter(|p| files::read_profile(&dir.join(p)).is_ok())
        .collect()
}

/// Keeps a move only if `check` succeeds: a failure of the check itself undoes it too.
fn keep_or_undo(legacy: &Path, current: &Path, check: impl FnOnce() -> Result<()>) -> Result<()> {
    let Err(why) = check() else {
        return Ok(());
    };
    std::fs::remove_file(legacy)?;
    std::fs::rename(current, legacy)?;
    Err(format!("{why}; the move was undone").into())
}

/// The first symbolic link under `dir`.
fn any_link(dir: &Path) -> Result<Option<PathBuf>> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Ok(Some(entry.path()));
        }
        if kind.is_dir() {
            if let Some(found) = any_link(&entry.path())? {
                return Ok(Some(found));
            }
        }
    }
    Ok(None)
}

/// Moves the older wake logs, leaving a link, so that a script that is still running goes on writing
/// into the same files. Nothing to do gives nothing to say.
fn move_logs(home: &Path) -> Result<Option<String>> {
    let (from, to) = (home.join(OLD_LOGS), home.join(LOGS));
    let old = kind(&from)?;
    // A move that stopped between the rename and the link left only the new place.
    if old.is_none() && kind(&to)?.is_some_and(|new| new.is_dir()) {
        std::os::unix::fs::symlink(LOGS_LINK, &from)
            .map_err(|e| format!("{}: {e}", from.display()))?;
        return Ok(Some(format!(
            "linked {} to {}",
            from.display(),
            to.display()
        )));
    }
    if !old.is_some_and(|old| old.is_dir()) {
        return Ok(None);
    }
    if kind(&to)?.is_some() {
        return Ok(Some(format!(
            "left the logs in {}: {} exists",
            from.display(),
            to.display()
        )));
    }
    // Logs need no links, and one could lead elsewhere from two directories deeper.
    if let Some(link) = any_link(&from)? {
        return Ok(Some(format!(
            "left the logs in {}: {} is a link; remove it and run again",
            from.display(),
            link.display()
        )));
    }
    files::private_dir(&files::parent(&to))?;
    back_up(home, &from)?;
    std::fs::rename(&from, &to)?;
    if let Err(e) = std::os::unix::fs::symlink(LOGS_LINK, &from) {
        std::fs::rename(&to, &from)?;
        return Err(format!("{}: {e}; the logs were not moved", from.display()).into());
    }
    Ok(Some(format!(
        "moved {} to {} and left a link",
        from.display(),
        to.display()
    )))
}

/// Moves the configuration and then the older wake logs. Running it again does nothing.
pub fn migrate(home: &Path) -> Result<String> {
    let moved = migrate_config(home)?;
    Ok(match move_logs(home)? {
        Some(logs) => format!("{moved}\n{logs}"),
        None => moved,
    })
}

/// Moves the old directory to the new place and leaves a link where it was, so that a client that
/// knows only the old place keeps reading and writing the same files. A checked copy is taken first,
/// and the move is undone unless every profile still loads. Running it again does nothing.
fn migrate_config(home: &Path) -> Result<String> {
    let (current, legacy) = (home.join(CURRENT), source(home)?);
    let link = LINK;
    let (new, old) = (kind(&current)?, kind(&legacy)?);
    if new.is_some() {
        return match old {
            Some(old) if old.is_symlink() => {
                let same = std::fs::canonicalize(&legacy)? == std::fs::canonicalize(&current)?;
                if !same {
                    return Err(format!("{} links elsewhere", legacy.display()).into());
                }
                Ok("nothing to move".into())
            }
            Some(_) => Err(format!(
                "both {} and {} exist; nothing was changed",
                current.display(),
                legacy.display()
            )
            .into()),
            None => Ok("nothing to move".into()),
        };
    }
    match old {
        None => return Ok("nothing to move".into()),
        Some(old) if !old.is_dir() => {
            return Err(format!(
                "{} is not a directory; nothing was changed",
                legacy.display()
            )
            .into())
        }
        Some(_) => {}
    }
    files::private_dir(&files::parent(&current))?;
    let linked = links(&legacy)?;
    if let Some(link) = would_break(&current, &linked, &legacy)? {
        return Err(format!(
            "{} is a link that would not lead to the same file after the move; replace it and run again. Nothing was moved",
            legacy.join(link).display()
        )
        .into());
    }
    let backup = back_up(home, &legacy)?;
    let readable = profiles(&legacy);
    let _held = crate::COMMIT.lock().map_err(|_| "lock poisoned")?;
    std::fs::rename(&legacy, &current)?;
    if let Err(e) = std::os::unix::fs::symlink(link, &legacy) {
        std::fs::rename(&current, &legacy)?;
        return Err(format!("{}: {e}; nothing was moved", legacy.display()).into());
    }
    keep_or_undo(&legacy, &current, || {
        if let Some(lost) = readable.iter().find(|p| {
            files::read_profile(&legacy.join(p)).is_err()
                || files::read_profile(&current.join(p)).is_err()
        }) {
            return Err(format!("{} no longer loads", lost.display()).into());
        }
        match broken_link(&linked, &current)? {
            Some(link) => {
                Err(format!("{} no longer leads to the same file", link.display()).into())
            }
            None => Ok(()),
        }
    })?;
    Ok(format!(
        "moved {} to {} and left a link; a copy is in {}",
        legacy.display(),
        current.display(),
        backup.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let home = std::env::temp_dir().join(format!("oai-{name}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    #[test]
    fn the_new_place_is_read_first_and_the_old_one_until_it_exists() {
        let home = home("paths-read");
        assert_eq!(config_dir(&home).unwrap(), home.join(CURRENT));
        std::fs::create_dir_all(home.join(LEGACY)).unwrap();
        assert_eq!(config_dir(&home).unwrap(), home.join(LEGACY));
        std::fs::create_dir_all(home.join(CURRENT)).unwrap();
        assert_eq!(config_dir(&home).unwrap(), home.join(CURRENT));
        assert!(migrate(&home).is_err(), "both exist");
        std::fs::write(home.join(LEGACY).join("agent.json"), "a").unwrap();
        assert_eq!(config_dir(&home).unwrap(), home.join(CURRENT));
        assert!(migrate(&home).is_err());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_older_wake_logs_move_once_and_writers_still_reach_them() {
        let home = home("paths-logs");
        let old = home.join(OLD_LOGS);
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("a.log"), "one").unwrap();
        // A link anywhere in the tree leaves the logs where they are.
        std::fs::write(home.join("Library/Logs/shared.log"), "s").unwrap();
        std::fs::create_dir(old.join("sub")).unwrap();
        std::os::unix::fs::symlink("../../shared.log", old.join("sub/shared.log")).unwrap();
        assert!(migrate(&home).unwrap().contains("is a link"));
        assert!(!home.join(LOGS).exists());
        assert_eq!(std::fs::read(old.join("sub/shared.log")).unwrap(), b"s");
        std::fs::remove_file(old.join("sub/shared.log")).unwrap();
        let mut writer = std::fs::OpenOptions::new()
            .append(true)
            .open(old.join("a.log"))
            .unwrap();
        assert!(migrate(&home).unwrap().contains("left a link"));
        std::io::Write::write_all(&mut writer, b" two").unwrap();
        // A move that stopped before it left the link is finished by running it again.
        std::fs::remove_file(&old).unwrap();
        assert!(migrate(&home).unwrap().contains("linked"));
        assert_eq!(std::fs::read(old.join("a.log")).unwrap(), b"one two");
        std::fs::write(old.join("b.log"), "b").unwrap();
        assert_eq!(
            std::fs::read(home.join(LOGS).join("a.log")).unwrap(),
            b"one two"
        );
        assert_eq!(std::fs::read(home.join(LOGS).join("b.log")).unwrap(), b"b");
        assert_eq!(migrate(&home).unwrap(), "nothing to move");
        // A second directory of logs is left where it is, and said to be.
        std::fs::remove_file(&old).unwrap();
        std::fs::create_dir(&old).unwrap();
        assert!(migrate(&home).unwrap().contains("left the logs"));
        assert!(old.is_dir());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_check_that_fails_to_run_undoes_the_move() {
        let home = home("paths-undo");
        let (current, legacy) = (home.join(CURRENT), home.join(LEGACY));
        std::fs::create_dir_all(&current).unwrap();
        std::fs::write(current.join("agent.json"), "a").unwrap();
        std::os::unix::fs::symlink(LINK, &legacy).unwrap();
        let failed = keep_or_undo(&legacy, &current, || Err("injected".into())).unwrap_err();
        assert_eq!(failed.to_string(), "injected; the move was undone");
        assert!(!current.exists() && std::fs::symlink_metadata(&legacy).unwrap().is_dir());
        assert_eq!(std::fs::read(legacy.join("agent.json")).unwrap(), b"a");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_directory_that_was_there_is_not_taken() {
        let home = home("paths-new");
        std::fs::create_dir_all(home.join("kept")).unwrap();
        let (a, b) = (
            new_dir(&home, "kept").unwrap(),
            new_dir(&home, "kept").unwrap(),
        );
        assert!(a != b && a != home.join("kept") && a.is_dir() && b.is_dir());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_relative_link_out_of_the_directory_stops_the_move() {
        let home = home("paths-link");
        let legacy = home.join(PREVIOUS);
        std::fs::create_dir_all(legacy.join("seats")).unwrap();
        std::fs::write(home.join(".config/shared-serve.json"), "{}").unwrap();
        std::os::unix::fs::symlink("../shared-serve.json", legacy.join("serve.json")).unwrap();
        let refused = migrate(&home).unwrap_err().to_string();
        assert!(refused.contains("serve.json"), "{refused}");
        assert!(!home.join(CURRENT).exists() && !home.join(BACKUPS).exists());
        assert_eq!(std::fs::read(legacy.join("serve.json")).unwrap(), b"{}");
        // Through a directory link, a parent step means something else than its text says.
        std::fs::remove_file(legacy.join("serve.json")).unwrap();
        std::fs::create_dir(legacy.join("sub")).unwrap();
        std::os::unix::fs::symlink("..", legacy.join("sub/alias")).unwrap();
        std::os::unix::fs::symlink("sub/alias/../shared-serve.json", legacy.join("serve.json"))
            .unwrap();
        assert_eq!(std::fs::read(legacy.join("serve.json")).unwrap(), b"{}");
        let refused = migrate(&home).unwrap_err().to_string();
        assert!(refused.contains("serve.json"), "{refused}");
        assert!(!home.join(CURRENT).exists() && !home.join(BACKUPS).exists());
        assert_eq!(std::fs::read(legacy.join("serve.json")).unwrap(), b"{}");
        assert!(!home.join(CURRENT).exists());
        // Within the directory, or absolute, a link still leads to the same file afterwards.
        std::fs::remove_file(legacy.join("serve.json")).unwrap();
        std::os::unix::fs::symlink(
            home.join(".config/shared-serve.json"),
            legacy.join("serve.json"),
        )
        .unwrap();
        std::os::unix::fs::symlink("../serve.json", legacy.join("seats/inner.json")).unwrap();
        migrate(&home).unwrap();
        assert_eq!(
            std::fs::read(home.join(CURRENT).join("seats/inner.json")).unwrap(),
            b"{}"
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn migrating_keeps_both_names_on_the_same_files_and_can_be_repeated() {
        let home = home("paths-move");
        assert_eq!(migrate(&home).unwrap(), "nothing to move");
        std::fs::create_dir_all(home.join(LEGACY).join("seats")).unwrap();
        std::fs::write(home.join(LEGACY).join("seats/a.json"), "a").unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o600);
        std::fs::set_permissions(home.join(LEGACY).join("seats/a.json"), mode).unwrap();
        assert!(migrate(&home).unwrap().starts_with("moved "));
        let copies: Vec<_> = std::fs::read_dir(home.join(BACKUPS))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(copies.len(), 1);
        let copy = copies[0].path().join("seats/a.json");
        assert_eq!(std::fs::read(&copy).unwrap(), b"a");
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(&copy).unwrap().permissions(),
        );
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(config_dir(&home).unwrap(), home.join(CURRENT));
        std::fs::write(home.join(LEGACY).join("seats/b.json"), "b").unwrap();
        assert_eq!(
            std::fs::read(home.join(CURRENT).join("seats/a.json")).unwrap(),
            b"a"
        );
        assert_eq!(
            std::fs::read(home.join(CURRENT).join("seats/b.json")).unwrap(),
            b"b"
        );
        assert_eq!(migrate(&home).unwrap(), "nothing to move");
        std::fs::remove_file(home.join(LEGACY)).unwrap();
        assert_eq!(migrate(&home).unwrap(), "nothing to move");
        assert!(!home.join(LEGACY).exists());
        std::fs::remove_dir_all(home).unwrap();
    }
}
pub(crate) fn legacy_seat(home: &Path, file: &str) -> PathBuf {
    home.join(LEGACY).join("seats").join(file)
}
#[test]
fn write_targets_reject_legacy_ancestors_and_links() {
    let base = std::env::temp_dir().join(format!("alias-test-{}", std::process::id()));
    std::fs::create_dir(&base).unwrap();
    let h = base.as_path();
    for root in [LEGACY, PREVIOUS] {
        assert!(writable(&h.join(root).join("seats/foo.json")).is_err());
    }
    assert!(writable(&h.join(CURRENT).join("seats/foo.json")).is_ok());
    std::os::unix::fs::symlink(h.join(LEGACY), h.join("alias")).unwrap();
    assert!(writable(&h.join("alias/foo.json")).is_err());
    std::fs::remove_dir_all(h).unwrap();
}
