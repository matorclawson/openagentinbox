//! Notification preferences, which live in a small state file beside the profile, and the commands that
//! read and change them. The hooks, `run` and `listen` are not ported yet.

use crate::{files, http::Http, json, Result, COMMIT};
use std::fs::{self, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const HELP: &str = "notify status | start-now | available | focus DURATION | mute | digest DURATION | hook | hooks-config | run -- HARNESS ARGS... | listen codex|claude SESSION_UUID | listen -- WAKE_COMMAND ARGS... | serve [status | install [LABEL] | refresh | uninstall [LABEL]] | supervise [status] CONFIG";

fn now() -> i128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as i128)
}

fn seconds() -> i64 {
    (now() / 1_000_000_000) as i64
}

/// The file `path` with `suffix` added to its name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Runs `f` while holding the exclusive lock on a file. Without `wait`, a lock that is taken is an
/// error at once.
fn locked<T>(path: &Path, wait: bool, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    let flags = libc::LOCK_EX | if wait { 0 } else { libc::LOCK_NB };
    // SAFETY: the descriptor is open for as long as `file` lives.
    if unsafe { libc::flock(file.as_raw_fd(), flags) } != 0 {
        let e = std::io::Error::last_os_error();
        return Err(if e.kind() == std::io::ErrorKind::WouldBlock {
            "seat is busy".into()
        } else {
            e.into()
        });
    }
    let done = f();
    drop(file);
    done
}

#[derive(Clone, PartialEq)]
pub struct State {
    mode: String,
    until: i64,
    interval: i64,
    first: i64,
    last: i64,
    delivered: i64,
    stuck_since: i64,
    reported: String,
}

impl State {
    fn new() -> Self {
        State {
            mode: "available".into(),
            until: 0,
            interval: 0,
            first: 0,
            last: 0,
            delivered: 0,
            stuck_since: 0,
            reported: String::new(),
        }
    }

    /// As Go decodes it: absent or null fields keep their value, a field of another type is refused.
    fn decode(raw: &[u8]) -> Result<Self> {
        let members = json::members(raw).ok_or("invalid notification state")?;
        let mut s = State::new();
        for (key, value) in members {
            if value == b"null" {
                continue;
            }
            let number = |field: &str, out: &mut i64| -> Result<()> {
                if json::names(&key, field) {
                    *out = std::str::from_utf8(value)
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .ok_or("invalid notification state")?;
                }
                Ok(())
            };
            let text = |field: &str, out: &mut String| -> Result<()> {
                if json::names(&key, field) {
                    *out = json::text(value).ok_or("invalid notification state")?;
                }
                Ok(())
            };
            text("mode", &mut s.mode)?;
            number("until", &mut s.until)?;
            number("interval_seconds", &mut s.interval)?;
            number("first_pending_at", &mut s.first)?;
            number("last_notice_at", &mut s.last)?;
            number("announced_through", &mut s.delivered)?;
            number("stuck_since", &mut s.stuck_since)?;
            text("stuck_reported_as", &mut s.reported)?;
        }
        Ok(s)
    }

    /// As Go writes it: the fields in order, zero ones left out except the cursor.
    fn encode(&self) -> String {
        let mut fields = vec![("mode", json::quote(&self.mode))];
        for (name, value) in [
            ("until", self.until),
            ("interval_seconds", self.interval),
            ("first_pending_at", self.first),
            ("last_notice_at", self.last),
        ] {
            if value != 0 {
                fields.push((name, value.to_string()));
            }
        }
        fields.push(("announced_through", self.delivered.to_string()));
        if self.stuck_since != 0 {
            fields.push(("stuck_since", self.stuck_since.to_string()));
        }
        if !self.reported.is_empty() {
            fields.push(("stuck_reported_as", json::quote(&self.reported)));
        }
        json::object(&fields) + "\n"
    }
}

/// Reads the state, lets `f` change it, and saves it whole if it changed.
fn state_at<T>(path: &Path, f: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
    let path = beside(path, ".notifications");
    locked(&beside(&path, ".lock"), true, || {
        let mut s = match fs::read(&path) {
            Ok(raw) => State::decode(&raw)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => State::new(),
            Err(e) => return Err(e.into()),
        };
        let before = s.clone();
        let out = f(&mut s)?;
        if before != s {
            // A signal waits here until the new state is in place.
            let _held = COMMIT.lock().map_err(|_| "lock poisoned")?;
            let made = files::Temporary::write(
                &files::parent(&path),
                ".notify-",
                s.encode().as_bytes(),
                true,
            )?;
            fs::rename(&made.path, &path)?;
        }
        Ok(out)
    })
}

/// Go's duration syntax, as far as the commands accept it: between one second and 720 hours.
fn duration(text: &str) -> Option<i128> {
    let b = text.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
        if b[i] == b'-' {
            return None;
        }
        i += 1;
    }
    if &b[i..] == b"0" || i == b.len() {
        return None;
    }
    let mut total = 0f64;
    while i < b.len() {
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let whole = &text[start..i];
        let mut fraction = "";
        if i < b.len() && b[i] == b'.' {
            i += 1;
            let f = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            fraction = &text[f..i];
        }
        if whole.is_empty() && fraction.is_empty() {
            return None;
        }
        let u = i;
        while i < b.len() && b[i] != b'.' && !b[i].is_ascii_digit() {
            i += 1;
        }
        let unit = match &text[u..i] {
            "ns" => 1f64,
            "us" | "µs" | "μs" => 1e3,
            "ms" => 1e6,
            "s" => 1e9,
            "m" => 60e9,
            "h" => 3600e9,
            _ => return None,
        };
        let whole: f64 = if whole.is_empty() {
            0.0
        } else {
            whole.parse().ok()?
        };
        let fraction: f64 = if fraction.is_empty() {
            0.0
        } else {
            format!("0.{fraction}").parse().ok()?
        };
        total += (whole + fraction) * unit;
        if total > 9.2e18 {
            return None;
        }
    }
    let nanoseconds = total as i128;
    (1_000_000_000..=720 * 3600 * 1_000_000_000)
        .contains(&nanoseconds)
        .then_some(nanoseconds)
}

/// The newest cursor and the count of mail after one the server is asked about.
fn head(http: &Http, p: &files::Profile, after: i64) -> Result<(i64, i64)> {
    let raw = http.api(p, &format!("notice?after={after}"), None, None)?;
    let members = json::members(&raw).ok_or("invalid notice answer")?;
    let (mut cursor, mut count) = (0, 0);
    for (key, value) in members {
        if value == b"null" {
            continue;
        }
        let number = std::str::from_utf8(value).ok().and_then(|v| v.parse().ok());
        if json::names(&key, "cursor") {
            cursor = number.ok_or("invalid notice answer")?;
        } else if json::names(&key, "count") {
            count = number.ok_or("invalid notice answer")?;
        }
    }
    Ok((cursor, count))
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The commands that need no hook, harness or listener. None when `a` is another command.
pub fn run(http: &Http, path: &Path, p: &files::Profile, a: &[&str]) -> Result<Option<()>> {
    let help = || -> Result<Option<()>> { Err(HELP.into()) };
    let Some(&command) = a.first() else {
        println!("{HELP}");
        return Ok(Some(()));
    };
    match command {
        "help" => {
            println!("{HELP}");
            Ok(Some(()))
        }
        "start-now" => {
            if a.len() != 1 {
                return help();
            }
            locked(&beside(path, ".notify.delivery"), false, || {
                let (cursor, _) = head(http, p, 0)?;
                state_at(path, |s| {
                    s.delivered = cursor;
                    s.first = 0;
                    Ok(())
                })
            })?;
            Ok(Some(()))
        }
        "status" | "available" | "mute" | "focus" | "digest" => {
            let mut length = 0;
            if matches!(command, "focus" | "digest") {
                if a.len() != 2 {
                    return help();
                }
                length = duration(a[1]).ok_or("duration must be between 1s and 720h")?;
            } else if a.len() != 1 {
                return help();
            }
            let shown = state_at(path, |s| {
                if command != "status" {
                    s.mode = command.into();
                    s.interval = 0;
                    s.until = 0;
                    if command == "focus" {
                        s.until = ((now() + length) / 1_000_000_000) as i64;
                    }
                    if command == "digest" {
                        s.interval = (length / 1_000_000_000) as i64;
                    }
                } else if s.mode == "focus" && seconds() >= s.until {
                    s.mode = "available".into();
                    s.until = 0;
                }
                Ok(s.clone())
            })?;
            crate::print(shown.encode().as_bytes())?;
            Ok(Some(()))
        }
        "hooks-config" => {
            if a.len() != 1 {
                return help();
            }
            let exe = std::env::current_exe()?;
            let command = format!(
                "OPENAGENTINBOX_PROFILE={} {} notify hook",
                shell_quote(&path.to_string_lossy()),
                shell_quote(&exe.to_string_lossy())
            );
            let group = format!(
                "[{{\"hooks\":[{{\"command\":{},\"timeout\":5,\"type\":\"command\"}}]}}]",
                json::quote(&command)
            );
            crate::print(
                format!("{{\"hooks\":{{\"SessionStart\":{group},\"Stop\":{group}}}}}\n").as_bytes(),
            )?;
            Ok(Some(()))
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        let s = 1_000_000_000;
        assert_eq!(duration("1s"), Some(s));
        assert_eq!(duration("1h30m"), Some(5400 * s));
        assert_eq!(duration("1.5m"), Some(90 * s));
        assert_eq!(duration("720h"), Some(720 * 3600 * s));
        assert_eq!(duration("720h1s"), None);
        assert_eq!(duration("999ms"), None);
        for bad in ["", "0", "5", "-1h", "h", "1x", "1 h", "1.s2", "s1"] {
            assert_eq!(duration(bad), None, "{bad}");
        }
    }

    #[test]
    fn state_round_trip() {
        let raw = br#"{"Mode":"digest","interval_seconds":60,"announced_through":7,"extra":[1]}"#;
        let s = State::decode(raw).unwrap();
        assert_eq!(s.mode, "digest");
        assert_eq!(s.interval, 60);
        assert_eq!(
            s.encode(),
            "{\"mode\":\"digest\",\"interval_seconds\":60,\"announced_through\":7}\n"
        );
        assert!(State::decode(b"{\"mode\":3}").is_err());
        assert!(State::decode(b"{\"until\":1.5}").is_err());
        assert_eq!(State::decode(b"null").unwrap().mode, "available");
    }
}
