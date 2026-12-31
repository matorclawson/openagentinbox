//! Waits for new mail and keeps the place reached in a file beside the profile.

use crate::{files, http, http::Http, json, Result, Stop};
use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

/// The cursor of an answer: absent or null is zero, anything but a whole number is refused.
fn cursor_of(answer: &[u8]) -> Option<i64> {
    let mut cursor = 0;
    for (key, raw) in json::members(answer)? {
        if json::names(&key, "cursor") && raw != b"null" {
            cursor = std::str::from_utf8(raw).ok()?.parse().ok()?;
        }
    }
    Some(cursor)
}

pub fn run(http: &Http, profile_path: &Path, p: &files::Profile, stop: &Stop) -> Result<()> {
    let mut state: OsString = profile_path.as_os_str().to_owned();
    state.push(".cursor");
    let state = PathBuf::from(state);
    let mut cursor: i64 = match fs::read(&state) {
        Ok(raw) => String::from_utf8_lossy(&raw)
            .trim()
            .parse()
            .map_err(|_| "invalid saved cursor")?,
        Err(e) if e.kind() == ErrorKind::NotFound => 0,
        Err(e) => return Err(e.into()),
    };
    // From here a signal is a normal end.
    stop.watching.store(true, Ordering::SeqCst);
    let mut delay = Duration::from_secs(1);
    loop {
        let answer = match http.api(p, &format!("watch?wait=50&after={cursor}"), None, None) {
            Ok(answer) => answer,
            Err(e) if matches!(http::status_of(&e), Some(401 | 403)) => return Err(e),
            Err(e) => {
                eprintln!("{e}");
                std::thread::sleep(delay);
                delay = (delay * 2).min(Duration::from_secs(30));
                continue;
            }
        };
        delay = Duration::from_secs(1);
        let reached = cursor_of(&answer).ok_or("unexpected answer")?;
        if reached == cursor {
            continue;
        }
        // The notice is written before the saved place moves.
        let held = crate::COMMIT.lock().map_err(|_| "lock poisoned")?;
        let mut out = std::io::stdout().lock();
        out.write_all(&answer)?;
        out.flush()?;
        let made = files::Temporary::write(
            &crate::paths::writable(&files::parent(&state))?,
            ".cursor-",
            format!("{reached}\n").as_bytes(),
            false,
        )?;
        fs::rename(&made.path, &state)?;
        drop(held);
        cursor = reached;
    }
}
