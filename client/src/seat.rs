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

/// The session of every pane, by the pane's process. A window linked into several sessions, or shared
/// by a session group, lists its pane once for each: such a pane names none of them.
type Panes = HashMap<u32, Option<String>>;

fn add(panes: &mut Panes, listed: &str) {
    for line in listed.lines() {
        if let Some((pid, session)) = line.split_once(' ') {
            if let Ok(pid) = pid.parse() {
                let held = panes
                    .entry(pid)
                    .or_insert_with(|| Some(session.to_string()));
                if held.as_deref() != Some(session) {
                    *held = None;
                }
            }
        }
    }
}

fn panes() -> Panes {
    let tmux = tmux();
    let mut panes = Panes::new();
    for socket in sockets() {
        let listed = Command::new(&tmux)
            .arg("-S")
            .arg(&socket)
            .args(["list-panes", "-a", "-F", "#{pane_pid} #{session_name}"])
            .output();
        if let Ok(listed) = listed {
            add(&mut panes, &String::from_utf8_lossy(&listed.stdout));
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

/// The nearest process, from this one upwards, that started a pane: its session, or `None` for a pane
/// that more than one session holds. The search never passes such a pane for one further up.
fn session(
    panes: &Panes,
    mut pid: u32,
    parent: impl Fn(u32) -> Option<u32>,
) -> Option<Option<&str>> {
    for _ in 0..DEPTH {
        if let Some(session) = panes.get(&pid) {
            return Some(session.as_deref());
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
        Some(Some(name))
            if text::safe_name(name) && seats.join(format!("{name}.json")).is_file() =>
        {
            Ok(name.to_string())
        }
        _ => Err(format!(
            "cannot tell which agent this is (tmux session {}, profiles in {}); use --seat NAME",
            match found {
                Some(Some(name)) => format!("{name:?}"),
                Some(None) => "shared by several".into(),
                None => "not found".into(),
            },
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
        let mut panes = Panes::new();
        add(&mut panes, "10 outer\n20 inner\n");
        let parent = |pid| match pid {
            40 => Some(30),
            30 => Some(20),
            20 => Some(10),
            99 => Some(1),
            _ => None,
        };
        assert_eq!(session(&panes, 40, parent), Some(Some("inner")));
        assert_eq!(session(&panes, 10, parent), Some(Some("outer")));
        assert_eq!(session(&panes, 99, parent), None);
        assert_eq!(session(&panes, 50, parent), None);
        assert_eq!(session(&panes, 7, |pid| Some(pid + 100)), None);
    }

    #[test]
    fn a_pane_that_two_sessions_hold_names_neither_in_either_order() {
        for listed in ["20 alpha\n20 beta\n", "20 beta\n20 alpha\n20 beta\n"] {
            let mut panes = Panes::new();
            add(&mut panes, "10 outer\n");
            add(&mut panes, listed);
            // Not the other session's, and not that of a pane further up.
            assert_eq!(session(&panes, 30, |_| Some(20)), Some(None), "{listed:?}");
            assert_eq!(session(&panes, 20, |_| Some(10)), Some(None));
        }
        let mut panes = Panes::new();
        add(&mut panes, "20 alpha\n20 alpha\n");
        assert_eq!(session(&panes, 20, |_| None), Some(Some("alpha")));
    }
}
