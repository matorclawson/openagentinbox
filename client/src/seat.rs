//! Which agent is asking, where no `--seat` or profile says: the one named by the tmux session this
//! process runs in. Only a session whose pane is an ancestor of this process counts, so an agent is
//! never given another's mailbox by a variable it inherited.

use crate::{text, Result};
use std::collections::HashMap;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::Command;

/// How far up the process tree a pane is looked for.
const DEPTH: usize = 30;

fn tmux() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .chain(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from))
        .map(|dir| dir.join("tmux"))
        .find(|file| file.is_file())
        .unwrap_or_else(|| "tmux".into())
}

/// The tmux servers of this user: the sockets in its own private directories.
fn sockets() -> Vec<PathBuf> {
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    let mut roots = vec![PathBuf::from("/tmp")];
    roots.extend(std::env::var_os("TMUX_TMPDIR").map(PathBuf::from));
    let mut found = Vec::new();
    for root in roots {
        let dir = root.join(format!("tmux-{uid}"));
        if !std::fs::metadata(&dir).is_ok_and(|m| m.uid() == uid) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        found.extend(
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_socket()))
                .map(|e| e.path()),
        );
    }
    found
}

/// The session of every pane, by the pane's process.
fn panes() -> HashMap<u32, String> {
    let tmux = tmux();
    let mut panes = HashMap::new();
    for socket in sockets() {
        let listed = Command::new(&tmux)
            .arg("-S")
            .arg(&socket)
            .args(["list-panes", "-a", "-F", "#{pane_pid} #{session_name}"])
            .output();
        let Ok(listed) = listed else { continue };
        for line in String::from_utf8_lossy(&listed.stdout).lines() {
            if let Some((pid, session)) = line.split_once(' ') {
                if let Ok(pid) = pid.parse() {
                    panes.insert(pid, session.to_string());
                }
            }
        }
    }
    panes
}

fn parent_of(pid: u32) -> Option<u32> {
    let out = Command::new("/bin/ps")
        .args(["-o", "ppid=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// The session of the nearest process, from this one upwards, that started a pane.
fn session(
    panes: &HashMap<u32, String>,
    mut pid: u32,
    parent: impl Fn(u32) -> Option<u32>,
) -> Option<&str> {
    for _ in 0..DEPTH {
        if let Some(session) = panes.get(&pid) {
            return Some(session);
        }
        pid = parent(pid).filter(|&p| p > 1)?;
    }
    None
}

/// The agent whose profile in `seats` carries the name of this process's tmux session.
pub fn detect(seats: &Path) -> Result<String> {
    let panes = panes();
    let found = session(&panes, std::process::id(), parent_of);
    match found {
        Some(name) if text::safe_name(name) && seats.join(format!("{name}.json")).is_file() => {
            Ok(name.to_string())
        }
        _ => Err(format!(
            "cannot tell which agent this is (tmux session {}, profiles in {}); use --seat NAME",
            found.map_or_else(|| "not found".into(), |n| format!("{n:?}")),
            seats.display()
        )
        .into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_pane_above_the_process_names_the_session() {
        let panes = HashMap::from([(10, "outer".to_string()), (20, "inner".to_string())]);
        let parent = |pid| match pid {
            40 => Some(30),
            30 => Some(20),
            20 => Some(10),
            99 => Some(1),
            _ => None,
        };
        assert_eq!(session(&panes, 40, parent), Some("inner"));
        assert_eq!(session(&panes, 10, parent), Some("outer"));
        assert_eq!(session(&panes, 99, parent), None);
        assert_eq!(session(&panes, 50, parent), None);
        assert_eq!(session(&panes, 7, |pid| Some(pid + 100)), None);
    }
}
