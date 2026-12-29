//! Notification preferences, which live in a small state file beside the profile, and the commands that
//! read and change them. The hooks, `run` and `listen` are here too.

use crate::{files, http::Http, json, text, Result, COMMIT};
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

/// Another command holds the lock a delivery needs.
#[derive(Debug)]
pub struct Occupied;

impl std::fmt::Display for Occupied {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("seat is busy")
    }
}

impl std::error::Error for Occupied {}

/// Runs `f` while holding the exclusive lock on a file, which `f` may hand on to a child. Without
/// `wait`, a lock that is taken is an error at once.
fn locked_file<T>(
    path: &Path,
    wait: bool,
    f: impl FnOnce(&std::fs::File) -> Result<T>,
) -> Result<T> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    let flags = libc::LOCK_EX | if wait { 0 } else { libc::LOCK_NB };
    // SAFETY: the descriptor is open for as long as `file` lives.
    if unsafe { libc::flock(file.as_raw_fd(), flags) } != 0 {
        let e = std::io::Error::last_os_error();
        return Err(if e.kind() == std::io::ErrorKind::WouldBlock {
            Box::new(Occupied)
        } else {
            e.into()
        });
    }
    let done = f(&file);
    drop(file);
    done
}

pub(crate) fn locked<T>(path: &Path, wait: bool, f: impl FnOnce() -> Result<T>) -> Result<T> {
    locked_file(path, wait, |file| {
        let done = f();
        // Closing alone leaves the lock held while a child that another thread is starting still has
        // a copy of the descriptor. Should this fail, closing still releases it.
        // SAFETY: the descriptor is open for as long as `file` lives.
        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
        done
    })
}

/// The program a bare name stands for: the first executable of that name on `path`. A relative entry,
/// the empty one included, that holds it is refused rather than run, as Go's `exec.LookPath` does.
fn program(name: &str, path: Option<std::ffi::OsString>) -> Result<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    if name.contains('/') {
        return Ok(name.into());
    }
    for dir in std::env::split_paths(&path.unwrap_or_default()) {
        let relative = !dir.is_absolute();
        let found = if dir.as_os_str().is_empty() {
            Path::new(".").join(name)
        } else {
            dir.join(name)
        };
        if found
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        {
            if relative {
                return Err(format!("{name}: found only relative to the working directory").into());
            }
            return Ok(found);
        }
    }
    Err(format!("{name}: executable file not found in $PATH").into())
}

/// Runs a command with the profile in its environment and the turn lease as its file 3. A failing
/// command is a failure of this one.
fn command(
    path: &Path,
    p: &files::Profile,
    args: &[&str],
    notice: &str,
    lease: &std::fs::File,
    abort: Option<&std::sync::atomic::AtomicBool>,
) -> Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut c = Command::new(program(args[0], std::env::var_os("PATH"))?);
    c.args(&args[1..])
        .env("OPENAGENTINBOX_PROFILE", path)
        .env("OPENAGENTINBOX_SEAT_NAME", &p.name)
        .env("OPENAGENTINBOX_NOTICE", notice);
    if !notice.is_empty() {
        c.stdin(Stdio::null());
    }
    let fd = lease.as_raw_fd();
    // SAFETY: only descriptor calls run between fork and exec.
    unsafe {
        c.pre_exec(move || {
            let moved = if fd == 3 {
                libc::fcntl(3, libc::F_SETFD, 0)
            } else {
                libc::dup2(fd, 3)
            };
            if moved < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = c.spawn()?;
    // An abort, which a supervisor gives only after its drain, ends a wake that is still running.
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if abort.is_some_and(|a| a.load(std::sync::atomic::Ordering::SeqCst)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("wake ended by the supervisor".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    if status.success() {
        Ok(())
    } else {
        Err(Box::new(WakeExit(status.code())))
    }
}

/// A command that ended with a failing status.
#[derive(Debug)]
pub struct WakeExit(Option<i32>);

impl std::fmt::Display for WakeExit {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.0 {
            Some(code) => write!(f, "exit status {code}"),
            None => f.write_str("terminated by a signal"),
        }
    }
}

impl std::error::Error for WakeExit {}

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

    /// Whether a notice may go out now. An ended focus is ended here, as Go ends it.
    fn ready(&mut self, now: i64) -> bool {
        match self.mode.as_str() {
            "mute" => return false,
            "focus" => {
                if now < self.until {
                    return false;
                }
                self.mode = "available".into();
                self.until = 0;
            }
            "digest" if now < self.first + self.interval => return false,
            _ => {}
        }
        self.last == 0 || now >= self.last + 60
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
    head_of(&http.api(p, &format!("notice?after={after}"), None, None)?)
}

/// The cursor and count in a server's notice answer.
fn head_of(raw: &[u8]) -> Result<(i64, i64)> {
    let members = json::members(raw).ok_or("invalid notice answer")?;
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

fn plain(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._/-".contains(&c))
}

/// How a notice names the running client: a path, never a name looked up in PATH.
fn client_command(exe: &Path, home: &str) -> String {
    let mut exe = exe.to_path_buf();
    let alias = files::parent(&exe).join("oai");
    if let (Ok(a), Ok(b)) = (fs::metadata(&exe), fs::metadata(&alias)) {
        use std::os::unix::fs::MetadataExt;
        if a.dev() == b.dev() && a.ino() == b.ino() {
            exe = alias;
        }
    }
    let exe = exe.to_string_lossy().into_owned();
    if let Some(rest) = exe.strip_prefix(&format!("{home}/")) {
        if !home.is_empty() && plain(rest) {
            return format!("~/{rest}");
        }
    }
    if plain(&exe) {
        exe
    } else {
        shell_quote(&exe)
    }
}

/// Whether `--seat NAME` reads the profile at `path`: it is in the directory the client uses, or it
/// is named by the old place and that leads to the same file.
fn is_seat_profile(home: &Path, path: &Path, name: &str) -> bool {
    let file = format!("{name}.json");
    let Ok(dir) = crate::paths::config_dir(home) else {
        return false;
    };
    let used = dir.join("seats").join(&file);
    let old = home.join(".config/openagentinbox/seats").join(&file);
    path == used
        || (path == old
            && std::fs::canonicalize(&old)
                .is_ok_and(|old| std::fs::canonicalize(&used).is_ok_and(|used| used == old)))
}

/// A wake signal only, kept short because every harness pays for it.
fn notice_text(path: &Path, p: &files::Profile, count: i64) -> String {
    let count = if count > 100 {
        "100+".to_string()
    } else {
        count.to_string()
    };
    let home = std::env::var("HOME").ok().filter(|h| !h.is_empty());
    let name = match std::env::current_exe() {
        Ok(exe) => client_command(&exe, home.as_deref().unwrap_or("")),
        Err(_) => "openagentinbox-client".into(),
    };
    if let Some(home) = &home {
        if text::safe_name(&p.name) && is_seat_profile(Path::new(home), path, &p.name) {
            return format!("{count} new: {name} --seat {} inbox", p.name);
        }
    }
    format!(
        "{count} new: OPENAGENTINBOX_PROFILE={} {name} inbox",
        shell_quote(&path.to_string_lossy())
    )
}

/// One announcement of new mail, if one is due. Consumers take turns, but the preferences lock is
/// free while the harness handles the notice.
pub fn deliver(
    http: &Http,
    path: &Path,
    p: &files::Profile,
    emit: impl FnOnce(&str) -> Result<()>,
) -> Result<()> {
    locked(&beside(path, ".notify.delivery"), false, || {
        let (after, suppressed) = state_at(path, |s| {
            let now = seconds();
            let held = s.mode == "mute"
                || s.mode == "focus" && now < s.until
                || s.last != 0 && now < s.last + 60
                || s.first != 0 && !s.ready(now);
            Ok((s.delivered, held))
        })?;
        if suppressed {
            return Ok(());
        }
        let (cursor, count) = head(http, p, after)?;
        if cursor <= after || count == 0 {
            return Ok(());
        }
        let ready = state_at(path, |s| {
            let now = seconds();
            if s.first == 0 {
                s.first = now;
            }
            Ok(s.ready(now))
        })?;
        if !ready {
            return Ok(());
        }
        emit(&notice_text(path, p, count))?;
        state_at(path, |s| {
            s.delivered = cursor;
            s.last = seconds();
            s.first = 0;
            Ok(())
        })
    })
}

/// A start or stop hook: announces new mail once and otherwise leaves the session alone.
fn hook(http: &Http, path: &Path, p: &files::Profile) -> Result<()> {
    use std::io::Read;
    // The first value is enough: a harness may leave stdin open after it.
    let mut input = std::io::stdin().lock().take(4 << 20);
    let mut raw = Vec::new();
    let mut chunk = [0u8; 4096];
    let end = loop {
        if let Some(end) = json::value_end(&raw, 0) {
            break end;
        }
        match input.read(&mut chunk)? {
            0 => return Err("invalid hook input".into()),
            n => raw.extend_from_slice(&chunk[..n]),
        }
    };
    let members = json::members(&raw[..end]).ok_or("invalid hook input")?;
    let event = json::string_field(&members, "hook_event_name").ok_or("invalid hook input")?;
    let mut active = false;
    for (key, value) in &members {
        if json::names(key, "stop_hook_active") && *value != b"null" {
            active = match *value {
                b"true" => true,
                b"false" => false,
                _ => return Err("invalid hook input".into()),
            };
        }
    }
    if !matches!(event.as_str(), "Stop" | "SessionStart") || active {
        return crate::print(b"{}\n");
    }
    http.limit(std::time::Duration::from_secs(2));
    let mut emitted = false;
    let done = deliver(http, path, p, |message| {
        emitted = true;
        let out = if event == "Stop" {
            json::object(&[
                ("decision", json::quote("block")),
                ("reason", json::quote(message)),
            ])
        } else {
            json::object(&[(
                "hookSpecificOutput",
                json::object(&[
                    ("additionalContext", json::quote(message)),
                    ("hookEventName", json::quote("SessionStart")),
                ]),
            )])
        };
        crate::print((out + "\n").as_bytes())
    });
    if let Err(e) = done {
        if e.downcast_ref::<Occupied>().is_none() {
            eprintln!("OpenAgentInbox deferred: {e}");
        }
    }
    if !emitted {
        crate::print(b"{}\n")?;
    }
    Ok(())
}

/// A wake that did not reach the harness, by one of a closed set of reasons: the exit status a wake
/// command ends with to say why.
fn refusal(outcome: &Result<()>) -> Option<&'static str> {
    let e = outcome.as_ref().err()?;
    if let Some(r) = e.downcast_ref::<crate::tmux::WakeRefusal>() {
        return Some(r.0);
    }
    match e.downcast_ref::<WakeExit>()?.0? {
        3 => Some("no-session"),
        4 => Some("busy"),
        7 => Some("blocked"),
        8 => Some("not-submitted"),
        _ => None,
    }
}

/// A busy harness is expected to come back; the other reasons need attention sooner.
fn report_after(reason: &str) -> i64 {
    if reason == "busy" {
        30 * 60
    } else {
        3 * 60
    }
}

/// Records the outcome of one wake. An episode starts at the first refusal and ends only with a
/// delivered wake. Time counts from its start against the limit of the current reason, and a reason is
/// reported when it differs from the one last reported.
fn track_wake(
    http: &Http,
    path: &Path,
    p: &files::Profile,
    now: i64,
    outcome: &Result<()>,
) -> Result<()> {
    let reason = refusal(outcome);
    if outcome.is_err() && reason.is_none() {
        return Ok(());
    }
    let (due, since) = state_at(path, |s| {
        let Some(reason) = reason else {
            s.stuck_since = 0;
            s.reported.clear();
            return Ok((false, 0));
        };
        if s.stuck_since == 0 {
            s.stuck_since = now;
        }
        Ok((
            s.reported != reason && now - s.stuck_since >= report_after(reason),
            s.stuck_since,
        ))
    })?;
    let Some(reason) = reason.filter(|_| due) else {
        return Ok(());
    };
    // A server without this route answers an error; the report is tried again later.
    let body = json::object(&[
        ("reason", json::quote(reason)),
        ("since", since.to_string()),
    ]);
    http.api(p, "wake-problem", Some(body), None)?;
    state_at(path, |s| {
        s.reported = reason.into();
        Ok(())
    })
}

const HEARTBEAT: std::time::Duration = std::time::Duration::from_secs(60);
const LONG_WAKE: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Runs a wake while telling the server once a minute that the listener is busy, and once, after half an
/// hour, that the wake has taken too long: a hung one would otherwise check in as busy for ever.
fn beat_while<T>(
    p: &files::Profile,
    ctl: Option<&crate::supervise::Ctl>,
    every: std::time::Duration,
    wake: impl FnOnce() -> T,
) -> T {
    let (done, ticks) = std::sync::mpsc::channel::<()>();
    let profile = p.clone();
    let ctl = ctl.cloned();
    // Not joined: a request in flight when the wake ends must not hold the turn.
    std::thread::spawn(move || {
        let Ok(http) = Http::new() else { return };
        let (start, mut told) = (std::time::Instant::now(), false);
        while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = ticks.recv_timeout(every) {
            let posted = http.api(
                &profile,
                "listener",
                Some(json::object(&[("mode", json::quote("busy"))])),
                None,
            );
            // A supervised agent stays connected through a long wake.
            if let Some(c) = &ctl {
                c.saw(&posted.map(|_| ()));
            }
            if !told && start.elapsed() >= LONG_WAKE {
                let since = seconds() - start.elapsed().as_secs() as i64;
                let body = json::object(&[
                    ("reason", json::quote("long-turn")),
                    ("since", since.to_string()),
                ]);
                told = http.api(&profile, "wake-problem", Some(body), None).is_ok();
            }
        }
    });
    let out = wake();
    drop(done);
    out
}

/// Whether a seat's notices are held back by its preferences or by the minute between notices.
fn held(s: &mut State, now: i64) -> bool {
    s.mode == "mute"
        || s.mode == "focus" && now < s.until
        || s.last != 0 && now < s.last + 60
        || s.first != 0 && !s.ready(now)
}

/// Keeps checking for new mail and wakes the harness with `wake` when there is some. Ends with an error
/// when the server refuses the credential; a signal ends the program.
fn listen(
    http: &Http,
    path: &Path,
    p: &files::Profile,
    wake: &dyn Fn(&str, &std::fs::File) -> Result<()>,
    ctl: Option<&crate::supervise::Ctl>,
    logs_wakes: bool,
) -> Result<()> {
    use std::time::{Duration, Instant};
    // Under a supervisor, a stop ends listening between two steps; a wake already running finishes.
    let stopping = || ctl.is_some_and(|c| c.stopping());
    let nap = |d: Duration| match ctl {
        Some(c) => c.pause(d),
        None => std::thread::sleep(d),
    };
    let heard = |r: &Result<()>| {
        if let Some(c) = ctl {
            c.saw(r);
        }
    };
    locked(&beside(path, ".notify.listener"), false, || {
        let mut delay = 1u64;
        let mut pending = false;
        let mut checked: Option<Instant> = None;
        let mut last_mode = String::new();
        let mut occupied = false;
        while !stopping() {
            let mut s = state_at(path, |v| Ok(v.clone()))?;
            let mut mode = s.mode.clone();
            if mode == "focus" && s.until <= seconds() {
                mode = "available".into();
            }
            if occupied && mode == "available" {
                mode = "busy".into();
            }
            if mode != last_mode || checked.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
                last_mode = mode.clone();
                checked = Some(Instant::now());
                let posted = http.api(
                    p,
                    "listener",
                    Some(json::object(&[("mode", json::quote(&mode))])),
                    None,
                );
                heard(&posted.map(|_| ()));
            }
            // Suppressed mail stays on the server. Preferences are rechecked locally without a hot
            // sequence of watch requests against an old cursor.
            if held(&mut s, seconds()) {
                nap(Duration::from_secs(3));
                continue;
            }
            let mut outcome: Result<()> = Ok(());
            if !pending {
                match http.api(
                    p,
                    &format!("watch?wait=50&after={}", s.delivered),
                    None,
                    None,
                ) {
                    Ok(raw) => match head_of(&raw) {
                        Ok((cursor, _)) => pending = cursor > s.delivered,
                        Err(e) => outcome = Err(e),
                    },
                    Err(e) => outcome = Err(e),
                }
                heard(&outcome);
            }
            // A stopping listener starts no new wake.
            if stopping() {
                break;
            }
            if outcome.is_ok() && pending {
                let mut attempted = false;
                outcome = locked_file(&beside(path, ".notify.turn"), false, |lease| {
                    deliver(http, path, p, |message| {
                        attempted = true;
                        beat_while(p, ctl, HEARTBEAT, || wake(message, lease))
                    })
                });
                if attempted {
                    checked = None; // say the current mode again after a wake
                    if let Err(e) = track_wake(http, path, p, seconds(), &outcome) {
                        eprintln!("{}: wake report: {e}", p.name);
                    }
                }
                occupied = outcome
                    .as_ref()
                    .err()
                    .is_some_and(|e| e.downcast_ref::<Occupied>().is_some());
                if occupied {
                    nap(Duration::from_secs(3));
                    continue;
                }
                pending = false;
            }
            match outcome {
                Err(e) => {
                    if matches!(crate::http::status_of(&e), Some(401 | 403)) {
                        return Err(e);
                    }
                    let text = format!("{}: {e}", p.name);
                    if !(logs_wakes && refusal(&Err(e)).is_some()) {
                        eprintln!("{text}");
                    }
                    nap(Duration::from_secs(delay));
                    delay = (2 * delay).min(60);
                }
                Ok(()) => delay = 1,
            }
        }
        Ok(())
    })
}

/// One agent's listener under a supervisor. The profile is read again at every start. A stop ends
/// listening and starts no new wake; an abort ends a wake that is still running.
pub fn listen_agent(
    home: &Path,
    name: &str,
    wake: &[String],
    ctl: &crate::supervise::Ctl,
) -> Result<()> {
    let path = crate::paths::config_dir(home)?
        .join("seats")
        .join(format!("{name}.json"));
    let p = files::read_profile(&path)?;
    if p.name != name {
        return Err("profile name differs from configured agent".into());
    }
    let http = Http::new()?;
    let args: Vec<&str> = wake.iter().map(String::as_str).collect();
    listen(
        &http,
        &path,
        &p,
        &|message, lease| {
            // A listener that is stopping starts no new wake.
            if ctl.stopping() {
                return Err("stopping".into());
            }
            command(&path, &p, &args, message, lease, Some(&ctl.abort))
        },
        Some(ctl),
        false,
    )
}

/// One line on stderr for a wake that `serve` made: the time, the agent and the outcome.
fn log_wake(name: &str, detail: &str, outcome: &Result<()>) {
    let mut what = match (refusal(outcome), outcome) {
        (Some(reason), _) => reason.to_string(),
        (None, Ok(())) => "submitted".to_string(),
        (None, Err(e)) => format!("failed: {}", crate::supervise::brief(e)),
    };
    if !detail.is_empty() {
        what = format!("{what} ({detail})");
    }
    eprintln!("{} {name} wake {what}", crate::text::rfc3339_utc(seconds()));
}

/// One agent's listener under `serve`: woken through the tmux session that carries its name, or
/// through the configured wake command.
pub fn serve_agent(
    home: &Path,
    name: &str,
    c: &crate::supervise::ServeConfig,
    tmux: &str,
    socket: &str,
    ctl: &crate::supervise::Ctl,
) -> Result<()> {
    let path = crate::paths::config_dir(home)?
        .join("seats")
        .join(format!("{name}.json"));
    let p = files::read_profile(&path)?;
    let http = Http::new()?;
    let args: Vec<&str> = c.wake.iter().map(String::as_str).collect();
    let pane = crate::tmux::Tmux {
        binary: tmux.into(),
        socket: socket.into(),
    };
    let timing = crate::tmux::Timing::default();
    listen(
        &http,
        &path,
        &p,
        &|message, lease| {
            // A listener that is stopping starts no new wake.
            if ctl.stopping() {
                return Err("stopping".into());
            }
            let (detail, outcome) = if args.is_empty() {
                pane.wake(
                    &crate::supervise::session_name(name),
                    message,
                    &timing,
                    Some(&ctl.abort),
                )
            } else {
                (
                    String::new(),
                    command(&path, &p, &args, message, lease, Some(&ctl.abort)),
                )
            };
            log_wake(name, &detail, &outcome);
            outcome
        },
        Some(ctl),
        true,
    )
}

/// The exact session of a managed seat: a UUID as Go's `uuid.Parse` reads one. That is the dashed form,
/// the same after `urn:uuid:` in any case, 38 bytes whose first is skipped (as in braces), or 32 digits.
pub(crate) fn session_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    let hex = |t: &[u8]| t.iter().all(u8::is_ascii_hexdigit);
    let b = match b.len() {
        32 => return hex(b),
        36 => b,
        38 => &b[1..37],
        45 if b[..9].eq_ignore_ascii_case(b"urn:uuid:") => &b[9..],
        _ => return false,
    };
    b.iter().enumerate().all(|(i, c)| match i {
        8 | 13 | 18 | 23 => *c == b'-',
        _ => c.is_ascii_hexdigit(),
    })
}

/// The commands that need no hook, harness or listener. None when `a` is another command.
pub fn run(
    http: &Http,
    path: &Path,
    p: &files::Profile,
    a: &[&str],
    stop: &crate::Stop,
) -> Result<Option<()>> {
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
        "run" => {
            if a.len() < 3 || a[1] != "--" {
                return help();
            }
            locked_file(&beside(path, ".notify.turn"), false, |lease| {
                self::command(path, p, &a[2..], "", lease, None)
            })?;
            Ok(Some(()))
        }
        "listen" => {
            stop.watching
                .store(true, std::sync::atomic::Ordering::SeqCst);
            if a.len() == 3 && matches!(a[1], "codex" | "claude") {
                if !session_uuid(a[2]) {
                    return Err("supply the managed seat\u{2019}s exact session UUID".into());
                }
                let resume = a[2];
                let claude = a[1] == "claude";
                listen(
                    http,
                    path,
                    p,
                    &|message, lease| {
                        let args: Vec<&str> = if claude {
                            vec!["claude", "--resume", resume, "-p", message]
                        } else {
                            vec!["codex", "exec", "resume", resume, message]
                        };
                        self::command(path, p, &args, message, lease, None)
                    },
                    None,
                    false,
                )?;
            } else if a.len() >= 3 && a[1] == "--" {
                listen(
                    http,
                    path,
                    p,
                    &|message, lease| self::command(path, p, &a[2..], message, lease, None),
                    None,
                    false,
                )?;
            } else {
                return help();
            }
            Ok(Some(()))
        }
        "hook" => {
            if a.len() != 1 {
                return help();
            }
            hook(http, path, p)?;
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
    #[test]
    fn a_lock_is_free_again_although_a_forked_child_still_has_the_descriptor() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("oai-fork-{}-{stamp}", std::process::id()));
        // As a child that another thread is starting does until it execs.
        let child = super::locked(&path, false, || {
            // SAFETY: the child calls only async-signal-safe functions.
            let child = unsafe { libc::fork() };
            if child == 0 {
                unsafe {
                    libc::sleep(30);
                    libc::_exit(0);
                }
            }
            assert!(child > 0);
            Ok(child)
        })
        .unwrap();
        let again = super::locked(&path, false, || Ok(()));
        // SAFETY: the process id is the child forked above, which has not been waited for.
        unsafe {
            libc::kill(child, libc::SIGKILL);
            libc::waitpid(child, std::ptr::null_mut(), 0);
        }
        std::fs::remove_file(&path).unwrap();
        again.unwrap();
    }

    #[test]
    fn a_seat_is_named_by_its_short_form_before_and_after_the_move() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let home = std::env::temp_dir().join(format!("oai-seat-{}-{stamp}", std::process::id()));
        let old = home.join(".config/openagentinbox/seats/a.json");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, "{}").unwrap();
        assert!(is_seat_profile(&home, &old, "a"));
        crate::paths::migrate(&home).unwrap();
        let moved = home.join(".config/ac.zeo/openagentinbox/seats/a.json");
        assert!(is_seat_profile(&home, &moved, "a"));
        assert!(is_seat_profile(&home, &old, "a"));
        assert!(!is_seat_profile(&home, &home.join("a.json"), "a"));
        // Two separate directories: the old place names another file.
        std::fs::remove_file(home.join(".config/openagentinbox")).unwrap();
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, "{}").unwrap();
        assert!(!is_seat_profile(&home, &old, "a"));
        std::fs::remove_dir_all(home).unwrap();
    }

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
    fn a_heartbeat_keeps_a_supervised_agent_connected() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut request = [0u8; 4096];
                let _ = stream.read(&mut request);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                );
            }
        });
        let p = files::Profile {
            origin,
            name: "writer".into(),
            token: "t".repeat(43),
            read_origin: String::new(),
        };
        let ctl = crate::supervise::Ctl::default();
        let every = std::time::Duration::from_millis(20);
        beat_while(&p, Some(&ctl), every, || {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !ctl.heard() && std::time::Instant::now() < end {
                std::thread::sleep(every);
            }
        });
        assert!(ctl.heard());
    }

    #[test]
    fn session_uuids() {
        let canonical = "123e4567-e89b-12d3-a456-426614174000";
        for good in [
            canonical.to_string(),
            canonical.replace('-', ""),
            format!("{{{canonical}}}"),
            format!("urn:uuid:{canonical}"),
            format!("URN:UUID:{canonical}"),
            format!("({canonical})"),
        ] {
            assert!(session_uuid(&good), "{good}");
        }
        for bad in [
            "",
            "123e4567",
            "123e4567-e89b-12d3-a456-42661417400",
            "123e4567e89b-12d3-a456-4266141740000",
            "g23e4567-e89b-12d3-a456-426614174000",
            "{123e4567-e89b-12d3-a456-426614174000",
            "{123e4567e89b12d3a456426614174000}",
            "urn:uuid:123e4567e89b12d3a456426614174000",
        ] {
            assert!(!session_uuid(bad), "{bad}");
        }
    }

    #[test]
    fn notices_are_held_as_the_preferences_say() {
        let mut s = State::new();
        assert!(!held(&mut s, 1000));
        s.mode = "mute".into();
        assert!(held(&mut s, 1000));
        s.mode = "focus".into();
        s.until = 2000;
        assert!(held(&mut s, 1000));
        // An ended focus no longer holds; with mail pending it is also ended in the state.
        assert!(!held(&mut s, 2000));
        s.first = 1500;
        assert!(!held(&mut s, 2000));
        assert_eq!(s.mode, "available");
        // A second notice inside a minute is held, a later one is not.
        s.last = 5000;
        assert!(held(&mut s, 5059));
        assert!(!held(&mut s, 5060));
        // A digest waits its interval from the first mail it saw.
        let mut d = State::new();
        d.mode = "digest".into();
        d.interval = 90;
        d.first = 100;
        assert!(held(&mut d, 189));
        assert!(!held(&mut d, 190));
    }

    #[test]
    fn only_listed_exit_statuses_are_refusals() {
        let exit = |code| -> Result<()> { Err(Box::new(WakeExit(Some(code)))) };
        assert_eq!(refusal(&exit(3)), Some("no-session"));
        assert_eq!(refusal(&exit(4)), Some("busy"));
        assert_eq!(refusal(&exit(7)), Some("blocked"));
        assert_eq!(refusal(&exit(8)), Some("not-submitted"));
        assert_eq!(refusal(&exit(1)), None);
        assert_eq!(refusal(&Ok(())), None);
        assert_eq!(report_after("busy"), 1800);
        assert_eq!(report_after("blocked"), 180);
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
