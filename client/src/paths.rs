//! Where the client keeps its files: `~/.config/ac.zeo/openagentinbox`, or the older
//! `~/.config/openagentinbox` where only that exists, and the move from one to the other.

use crate::{files, Result};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Once;

const CURRENT: &str = ".config/ac.zeo/openagentinbox";
const LEGACY: &str = ".config/openagentinbox";
/// The link left at the old place, relative to `~/.config`.
const LINK: &str = "ac.zeo/openagentinbox";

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

/// The directory to use. A new installation still starts in the old place, which is the only one the
/// Go client reads. Where both places hold files of their own, neither is used.
pub fn config_dir(home: &Path) -> Result<PathBuf> {
    let (current, legacy) = (home.join(CURRENT), home.join(LEGACY));
    if current.is_dir() {
        if holds_other_files(&current, &legacy) {
            return Err(format!(
                "{} and {} both hold files; move aside the one that is out of date",
                current.display(),
                legacy.display()
            )
            .into());
        }
        return Ok(current);
    }
    if legacy.is_dir() {
        NOTICE.call_once(|| {
            eprintln!(
                "openagentinbox-client: ~/{LEGACY} is deprecated; run `openagentinbox-client migrate-paths`"
            );
        });
    }
    Ok(legacy)
}

fn kind(path: &Path) -> Result<Option<std::fs::FileType>> {
    match std::fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m.file_type())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display()).into()),
    }
}

/// Moves the old directory to the new place and leaves a link where it was, so that a client that
/// knows only the old place keeps reading and writing the same files. Running it again does nothing.
pub fn migrate(home: &Path) -> Result<String> {
    let (current, legacy) = (home.join(CURRENT), home.join(LEGACY));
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
            None => {
                std::os::unix::fs::symlink(LINK, &legacy)?;
                Ok(format!("linked {} to {}", legacy.display(), current.display()))
            }
        };
    }
    match old {
        None => return Ok("nothing to move".into()),
        Some(old) if !old.is_dir() => {
            return Err(format!("{} is not a directory; nothing was changed", legacy.display()).into())
        }
        Some(_) => {}
    }
    files::private_dir(&files::parent(&current))?;
    let _held = crate::COMMIT.lock().map_err(|_| "lock poisoned")?;
    std::fs::rename(&legacy, &current)?;
    if let Err(e) = std::os::unix::fs::symlink(LINK, &legacy) {
        std::fs::rename(&current, &legacy)?;
        return Err(format!("{}: {e}; nothing was moved", legacy.display()).into());
    }
    Ok(format!(
        "moved {} to {} and left a link",
        legacy.display(),
        current.display()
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
        let home =
            std::env::temp_dir().join(format!("oai-{name}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    #[test]
    fn the_new_place_is_read_first_and_the_old_one_until_it_exists() {
        let home = home("paths-read");
        assert_eq!(config_dir(&home).unwrap(), home.join(LEGACY));
        std::fs::create_dir_all(home.join(LEGACY)).unwrap();
        assert_eq!(config_dir(&home).unwrap(), home.join(LEGACY));
        std::fs::create_dir_all(home.join(CURRENT)).unwrap();
        assert_eq!(config_dir(&home).unwrap(), home.join(CURRENT));
        assert!(migrate(&home).is_err(), "both exist");
        std::fs::write(home.join(LEGACY).join("agent.json"), "a").unwrap();
        let refused = config_dir(&home).unwrap_err().to_string();
        for place in [CURRENT, LEGACY] {
            assert!(refused.contains(home.join(place).to_str().unwrap()), "{refused}");
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn migrating_keeps_both_names_on_the_same_files_and_can_be_repeated() {
        let home = home("paths-move");
        assert_eq!(migrate(&home).unwrap(), "nothing to move");
        std::fs::create_dir_all(home.join(LEGACY).join("seats")).unwrap();
        std::fs::write(home.join(LEGACY).join("seats/a.json"), "a").unwrap();
        assert!(migrate(&home).unwrap().starts_with("moved "));
        assert_eq!(config_dir(&home).unwrap(), home.join(CURRENT));
        std::fs::write(home.join(LEGACY).join("seats/b.json"), "b").unwrap();
        assert_eq!(std::fs::read(home.join(CURRENT).join("seats/a.json")).unwrap(), b"a");
        assert_eq!(std::fs::read(home.join(CURRENT).join("seats/b.json")).unwrap(), b"b");
        assert_eq!(migrate(&home).unwrap(), "nothing to move");
        std::fs::remove_file(home.join(LEGACY)).unwrap();
        assert!(migrate(&home).unwrap().starts_with("linked "));
        std::fs::remove_dir_all(home).unwrap();
    }
}
