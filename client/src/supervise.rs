//! The configuration of `notify serve` and `notify supervise`, read the way the Go client reads it.
//! A configuration may name a command to run, so it must be a plain file, not a link, that belongs
//! to the user running it and that nobody else may write.

// The loops that use these come in the next commits.
#![allow(dead_code)]

use crate::{json, text, Result};
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

#[derive(Debug, Default, PartialEq)]
pub struct SuperviseConfig {
    pub wake: Vec<String>,
    pub agents: Vec<String>,
    pub onboard: Vec<String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct ServeConfig {
    /// A command that wakes any agent, used instead of tmux.
    pub wake: Vec<String>,
    /// The tmux program, and the sockets to look in, first match first.
    pub tmux: String,
    pub tmux_sockets: Vec<String>,
    /// Profiles this process leaves alone.
    pub skip: Vec<String>,
    /// Whether paired workspaces are watched for new agents. On unless false.
    pub onboard: Option<bool>,
}

/// The bytes of a private configuration file, after the checks above.
fn read_private(path: &Path) -> Result<Vec<u8>> {
    // Without O_NONBLOCK, opening a named pipe would wait for its writer.
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| format!("configuration must be a readable file, not a link: {e}"))?;
    let info = f.metadata()?;
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    if !info.is_file() || info.uid() != me {
        return Err("configuration must be a regular file owned by the user running it".into());
    }
    if info.mode() & 0o022 != 0 {
        return Err("configuration must be writable by its owner only (chmod 600)".into());
    }
    let mut raw = Vec::new();
    f.take(1 << 20).read_to_end(&mut raw)?;
    Ok(raw)
}

/// The members of exactly one JSON object, with nothing after it.
fn one_object(raw: &[u8]) -> Result<Vec<(String, &[u8])>> {
    let end = json::value_end(raw, 0).ok_or("configuration: invalid JSON")?;
    if raw[end..].iter().any(|c| !b" \t\r\n".contains(c)) {
        return Err("configuration: unexpected data after the object".into());
    }
    json::members(&raw[..end]).ok_or_else(|| "configuration: invalid JSON".into())
}

/// Go's strict decoder: a member the configuration does not define is refused.
fn only_known(members: &[(String, &[u8])], known: &[&str]) -> Result<()> {
    for (key, _) in members {
        if !known.iter().any(|k| json::names(key, k)) {
            return Err(format!("configuration: unknown field {key:?}").into());
        }
    }
    Ok(())
}

/// A list of strings; absent or null is empty, anything else is refused.
fn string_list(members: &[(String, &[u8])], field: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for (key, raw) in members {
        if json::names(key, field) && *raw != b"null" {
            out = json::elements(raw)
                .ok_or("configuration: expected a list of strings")?
                .into_iter()
                .map(|e| json::text(e).ok_or("configuration: expected a list of strings"))
                .collect::<std::result::Result<_, _>>()?;
        }
    }
    Ok(out)
}

fn absolute(path: &str) -> bool {
    path.starts_with('/')
}

pub fn parse_supervise(raw: &[u8]) -> Result<SuperviseConfig> {
    let members = one_object(raw)?;
    only_known(&members, &["wake", "agents", "onboard"])?;
    let c = SuperviseConfig {
        wake: string_list(&members, "wake")?,
        agents: string_list(&members, "agents")?,
        onboard: string_list(&members, "onboard")?,
    };
    if c.agents.is_empty() && c.onboard.is_empty() {
        return Err("configuration names no agents and no onboarding workspace".into());
    }
    if !c.agents.is_empty() && !c.wake.first().is_some_and(|w| absolute(w)) {
        return Err("configuration: wake must start with an absolute path".into());
    }
    let mut seen: Vec<&str> = Vec::new();
    for name in &c.agents {
        if !text::safe_name(name) || seen.contains(&name.as_str()) {
            return Err(format!("configuration: invalid or repeated agent {name:?}").into());
        }
        seen.push(name);
    }
    for origin in &c.onboard {
        if !text::valid_origin(origin) || seen.contains(&origin.as_str()) {
            return Err(format!("configuration: invalid or repeated workspace {origin:?}").into());
        }
        seen.push(origin);
    }
    Ok(c)
}

pub fn read_supervise(path: &Path) -> Result<SuperviseConfig> {
    parse_supervise(&read_private(path)?)
}

pub fn parse_serve(raw: &[u8]) -> Result<ServeConfig> {
    let members = one_object(raw)?;
    only_known(
        &members,
        &["wake", "tmux", "tmux_sockets", "skip", "onboard"],
    )?;
    let mut onboard = None;
    for (key, value) in &members {
        if json::names(key, "onboard") && *value != b"null" {
            onboard = Some(match *value {
                b"true" => true,
                b"false" => false,
                _ => return Err("configuration: onboard must be true or false".into()),
            });
        }
    }
    let c = ServeConfig {
        wake: string_list(&members, "wake")?,
        tmux: json::string_field(&members, "tmux").ok_or("configuration: tmux must be a string")?,
        tmux_sockets: string_list(&members, "tmux_sockets")?,
        skip: string_list(&members, "skip")?,
        onboard,
    };
    for path in c.tmux_sockets.iter().chain(std::iter::once(&c.tmux)) {
        if !path.is_empty() && !absolute(path) {
            return Err(format!("configuration: {path:?} must be an absolute path").into());
        }
    }
    if c.wake.first().is_some_and(|w| !absolute(w)) {
        return Err("configuration: wake must start with an absolute path".into());
    }
    Ok(c)
}

/// Without the file every profile is woken through the tmux session that carries its name.
pub fn read_serve(path: &Path) -> Result<ServeConfig> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ServeConfig::default()),
        _ => parse_serve(&read_private(path)?),
    }
}

// ---- Tasks: one listener or onboarding watcher each, restarted when it ends. ----

use crate::notify::Occupied;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a stopping supervisor lets running wakes finish. A service manager usually allows 20
/// seconds before it kills.
pub const DRAIN_FOR: Duration = Duration::from_secs(15);
/// How soon to try again for an agent that another listener still holds.
pub const BUSY_RETRY: Duration = Duration::from_secs(3);
/// An agent counts as connected while a request of its own has succeeded this recently. An idle
/// listener asks at least once a minute.
pub const CONNECTED_FOR: Duration = Duration::from_secs(150);

/// One line of an error, at most 200 bytes.
pub fn brief(e: &dyn std::fmt::Display) -> String {
    let s = e
        .to_string()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if s.len() <= 200 {
        return s;
    }
    let mut end = 200;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

#[derive(Default)]
struct Seen {
    last_ok: Option<Instant>,
    last_err: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct TaskStatus {
    pub connected: bool,
    /// Seconds since the last success, if there was one.
    pub last_ok_ago: Option<u64>,
    pub error: String,
}

/// What a running task is told, and how it tells what it heard. `stop` ends listening; `abort` also
/// ends a wake that is still running, which loses the record that its notice was delivered, so it
/// comes only after the drain.
#[derive(Clone, Default)]
pub struct Ctl {
    pub stop: Arc<AtomicBool>,
    pub abort: Arc<AtomicBool>,
    seen: Arc<Mutex<Seen>>,
}

impl Ctl {
    /// The outcome of one server request made for this task.
    pub fn saw(&self, outcome: &crate::Result<()>) {
        let mut s = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        match outcome {
            Ok(()) => {
                s.last_ok = Some(Instant::now());
                s.last_err.clear();
            }
            Err(e) => s.last_err = brief(e),
        }
    }

    /// Whether a request of this task has succeeded since it started.
    #[cfg(test)]
    pub fn heard(&self) -> bool {
        let s = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        s.last_ok.is_some()
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Sleeps for `d`, or until the task is told to stop.
    pub fn pause(&self, d: Duration) {
        let end = Instant::now() + d;
        while !self.stopping() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50).min(end - Instant::now()));
        }
    }
}

pub struct Task {
    ctl: Ctl,
    done: Arc<AtomicBool>,
    spec: String,
    draining: bool,
}

/// Starts one task: its name, and the handle it is told to stop by.
pub type Run = Arc<dyn Fn(&str, &Ctl) -> crate::Result<()> + Send + Sync>;

/// Runs one listener or watcher and starts it again when it ends. `restart_after` is the first delay
/// between runs; it doubles up to a minute and starts over after a run that lasted a minute.
fn start_task(
    label: String,
    name: String,
    spec: String,
    run: Run,
    restart_after: Duration,
) -> Task {
    let ctl = Ctl {
        stop: Arc::default(),
        abort: Arc::default(),
        seen: Arc::default(),
    };
    let done = Arc::new(AtomicBool::new(false));
    let (c, d) = (ctl.clone(), done.clone());
    std::thread::spawn(move || {
        let mut delay = restart_after;
        while !c.stopping() {
            let started = Instant::now();
            // One agent's fault must not end the others.
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&name, &c)))
                .unwrap_or_else(|_| Err("panic".into()));
            {
                let mut s = c.seen.lock().unwrap_or_else(|p| p.into_inner());
                // A stopped task is not connected, whatever it heard before.
                s.last_ok = None;
                if let Err(e) = &outcome {
                    s.last_err = brief(e);
                }
            }
            if c.stopping() {
                break;
            }
            if outcome
                .as_ref()
                .err()
                .is_some_and(|e| e.downcast_ref::<Occupied>().is_some())
            {
                c.pause(BUSY_RETRY);
                continue;
            }
            if started.elapsed() > Duration::from_secs(60) {
                delay = restart_after;
            }
            let why = match &outcome {
                Ok(()) => "ended".to_string(),
                Err(e) => e.to_string(),
            };
            eprintln!("{label} stopped: {why}; restarting in {delay:?}");
            c.pause(delay);
            delay = (2 * delay).min(Duration::from_secs(60));
        }
        d.store(true, Ordering::SeqCst);
    });
    Task {
        ctl,
        done,
        spec,
        draining: false,
    }
}

impl Task {
    pub fn report(&self) -> TaskStatus {
        if self.draining {
            return TaskStatus {
                error: "finishing before it restarts".into(),
                ..Default::default()
            };
        }
        let s = self.ctl.seen.lock().unwrap_or_else(|p| p.into_inner());
        TaskStatus {
            connected: s.last_ok.is_some_and(|t| t.elapsed() < CONNECTED_FOR),
            last_ok_ago: s.last_ok.map(|t| t.elapsed().as_secs()),
            error: s.last_err.clone(),
        }
    }

    pub fn finished(&self) -> bool {
        self.done.load(Ordering::SeqCst)
    }
}

/// Moves tasks towards what is wanted without waiting for any of them. A task that is no longer
/// wanted, or whose spec changed, stops listening and finishes the wake it is in; its replacement
/// starts only after it has ended.
pub fn reconcile(
    tasks: &mut HashMap<String, Task>,
    kind: &str,
    wanted: &[String],
    spec: &dyn Fn(&str) -> String,
    run: &Run,
) {
    for (name, t) in tasks.iter_mut() {
        if !t.draining && (!wanted.contains(name) || t.spec != spec(name)) {
            t.draining = true;
            t.ctl.stop.store(true, Ordering::SeqCst);
        }
    }
    tasks.retain(|_, t| !(t.draining && t.finished()));
    for name in wanted {
        if !tasks.contains_key(name) {
            let task = start_task(
                format!("{kind} {name}"),
                name.clone(),
                spec(name),
                run.clone(),
                Duration::from_secs(1),
            );
            tasks.insert(name.clone(), task);
        }
    }
}

/// Gives running wakes `drain` to finish, then ends them. A task that still does not return, for one
/// because another process holds a lock it waits for, is left to end with the process, which
/// releases its locks.
pub fn stop_all(tasks: Vec<Task>, drain: Duration) {
    for t in &tasks {
        t.ctl.stop.store(true, Ordering::SeqCst);
    }
    let wait = |limit: Duration| {
        let end = Instant::now() + limit;
        while Instant::now() < end && !tasks.iter().all(Task::finished) {
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    wait(drain);
    for t in &tasks {
        t.ctl.abort.store(true, Ordering::SeqCst);
    }
    wait(Duration::from_secs(1));
}

// ---- serve: what one look at the host finds. ----

use crate::files::Profile;
use sha2::{Digest, Sha256};

/// The tmux session that carries an agent's name.
pub fn session_name(agent: &str) -> String {
    agent.replace('.', "_")
}

/// One file of the seats directory: its name and what reading it gave.
pub struct SeatFile {
    pub file_name: String,
    pub profile: std::result::Result<Profile, String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Discovered {
    pub agents: Vec<String>,
    /// What makes a listener start again when it changes.
    pub spec: HashMap<String, String>,
    pub socket: HashMap<String, String>,
    /// Profiles that are not watched, and why.
    pub idle: HashMap<String, String>,
}

/// Decides which profiles are watched and how each is woken. `tmux` is the tmux program found or
/// configured ("" for none); `found` maps a session name to the sockets that have it, in order.
pub fn discover(
    files: &[SeatFile],
    c: &ServeConfig,
    tmux: &str,
    found: &HashMap<String, Vec<String>>,
) -> Discovered {
    let mut d = Discovered::default();
    let readable = |f: &SeatFile| -> Option<(String, Profile)> {
        let name = f.file_name.strip_suffix(".json")?;
        if !text::safe_name(name) {
            return None;
        }
        match &f.profile {
            Ok(p) => Some((name.to_string(), p.clone())),
            Err(_) => None,
        }
    };
    // Two profiles that would be woken through one session name: neither is, until one of them is
    // skipped.
    let mut claimed: HashMap<String, usize> = HashMap::new();
    for f in files {
        if let Some((name, p)) = readable(f) {
            if !c.skip.contains(&name) && p.name == name {
                *claimed.entry(session_name(&name)).or_default() += 1;
            }
        }
    }
    for f in files {
        let Some(name) = f
            .file_name
            .strip_suffix(".json")
            .filter(|n| text::safe_name(n))
        else {
            continue;
        };
        let name = name.to_string();
        if c.skip.contains(&name) {
            d.idle.insert(name, "skipped by the configuration".into());
            continue;
        }
        let p = match &f.profile {
            Ok(p) => p,
            Err(e) => {
                d.idle
                    .insert(name, format!("unusable profile: {}", brief(e)));
                continue;
            }
        };
        if p.name != name {
            d.idle
                .insert(name, "profile name differs from its file name".into());
            continue;
        }
        // A changed profile or target restarts the listener.
        let digest = Sha256::digest(format!("{}\0{}", p.origin, p.token));
        let mut spec: Vec<String> = vec![digest.iter().map(|b| format!("{b:02x}")).collect()];
        if !c.wake.is_empty() {
            spec.extend(c.wake.iter().cloned());
        } else {
            let on = found
                .get(&session_name(&name))
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            // Watching it would tell the server that mail can reach it.
            let why = if tmux.is_empty() {
                Some("tmux was not found and no wake command is configured")
            } else if claimed.get(&session_name(&name)).copied().unwrap_or(0) > 1 {
                Some("another profile has the same tmux session name; skip one of them")
            } else if on.is_empty() {
                Some("no tmux session with its name")
            } else if on.len() > 1 && c.tmux_sockets.is_empty() {
                Some("a session with its name is on more than one socket; list tmux_sockets in order")
            } else {
                None
            };
            if let Some(why) = why {
                d.idle.insert(name, why.into());
                continue;
            }
            d.socket.insert(name.clone(), on[0].clone());
            spec.push(tmux.into());
            spec.push(on[0].clone());
        }
        d.spec.insert(name.clone(), spec.join("\0"));
        d.agents.push(name);
    }
    d
}

// ---- The status file a running process writes, and the report that reads it. ----

use std::collections::BTreeMap;
use std::path::PathBuf;

/// What a status file says. Maps are ordered by name, as Go's encoder orders them.
#[derive(Debug, Default, PartialEq)]
pub struct StatusFile {
    pub updated: i64,
    pub pid: u32,
    pub config_error: String,
    pub agents: BTreeMap<String, FileTask>,
    /// Profiles that are not watched, and why (`serve` only).
    pub idle: BTreeMap<String, String>,
    pub onboard: BTreeMap<String, FileTask>,
}

#[derive(Debug, Default, PartialEq, Clone)]
pub struct FileTask {
    pub connected: bool,
    /// Unix time of the last success; 0 for none.
    pub last_ok: i64,
    pub error: String,
}

impl FileTask {
    /// A running task's status, with the time written as a Unix time.
    pub fn from_status(t: &TaskStatus, now: i64) -> Self {
        FileTask {
            connected: t.connected,
            last_ok: t.last_ok_ago.map_or(0, |ago| now - ago as i64),
            error: t.error.clone(),
        }
    }

    fn encode(&self) -> String {
        let mut fields = vec![("connected", self.connected.to_string())];
        if self.last_ok != 0 {
            fields.push(("last_ok", self.last_ok.to_string()));
        }
        if !self.error.is_empty() {
            fields.push(("error", json::quote(&self.error)));
        }
        json::object(&fields)
    }

    fn decode(raw: &[u8]) -> Option<Self> {
        let m = json::members(raw)?;
        let mut t = FileTask::default();
        for (key, value) in &m {
            if json::names(key, "connected") && *value != b"null" {
                t.connected = match *value {
                    b"true" => true,
                    b"false" => false,
                    _ => return None,
                };
            } else if json::names(key, "last_ok") && *value != b"null" {
                t.last_ok = std::str::from_utf8(value).ok()?.parse().ok()?;
            }
        }
        t.error = json::string_field(&m, "error")?;
        Some(t)
    }
}

fn map_of<T>(m: &BTreeMap<String, T>, each: impl Fn(&T) -> String) -> String {
    let pairs: Vec<(&str, String)> = m.iter().map(|(k, v)| (k.as_str(), each(v))).collect();
    json::object(&pairs)
}

impl StatusFile {
    /// The same fields as the Go status file: `idle` only for `serve`.
    pub fn encode(&self, with_idle: bool) -> String {
        let mut fields = vec![
            ("updated", self.updated.to_string()),
            ("pid", self.pid.to_string()),
        ];
        if !self.config_error.is_empty() {
            fields.push(("config_error", json::quote(&self.config_error)));
        }
        fields.push(("agents", map_of(&self.agents, FileTask::encode)));
        if with_idle {
            fields.push(("idle", map_of(&self.idle, |v| json::quote(v))));
        }
        fields.push(("onboard", map_of(&self.onboard, FileTask::encode)));
        json::object(&fields) + "\n"
    }

    pub fn decode(raw: &[u8]) -> Result<Self> {
        let bad = || "invalid status file";
        let m = json::members(raw).ok_or_else(bad)?;
        let mut s = StatusFile::default();
        let tasks = |raw: &[u8]| -> Result<BTreeMap<String, FileTask>> {
            if raw == b"null" {
                return Ok(BTreeMap::new());
            }
            json::members(raw)
                .ok_or_else(bad)?
                .into_iter()
                .map(|(k, v)| Ok((k, FileTask::decode(v).ok_or_else(bad)?)))
                .collect()
        };
        for (key, value) in &m {
            if json::names(key, "updated") && *value != b"null" {
                s.updated = std::str::from_utf8(value)
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .ok_or_else(bad)?;
            } else if json::names(key, "pid") && *value != b"null" {
                s.pid = std::str::from_utf8(value)
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .ok_or_else(bad)?;
            } else if json::names(key, "agents") {
                s.agents = tasks(value)?;
            } else if json::names(key, "onboard") {
                s.onboard = tasks(value)?;
            } else if json::names(key, "idle") && *value != b"null" {
                s.idle = json::members(value)
                    .ok_or_else(bad)?
                    .into_iter()
                    .map(|(k, v)| Ok((k, json::text(v).ok_or_else(bad)?)))
                    .collect::<Result<_>>()?;
            }
        }
        s.config_error = json::string_field(&m, "config_error").ok_or_else(bad)?;
        Ok(s)
    }
}

/// Writes the status whole: a new file beside it, then a rename, so a reader never sees half of one.
pub fn write_status(path: &std::path::Path, content: &str) -> Result<()> {
    let dir = crate::files::parent(path);
    let temporary = crate::files::Temporary::write(
        &crate::paths::writable(&dir)?,
        ".supervise-",
        content.as_bytes(),
        false,
    )?;
    std::fs::rename(&temporary.path, path)?;
    Ok(())
}

/// A status older than this says nothing about a process that may be hung.
pub const STATUS_FRESH: i64 = 30;

fn report_object(fields: &[(&str, String)]) -> String {
    json::object(fields) + "\n"
}

fn count_json(label: &str, total: usize, connected: usize) -> String {
    json::object(&[
        (label, total.to_string()),
        ("connected", connected.to_string()),
    ])
}

fn reasons(m: &BTreeMap<String, String>) -> String {
    map_of(m, |v| json::quote(v))
}

/// Compares what is configured with what the running supervisor last wrote. The report is printed
/// even when it is not good; the flag says whether everything configured is connected.
pub fn supervise_report(c: &SuperviseConfig, s: &StatusFile, now: i64) -> Result<(String, bool)> {
    if now - s.updated > STATUS_FRESH {
        return Err("supervisor is not responding: its status is old".into());
    }
    let mut disconnected = BTreeMap::new();
    let mut count = |wanted: &[String], have: &BTreeMap<String, FileTask>| {
        let mut connected = 0;
        for name in wanted {
            match have.get(name) {
                Some(t) if t.connected => connected += 1,
                None => {
                    disconnected.insert(name.clone(), "not started".to_string());
                }
                Some(t) if !t.error.is_empty() => {
                    disconnected.insert(name.clone(), t.error.clone());
                }
                Some(_) => {
                    disconnected.insert(name.clone(), "no answer from the server yet".to_string());
                }
            }
        }
        connected
    };
    let agents = count(&c.agents, &s.agents);
    let onboarding = count(&c.onboard, &s.onboard);
    let mut fields = vec![("agents", count_json("configured", c.agents.len(), agents))];
    if !s.config_error.is_empty() {
        fields.push(("config_error", json::quote(&s.config_error)));
    }
    fields.push(("disconnected", reasons(&disconnected)));
    fields.push((
        "onboarding",
        count_json("configured", c.onboard.len(), onboarding),
    ));
    fields.push(("pid", s.pid.to_string()));
    Ok((
        report_object(&fields),
        disconnected.is_empty() && s.config_error.is_empty(),
    ))
}

/// The same for `serve`, which has no list of what is configured: it reports what it watches.
pub fn serve_report(s: &StatusFile, now: i64) -> Result<(String, bool)> {
    if now - s.updated > STATUS_FRESH {
        return Err("notify serve is not responding: its status is old".into());
    }
    let mut disconnected = BTreeMap::new();
    let mut count = |tasks: &BTreeMap<String, FileTask>| {
        let mut connected = 0;
        for (name, t) in tasks {
            if t.connected {
                connected += 1;
            } else if !t.error.is_empty() {
                disconnected.insert(name.clone(), t.error.clone());
            } else {
                disconnected.insert(name.clone(), "no answer from the server yet".to_string());
            }
        }
        (tasks.len(), connected)
    };
    let (agents, agents_up) = count(&s.agents);
    let (watchers, watchers_up) = count(&s.onboard);
    let mut fields = vec![("agents", count_json("watched", agents, agents_up))];
    if !s.config_error.is_empty() {
        fields.push(("config_error", json::quote(&s.config_error)));
    }
    fields.push(("disconnected", reasons(&disconnected)));
    fields.push(("not_watched", reasons(&s.idle)));
    fields.push(("onboarding", count_json("watched", watchers, watchers_up)));
    fields.push(("pid", s.pid.to_string()));
    Ok((
        report_object(&fields),
        disconnected.is_empty() && s.config_error.is_empty(),
    ))
}

/// The path of a status file: the configuration's path, or serve's base, with `.status`.
pub fn status_path(base: &str) -> PathBuf {
    PathBuf::from(format!("{base}.status"))
}

// ---- The supervisor: one process keeps every listener of a host. ----

use std::path::PathBuf as Buf;

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Runs `run` while holding the lock at `path`. A status command takes the lock for an instant to see
/// whether it is held, so this tries for a moment before concluding that another such process runs.
pub fn hold_alone<T>(path: &Path, stop: &AtomicBool, run: impl FnOnce() -> Result<T>) -> Result<T> {
    let mut run = Some(run);
    let end = Instant::now() + Duration::from_secs(1);
    loop {
        let e = match crate::notify::locked(path, false, || (run.take().expect("run once"))()) {
            Ok(v) => return Ok(v),
            Err(e) => e,
        };
        let occupied = e.downcast_ref::<Occupied>().is_some();
        if run.is_none() || !occupied || stop.load(Ordering::SeqCst) || Instant::now() > end {
            return Err(e);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether another process holds the lock at `path`. Only a running process holds it, however recent
/// its status is.
pub fn is_running(path: &Path) -> Result<bool> {
    match crate::notify::locked(path, false, || Ok(())) {
        Ok(()) => Ok(false),
        Err(e) if e.downcast_ref::<Occupied>().is_some() => Ok(true),
        Err(e) => Err(e),
    }
}

/// Starts one agent's listener with the wake command of the configuration it was started under.
pub type AgentRun = Arc<dyn Fn(&str, &[String], &Ctl) -> Result<()> + Send + Sync>;

fn sleep_until_stopped(stop: &AtomicBool, d: Duration) {
    let end = Instant::now() + d;
    while !stop.load(Ordering::SeqCst) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20).min(end - Instant::now()));
    }
}

/// Keeps a listener for every configured agent and a watcher for every workspace until `stop`, which
/// a signal sets. The configuration is read again every `every`; an unreadable edit keeps the last
/// good one running. Ends after the drain.
pub fn supervise(
    config_path: &Path,
    stop: &AtomicBool,
    agent: AgentRun,
    onboard: Run,
    every: Duration,
) -> Result<()> {
    let mut config = read_supervise(config_path)?;
    let lock = Buf::from(format!("{}.lock", config_path.display()));
    let status = status_path(&config_path.to_string_lossy());
    hold_alone(&lock, stop, || {
        // A status left by an earlier run says nothing about this one.
        match std::fs::remove_file(&status) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        let (mut agents, mut watchers): (HashMap<String, Task>, HashMap<String, Task>) =
            Default::default();
        let (mut config_error, mut reported) = (String::new(), String::new());
        while !stop.load(Ordering::SeqCst) {
            match read_supervise(config_path) {
                Ok(next) => {
                    config = next;
                    config_error.clear();
                }
                Err(e) => config_error = brief(&e),
            }
            if config_error != reported && !config_error.is_empty() {
                eprintln!("{config_error}");
            }
            reported = config_error.clone();
            let wake = config.wake.clone();
            let spec = wake.join("\0");
            let start: Run = {
                let agent = agent.clone();
                Arc::new(move |name, ctl| agent(name, &wake, ctl))
            };
            reconcile(
                &mut agents,
                "agent",
                &config.agents,
                &|_| spec.clone(),
                &start,
            );
            reconcile(
                &mut watchers,
                "onboarding",
                &config.onboard,
                &|_| String::new(),
                &onboard,
            );
            let now = unix_now();
            let file = StatusFile {
                updated: now,
                pid: std::process::id(),
                config_error: config_error.clone(),
                agents: agents
                    .iter()
                    .map(|(k, t)| (k.clone(), FileTask::from_status(&t.report(), now)))
                    .collect(),
                idle: Default::default(),
                onboard: watchers
                    .iter()
                    .map(|(k, t)| (k.clone(), FileTask::from_status(&t.report(), now)))
                    .collect(),
            };
            if let Err(e) = write_status(&status, &file.encode(false)) {
                eprintln!("status: {e}");
            }
            sleep_until_stopped(stop, every);
        }
        stop_all(
            agents.into_values().chain(watchers.into_values()).collect(),
            DRAIN_FOR,
        );
        Ok(())
    })
}

/// What `notify supervise status CONFIG` prints and returns: the report, and whether it is good.
pub fn supervise_status(config_path: &Path) -> Result<(String, bool)> {
    let config = read_supervise(config_path)?;
    if !is_running(&Buf::from(format!("{}.lock", config_path.display())))? {
        return Err("supervisor is not running".into());
    }
    let raw = std::fs::read(status_path(&config_path.to_string_lossy()))
        .map_err(|e| format!("no supervisor status: {e}"))?;
    supervise_report(&config, &StatusFile::decode(&raw)?, unix_now())
}

// ---- serve: one process wakes every agent configured for a user on a host. ----

/// The directory under `home` that holds the profiles `serve` looks at.
pub fn seats_dir(home: &Path) -> Result<Buf> {
    Ok(crate::paths::config_dir(home)?.join("seats"))
}

/// `serve`'s files: the configuration, status and lock all start with this.
pub fn serve_base(home: &Path) -> Result<Buf> {
    Ok(crate::paths::config_dir(home)?.join("serve"))
}

/// The seat files of a directory, in file-name order, each read as a profile.
pub fn read_seat_files(dir: &Path) -> Result<Vec<SeatFile>> {
    let mut names: Vec<String> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    names.sort();
    Ok(names
        .into_iter()
        .map(|file_name| {
            let profile =
                crate::files::read_profile(&dir.join(&file_name)).map_err(|e| e.to_string());
            SeatFile { file_name, profile }
        })
        .collect())
}

/// The paired workspaces whose host file belongs where it is: `hosts/*/host.json` with an origin whose
/// own path it is.
pub fn paired_origins(home: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let Ok(dir) = crate::paths::config_dir(home) else {
        return found;
    };
    let Ok(entries) = std::fs::read_dir(dir.join("hosts")) else {
        return found;
    };
    let mut paths: Vec<Buf> = entries
        .flatten()
        .map(|e| e.path().join("host.json"))
        .collect();
    paths.sort();
    for path in paths {
        if let Ok(p) = crate::files::read_profile(&path) {
            if crate::host::path(home, &p.origin).is_ok_and(|own| own == path) {
                found.push(p.origin);
            }
        }
    }
    found
}

/// Wakes one agent through the tmux session that carries its name, or through the configured command.
pub type ServeAgentRun =
    Arc<dyn Fn(&str, &ServeConfig, &str, &str, &Ctl) -> Result<()> + Send + Sync>;

/// `serve` until `stop`. The configuration (optional) and the profiles are looked at again every
/// `every`; a profile that appears or goes starts or ends its listener, and one whose profile, wake
/// target or socket changed starts again. An unreadable configuration keeps the last good one.
pub fn serve(
    home: &Path,
    stop: &AtomicBool,
    agent: ServeAgentRun,
    onboard: Run,
    every: Duration,
) -> Result<()> {
    let base = serve_base(home)?;
    let (config_path, lock, status) = (
        Buf::from(format!("{}.json", base.display())),
        Buf::from(format!("{}.lock", base.display())),
        Buf::from(format!("{}.status", base.display())),
    );
    if let Some(dir) = base.parent() {
        crate::files::private_dir(dir)?;
    }
    let mut config = read_serve(&config_path)?;
    hold_alone(&lock, stop, || {
        match std::fs::remove_file(&status) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        let (mut agents, mut watchers): (HashMap<String, Task>, HashMap<String, Task>) =
            Default::default();
        let mut listed: HashMap<String, Vec<String>> = HashMap::new();
        let mut reported = String::new();
        while !stop.load(Ordering::SeqCst) {
            let mut problem = String::new();
            match read_serve(&config_path) {
                Ok(next) => config = next,
                Err(e) => problem = brief(&e),
            }
            let mut current = ServeConfig {
                wake: config.wake.clone(),
                tmux: config.tmux.clone(),
                tmux_sockets: config.tmux_sockets.clone(),
                skip: config.skip.clone(),
                onboard: config.onboard,
            };
            if current.tmux.is_empty() {
                current.tmux = crate::tmux::find_tmux();
            }
            let mut idle = std::collections::BTreeMap::new();
            match seats_dir(home).and_then(|dir| read_seat_files(&dir)) {
                Err(e) => problem = brief(&e),
                Ok(files) => {
                    let found = if current.wake.is_empty() && !current.tmux.is_empty() {
                        let sockets = if current.tmux_sockets.is_empty() {
                            crate::tmux::user_sockets()
                        } else {
                            current.tmux_sockets.clone()
                        };
                        crate::tmux::sessions(&current.tmux, &sockets, &mut listed)
                    } else {
                        HashMap::new()
                    };
                    let d = discover(&files, &current, &current.tmux, &found);
                    let origins = if current.onboard != Some(false) {
                        paired_origins(home)
                    } else {
                        Vec::new()
                    };
                    let start: Run = {
                        let (agent, current, d_socket) = (
                            agent.clone(),
                            Arc::new(ServeConfig {
                                wake: current.wake.clone(),
                                tmux: current.tmux.clone(),
                                tmux_sockets: Vec::new(),
                                skip: Vec::new(),
                                onboard: None,
                            }),
                            d.socket.clone(),
                        );
                        Arc::new(move |name, ctl| {
                            agent(
                                name,
                                &current,
                                &current.tmux,
                                d_socket.get(name).map_or("", String::as_str),
                                ctl,
                            )
                        })
                    };
                    reconcile(
                        &mut agents,
                        "agent",
                        &d.agents,
                        &|name| d.spec.get(name).cloned().unwrap_or_default(),
                        &start,
                    );
                    reconcile(
                        &mut watchers,
                        "onboarding",
                        &origins,
                        &|_| String::new(),
                        &onboard,
                    );
                    idle = d.idle.into_iter().collect();
                }
            }
            if problem != reported && !problem.is_empty() {
                eprintln!("{problem}");
            }
            reported = problem.clone();
            let now = unix_now();
            let file = StatusFile {
                updated: now,
                pid: std::process::id(),
                config_error: problem,
                agents: agents
                    .iter()
                    .map(|(k, t)| (k.clone(), FileTask::from_status(&t.report(), now)))
                    .collect(),
                idle,
                onboard: watchers
                    .iter()
                    .map(|(k, t)| (k.clone(), FileTask::from_status(&t.report(), now)))
                    .collect(),
            };
            if let Err(e) = write_status(&status, &file.encode(true)) {
                eprintln!("status: {e}");
            }
            sleep_until_stopped(stop, every);
        }
        stop_all(
            agents.into_values().chain(watchers.into_values()).collect(),
            DRAIN_FOR,
        );
        Ok(())
    })
}

/// What `notify serve status` prints and returns.
pub fn serve_status(home: &Path) -> Result<(String, bool)> {
    let base = serve_base(home)?;
    if !is_running(&Buf::from(format!("{}.lock", base.display())))? {
        return Err("notify serve is not running".into());
    }
    let raw = std::fs::read(format!("{}.status", base.display()))
        .map_err(|e| format!("no status yet: {e}"))?;
    serve_report(&StatusFile::decode(&raw)?, unix_now())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory for one test, with a name no earlier run left behind.
    fn fresh_dir(name: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("oai-{name}-{}-{stamp}", std::process::id()))
    }

    fn seat(name: &str, origin: &str) -> SeatFile {
        let p = Profile {
            origin: origin.into(),
            name: name.into(),
            token: "t".repeat(43),
            read_origin: String::new(),
        };
        SeatFile {
            file_name: format!("{name}.json"),
            profile: Ok(p),
        }
    }

    fn sessions(pairs: &[(&str, &[&str])]) -> HashMap<String, Vec<String>> {
        pairs
            .iter()
            .map(|(n, s)| (n.to_string(), s.iter().map(|s| s.to_string()).collect()))
            .collect()
    }

    #[test]
    fn a_profile_is_watched_when_one_tmux_session_carries_its_name() {
        let files = [seat("a.b", "https://x.example")];
        let c = ServeConfig::default();
        let d = discover(&files, &c, "/usr/bin/tmux", &sessions(&[("a_b", &["/s1"])]));
        assert_eq!(d.agents, ["a.b"]);
        assert_eq!(d.socket["a.b"], "/s1");
        assert!(d.spec["a.b"].ends_with("\0/usr/bin/tmux\0/s1"));
        assert!(d.idle.is_empty());
    }

    #[test]
    fn a_profile_is_left_idle_with_a_reason() {
        let none = HashMap::new();
        let c = ServeConfig::default();
        let idle = |files: &[SeatFile], c: &ServeConfig, tmux: &str, found| {
            let d = discover(files, c, tmux, found);
            assert!(d.agents.is_empty());
            d.idle["a"].clone()
        };
        assert_eq!(
            idle(&[seat("a", "https://x.example")], &c, "", &none),
            "tmux was not found and no wake command is configured"
        );
        assert_eq!(
            idle(&[seat("a", "https://x.example")], &c, "/t", &none),
            "no tmux session with its name"
        );
        let two_sockets = sessions(&[("a", &["/1", "/2"])]);
        assert!(
            idle(&[seat("a", "https://x.example")], &c, "/t", &two_sockets)
                .contains("more than one socket")
        );
        let skipped = ServeConfig {
            skip: vec!["a".into()],
            ..Default::default()
        };
        assert_eq!(
            idle(&[seat("a", "https://x.example")], &skipped, "/t", &none),
            "skipped by the configuration"
        );
        let bad = SeatFile {
            file_name: "a.json".into(),
            profile: Err("invalid profile".into()),
        };
        assert_eq!(
            idle(&[bad], &c, "/t", &none),
            "unusable profile: invalid profile"
        );
        let wrong = SeatFile {
            file_name: "a.json".into(),
            profile: seat("b", "https://x.example").profile,
        };
        assert_eq!(
            idle(&[wrong], &c, "/t", &none),
            "profile name differs from its file name"
        );
    }

    #[test]
    fn two_profiles_for_one_session_name_are_both_idle_until_one_is_skipped() {
        let files = [
            seat("a.b", "https://x.example"),
            seat("a_b", "https://x.example"),
        ];
        let found = sessions(&[("a_b", &["/s"])]);
        let d = discover(&files, &ServeConfig::default(), "/t", &found);
        assert!(d.agents.is_empty());
        assert!(d.idle["a.b"].contains("same tmux session name"));
        let skip = ServeConfig {
            skip: vec!["a.b".into()],
            ..Default::default()
        };
        assert_eq!(discover(&files, &skip, "/t", &found).agents, ["a_b"]);
    }

    #[test]
    fn a_wake_command_replaces_tmux_and_a_changed_token_changes_the_spec() {
        let c = ServeConfig {
            wake: vec!["/bin/wake".into()],
            ..Default::default()
        };
        let one = discover(&[seat("a", "https://x.example")], &c, "", &HashMap::new());
        assert_eq!(one.agents, ["a"]);
        let mut other = seat("a", "https://x.example");
        other.profile.as_mut().unwrap().token = "u".repeat(43);
        let two = discover(&[other], &c, "", &HashMap::new());
        assert_ne!(one.spec["a"], two.spec["a"]);
        assert!(one.spec["a"].ends_with("\0/bin/wake"));
    }

    fn run_until_stopped(counter: Arc<Mutex<Vec<String>>>) -> Run {
        Arc::new(move |name, ctl| {
            counter.lock().unwrap().push(name.to_string());
            ctl.saw(&Ok(()));
            // Slow enough that a test can look at the task while it drains.
            while !ctl.stopping() {
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(())
        })
    }

    fn wait_for(mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !ok() {
            assert!(Instant::now() < end, "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn brief_is_one_short_line_on_a_character_boundary() {
        assert_eq!(brief(&"a\n  b\tc"), "a b c");
        let long = "é".repeat(150);
        let s = brief(&long);
        assert!(s.len() <= 200 && s.chars().all(|c| c == 'é'));
    }

    #[test]
    fn a_changed_spec_stops_the_task_and_starts_its_replacement_only_after_it_ended() {
        let starts = Arc::new(Mutex::new(Vec::new()));
        let run = run_until_stopped(starts.clone());
        let mut tasks = HashMap::new();
        let wanted = vec!["a".to_string()];
        reconcile(&mut tasks, "agent", &wanted, &|_| "one".into(), &run);
        wait_for(|| tasks["a"].report().connected);
        reconcile(&mut tasks, "agent", &wanted, &|_| "two".into(), &run);
        assert_eq!(tasks["a"].report().error, "finishing before it restarts");
        // Until the old one has ended, there is no second start.
        wait_for(|| {
            reconcile(&mut tasks, "agent", &wanted, &|_| "two".into(), &run);
            starts.lock().unwrap().len() == 2
        });
        assert_eq!(tasks["a"].spec, "two");
        stop_all(tasks.into_values().collect(), Duration::from_secs(2));
    }

    #[test]
    fn an_unwanted_task_is_stopped_and_dropped() {
        let run = run_until_stopped(Arc::default());
        let mut tasks = HashMap::new();
        reconcile(
            &mut tasks,
            "agent",
            &["a".to_string()],
            &|_| String::new(),
            &run,
        );
        wait_for(|| tasks["a"].report().connected);
        wait_for(|| {
            reconcile(&mut tasks, "agent", &[], &|_| String::new(), &run);
            tasks.is_empty()
        });
    }

    #[test]
    fn a_panic_ends_one_run_not_the_task() {
        let calls = Arc::new(Mutex::new(0));
        let c = calls.clone();
        let run: Run = Arc::new(move |_, ctl| {
            let n = {
                let mut n = c.lock().unwrap();
                *n += 1;
                *n
            };
            if n == 1 {
                panic!("boom");
            }
            ctl.saw(&Ok(()));
            while !ctl.stopping() {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        });
        let task = start_task(
            "agent a".into(),
            "a".into(),
            String::new(),
            run,
            Duration::from_millis(10),
        );
        wait_for(|| task.report().connected);
        assert_eq!(*calls.lock().unwrap(), 2);
        stop_all(vec![task], Duration::from_secs(2));
    }

    #[test]
    fn stop_all_aborts_what_does_not_drain() {
        let run: Run = Arc::new(|_, ctl| {
            // A wake that ignores the stop and ends only when aborted.
            while !ctl.abort.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        });
        let task = start_task(
            "agent a".into(),
            "a".into(),
            String::new(),
            run,
            Duration::from_millis(10),
        );
        let done = task.done.clone();
        stop_all(vec![task], Duration::from_millis(100));
        wait_for(|| done.load(Ordering::SeqCst));
    }

    #[test]
    fn supervise_needs_something_to_watch_and_a_wake_command() {
        assert!(parse_supervise(br#"{"agents":["a"],"wake":["/bin/wake"]}"#).is_ok());
        assert!(parse_supervise(br#"{"agents":[],"wake":["/bin/wake"]}"#).is_err());
        assert!(parse_supervise(br#"{"agents":["a"],"wake":["wake"]}"#).is_err());
        assert!(parse_supervise(br#"{"agents":["a"]}"#).is_err());
        assert!(parse_supervise(br#"{"onboard":["https://example.com"]}"#).is_ok());
    }

    #[test]
    fn supervise_refuses_repeats_bad_names_unknown_fields_and_trailing_data() {
        let wake = r#""wake":["/bin/wake"]"#;
        assert!(parse_supervise(format!(r#"{{"agents":["a","a"],{wake}}}"#).as_bytes()).is_err());
        assert!(parse_supervise(format!(r#"{{"agents":["A"],{wake}}}"#).as_bytes()).is_err());
        assert!(parse_supervise(format!(r#"{{"agents":["a"],{wake},"x":1}}"#).as_bytes()).is_err());
        assert!(parse_supervise(format!(r#"{{"agents":["a"],{wake}}} {{}}"#).as_bytes()).is_err());
        assert!(
            parse_supervise(br#"{"onboard":["https://example.com","https://example.com"]}"#)
                .is_err()
        );
        assert!(parse_supervise(br#"{"onboard":["ftp://example.com"]}"#).is_err());
    }

    #[test]
    fn serve_defaults_and_refusals() {
        assert_eq!(parse_serve(b"{}").unwrap(), ServeConfig::default());
        let c = parse_serve(
            br#"{"tmux":"/usr/bin/tmux","tmux_sockets":["/tmp/s"],"skip":["x"],"onboard":false}"#,
        )
        .unwrap();
        assert_eq!(c.onboard, Some(false));
        assert_eq!(c.skip, ["x"]);
        assert!(parse_serve(br#"{"tmux":"tmux"}"#).is_err());
        assert!(parse_serve(br#"{"tmux_sockets":["s"]}"#).is_err());
        assert!(parse_serve(br#"{"wake":["wake"]}"#).is_err());
        assert!(parse_serve(br#"{"onboard":"yes"}"#).is_err());
        assert!(parse_serve(br#"{"nope":1}"#).is_err());
    }

    #[test]
    fn a_file_that_others_can_write_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = fresh_dir("serve-cfg");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("serve.json");
        std::fs::write(&path, "{}").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666)).unwrap();
        assert!(read_serve(&path).is_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(read_serve(&path).is_ok());
        let link = dir.join("link.json");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(read_serve(&link).is_err());
        assert_eq!(
            read_serve(&dir.join("absent.json")).unwrap(),
            ServeConfig::default()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // ---- Status file and report ----

    fn up() -> FileTask {
        FileTask {
            connected: true,
            last_ok: 100,
            error: String::new(),
        }
    }

    #[test]
    fn a_status_file_round_trips_and_omits_what_is_empty() {
        let mut s = StatusFile {
            updated: 1000,
            pid: 7,
            ..Default::default()
        };
        s.agents.insert("a".into(), up());
        s.agents.insert(
            "b".into(),
            FileTask {
                error: "refused".into(),
                ..Default::default()
            },
        );
        s.idle
            .insert("c".into(), "no tmux session with its name".into());
        assert_eq!(StatusFile::decode(s.encode(true).as_bytes()).unwrap(), s);
        let plain = s.encode(false);
        assert!(
            !plain.contains("idle")
                && plain.contains(r#""b":{"connected":false,"error":"refused"}"#),
            "{plain}"
        );
        assert!(
            plain.contains(r#""a":{"connected":true,"last_ok":100}"#),
            "{plain}"
        );
        assert!(StatusFile::decode(b"[1]").is_err());
    }

    #[test]
    fn the_supervise_report_names_what_is_not_connected() {
        let c = parse_supervise(
            br#"{"agents":["a","b","c"],"wake":["/w"],"onboard":["https://x.example"]}"#,
        )
        .unwrap();
        let mut s = StatusFile {
            updated: 1000,
            pid: 7,
            ..Default::default()
        };
        s.agents.insert("a".into(), up());
        s.agents.insert(
            "b".into(),
            FileTask {
                error: "refused".into(),
                ..Default::default()
            },
        );
        s.onboard
            .insert("https://x.example".into(), FileTask::default());
        let (report, ok) = supervise_report(&c, &s, 1010).unwrap();
        assert!(!ok);
        assert_eq!(
            report,
            "{\"agents\":{\"configured\":3,\"connected\":1},\"disconnected\":{\"b\":\"refused\",\"c\":\"not started\",\"https://x.example\":\"no answer from the server yet\"},\"onboarding\":{\"configured\":1,\"connected\":0},\"pid\":7}\n"
        );
        // A status 31 seconds old is not an answer.
        assert!(supervise_report(&c, &s, 1031).is_err());
    }

    #[test]
    fn a_good_supervise_report_has_no_disconnected_and_a_config_error_makes_it_bad() {
        let c = parse_supervise(br#"{"agents":["a"],"wake":["/w"]}"#).unwrap();
        let mut s = StatusFile {
            updated: 1000,
            pid: 7,
            ..Default::default()
        };
        s.agents.insert("a".into(), up());
        assert!(supervise_report(&c, &s, 1000).unwrap().1);
        s.config_error = "configuration: bad".into();
        let (report, ok) = supervise_report(&c, &s, 1000).unwrap();
        assert!(!ok && report.contains("config_error"), "{report}");
    }

    #[test]
    fn the_serve_report_counts_what_it_watches_and_lists_what_it_does_not() {
        let mut s = StatusFile {
            updated: 1000,
            pid: 9,
            ..Default::default()
        };
        s.agents.insert("a".into(), up());
        s.idle
            .insert("z".into(), "no tmux session with its name".into());
        let (report, ok) = serve_report(&s, 1005).unwrap();
        assert!(ok);
        assert_eq!(
            report,
            "{\"agents\":{\"watched\":1,\"connected\":1},\"disconnected\":{},\"not_watched\":{\"z\":\"no tmux session with its name\"},\"onboarding\":{\"watched\":0,\"connected\":0},\"pid\":9}\n"
        );
    }

    #[test]
    fn a_status_is_written_whole_and_replaced() {
        let dir = fresh_dir("status");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("serve.status");
        write_status(&path, "one\n").unwrap();
        write_status(&path, "two\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two\n");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // ---- The supervisor against agents that only report ----

    #[test]
    fn the_supervisor_runs_each_agent_reports_status_holds_alone_and_stops() {
        use std::os::unix::fs::PermissionsExt;
        let dir = fresh_dir("supervise");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("supervise.json");
        std::fs::write(&config, r#"{"agents":["a"],"wake":["/bin/wake","--x"]}"#).unwrap();
        std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o600)).unwrap();
        let wakes = Arc::new(Mutex::new(Vec::new()));
        let agent: AgentRun = {
            let wakes = wakes.clone();
            Arc::new(move |name, wake, ctl| {
                wakes
                    .lock()
                    .unwrap()
                    .push((name.to_string(), wake.to_vec()));
                ctl.saw(&Ok(()));
                while !ctl.stopping() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(())
            })
        };
        let onboard: Run = Arc::new(|_, _| Ok(()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (config, stop, agent, onboard) =
                (config.clone(), stop.clone(), agent.clone(), onboard.clone());
            std::thread::spawn(move || {
                supervise(&config, &stop, agent, onboard, Duration::from_millis(20))
                    .map_err(|e| e.to_string())
            })
        };
        wait_for(|| supervise_status(&config).is_ok_and(|(_, ok)| ok));
        assert_eq!(
            wakes.lock().unwrap()[0],
            (
                "a".to_string(),
                vec!["/bin/wake".to_string(), "--x".to_string()]
            )
        );
        // A second supervisor on the same configuration does not start.
        let other = supervise(
            &config,
            &AtomicBool::new(true),
            agent,
            onboard,
            Duration::from_millis(20),
        );
        assert!(other.is_err());
        stop.store(true, Ordering::SeqCst);
        thread.join().unwrap().unwrap();
        assert!(supervise_status(&config).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // ---- serve against a home with profiles and a wake command ----

    #[test]
    fn serve_finds_profiles_runs_them_reports_the_idle_and_stops() {
        use std::os::unix::fs::PermissionsExt;
        let home = fresh_dir("serve");
        let _ = std::fs::remove_dir_all(&home);
        let seats = seats_dir(&home).unwrap();
        std::fs::create_dir_all(&seats).unwrap();
        std::fs::set_permissions(&seats, std::fs::Permissions::from_mode(0o700)).unwrap();
        for (name, letter) in [("a.b", 'a'), ("one", 'c')] {
            let p = Profile {
                origin: "https://inbox.example".into(),
                name: name.into(),
                token: letter.to_string().repeat(43),
                read_origin: String::new(),
            };
            crate::files::install_profile(
                &crate::paths::writable(&seats.join(format!("{name}.json"))).unwrap(),
                &p,
            )
            .unwrap();
        }
        std::fs::write(seats.join("broken.json"), "{").unwrap();
        std::fs::set_permissions(
            seats.join("broken.json"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        let config = serve_base(&home).unwrap().with_extension("json");
        std::fs::write(&config, r#"{"wake":["/bin/wake"],"skip":["one"]}"#).unwrap();
        std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o600)).unwrap();
        let woken = Arc::new(Mutex::new(Vec::new()));
        let agent: ServeAgentRun = {
            let woken = woken.clone();
            Arc::new(move |name, c, _tmux, _socket, ctl| {
                woken
                    .lock()
                    .unwrap()
                    .push((name.to_string(), c.wake.clone()));
                ctl.saw(&Ok(()));
                while !ctl.stopping() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(())
            })
        };
        let onboard: Run = Arc::new(|_, _| Ok(()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (home, stop, agent, onboard) =
                (home.clone(), stop.clone(), agent.clone(), onboard.clone());
            std::thread::spawn(move || {
                serve(&home, &stop, agent, onboard, Duration::from_millis(20))
                    .map_err(|e| e.to_string())
            })
        };
        wait_for(|| serve_status(&home).is_ok_and(|(_, ok)| ok));
        let (report, _) = serve_status(&home).unwrap();
        assert!(
            report.contains(r#""agents":{"watched":1,"connected":1}"#),
            "{report}"
        );
        assert!(
            report.contains(r#""one":"skipped by the configuration""#),
            "{report}"
        );
        assert!(report.contains(r#""broken":"unusable profile"#), "{report}");
        assert_eq!(
            woken.lock().unwrap()[0],
            ("a.b".to_string(), vec!["/bin/wake".to_string()])
        );
        stop.store(true, Ordering::SeqCst);
        thread.join().unwrap().unwrap();
        assert!(serve_status(&home).is_err());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
