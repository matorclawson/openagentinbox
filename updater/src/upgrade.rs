//! `check`, `update` and `rollback` for the systemd installation that `upgrade-native.sh` manages.
//! The verified installer does the upgrade: it snapshots the store, proves the new release on a
//! private port and restores on failure there. After the new release has served the public port,
//! only the program is ever switched back, never the store, and only if the schema is unchanged.
use crate::manifest::{self, Release, Result};
use ring::digest;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const STATE: &str = "update-state.json";
const HISTORY: &str = "history.json";
const REMEMBERED: usize = 20;

pub struct Options {
    /// The release key given with `--key`; empty means the usual places, see `key_path`.
    pub key: String,
    pub releases: String,
    pub base: PathBuf,
    pub db: PathBuf,
    pub health: String,
    pub service: String,
    pub to: Option<String>,
    pub wait: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            key: String::new(),
            releases: "https://github.com/rodriveracom/openagentinbox/releases".into(),
            base: "/opt/openagentinbox".into(),
            db: "/var/lib/openagentinbox/console.sqlite".into(),
            health: "http://127.0.0.1:4310/api/health".into(),
            service: "openagentinbox.service".into(),
            to: None,
            wait: Duration::from_secs(30),
        }
    }
}

impl Options {
    /// Looked up each time, so that a running service follows a key that has moved.
    pub fn key_path(&self) -> String {
        self.key_under(Path::new("/"))
    }

    fn key_under(&self, root: &Path) -> String {
        if self.key.is_empty() {
            trust_key(root)
        } else {
            self.key.clone()
        }
    }
}

/// Where the release key may be, in the order looked at. The last is where 0.16.0 had it.
const TRUST_KEYS: [&str; 3] = [
    "etc/ac.zeo/trust/release-trust.pub",
    "etc/ac.zeo/apps/ac.zeo.openagentinbox/release-trust.pub",
    "etc/openagentinbox/release-trust.pub",
];

/// The first of those under `root` that is there, or the first of all when none is. Anything there
/// counts, readable or not and whatever it is: a bad key is refused, not passed over for an older one.
fn trust_key(root: &Path) -> String {
    let absent = |path: &Path| matches!(fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound);
    let mut places = TRUST_KEYS.iter().map(|place| root.join(place));
    let found = places.find(|path| !absent(path));
    found
        .unwrap_or_else(|| root.join(TRUST_KEYS[0]))
        .to_string_lossy()
        .into_owned()
}

fn fail(what: impl std::fmt::Display) -> impl FnOnce(std::io::Error) -> String {
    move |e| format!("{what}: {e}")
}

/// A private directory removed when dropped.
struct Staging(PathBuf);

impl Staging {
    fn new(parent: &Path) -> Result<Staging> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let path = parent.join(format!("oai-update.{}.{stamp}", std::process::id()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(fail(path.display()))?;
        Ok(Staging(path))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn key(options: &Options) -> Result<Vec<u8>> {
    let name = options.key_path();
    let path = Path::new(&name);
    let file = manifest::open(path)?;
    let meta = file.metadata().map_err(fail(path.display()))?;
    // SAFETY: geteuid has no arguments and cannot fail.
    let user = unsafe { libc::geteuid() };
    if meta.mode() & 0o022 != 0 || (meta.uid() != 0 && meta.uid() != user) {
        return Err(format!("{name}: others can write the release key"));
    }
    let mut pem = String::new();
    file.take(4096)
        .read_to_string(&mut pem)
        .map_err(fail(path.display()))?;
    manifest::public_key(&pem)
}

/// The programs this command runs, by fixed path, with an environment of its own: it runs as root,
/// so nothing of the caller's decides what runs or how.
#[cfg(not(feature = "fixture"))]
fn program(name: &str) -> Command {
    let mut command = Command::new(match name {
        "bash" => "/bin/bash",
        "curl" => "/usr/bin/curl",
        _ => "/usr/bin/systemctl",
    });
    command.env_clear();
    command.env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin");
    command.env("HOME", "/nonexistent");
    command
}

#[cfg(feature = "fixture")]
fn program(name: &str) -> Command {
    Command::new(name)
}

/// Releases come over HTTPS; health is asked of this host alone.
#[derive(Clone, Copy)]
enum Endpoint {
    Release,
    Health,
}

/// `http://127.0.0.1:PORT` and then a path or nothing: no other host, and no user before one.
fn loopback(address: &str) -> bool {
    address
        .strip_prefix("http://127.0.0.1:")
        .map(|rest| rest.split_once('/').map_or(rest, |(port, _)| port))
        .is_some_and(|port| {
            port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p != 0)
        })
}

fn protocol(endpoint: Endpoint, address: &str) -> Result<&'static str> {
    if cfg!(feature = "fixture") && address.starts_with("file:") {
        return Ok("=file");
    }
    match endpoint {
        Endpoint::Release if address.starts_with("https://") => Ok("=https"),
        Endpoint::Health if loopback(address) => Ok("=http"),
        Endpoint::Release => Err(format!("releases are fetched over https only: {address}")),
        Endpoint::Health => Err(format!(
            "health is asked of http://127.0.0.1 only: {address}"
        )),
    }
}

fn curl(
    endpoint: Endpoint,
    address: &str,
    output: Option<&Path>,
    limit: u64,
    seconds: u32,
    header: Option<&str>,
) -> Result<Vec<u8>> {
    let protocol = protocol(endpoint, address)?;
    let mut command = program("curl");
    // -q must come first: no configuration file is read.
    command.args([
        "-q",
        "--fail",
        "--silent",
        "--show-error",
        "--noproxy",
        "127.0.0.1",
    ]);
    if matches!(endpoint, Endpoint::Release) {
        command.args(["--location", "--proto-redir", protocol]);
    }
    command.args(["--max-redirs", "5", "--proto", protocol]);
    command.args(["--max-time", &seconds.to_string()]);
    command.args(["--max-filesize", &limit.to_string()]);
    if header.is_some() {
        // Read from stdin: a command line is readable by other users.
        command.args(["--header", "@-"]);
        command.stdin(Stdio::piped());
    }
    command.arg("--").arg(address);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(fail("curl"))?;
    if let (Some(header), Some(mut stdin)) = (header, child.stdin.take()) {
        if let Err(e) = stdin.write_all(header.as_bytes()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("curl: {e}"));
        }
    }
    // curl's own limit goes by the declared length, which a server need not send.
    let mut body = child
        .stdout
        .take()
        .ok_or("curl: no output")?
        .take(limit + 1);
    let mut kept = Vec::new();
    let written = match output {
        Some(path) => {
            fs::File::create(path).and_then(|mut file| std::io::copy(&mut body, &mut file))
        }
        None => std::io::copy(&mut body, &mut kept),
    };
    drop(body);
    let out = child.wait_with_output().map_err(fail("curl"))?;
    if written.as_ref().is_ok_and(|n| *n > limit) {
        return Err(format!("{address}: larger than {limit} bytes"));
    }
    written.map_err(fail("curl"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!("could not fetch {address}: {}", why.trim()));
    }
    Ok(kept)
}

pub fn running(options: &Options) -> Result<String> {
    let body = curl(Endpoint::Health, &options.health, None, 4096, 3, None)?;
    let health: Value = serde_json::from_slice(&body).map_err(|_| "health is not JSON")?;
    match (health["product"].as_str(), health["version"].as_str()) {
        (Some("openagentinbox"), Some(v)) if manifest::version(v) => Ok(v.into()),
        _ => Err("health does not name an OpenAgentInbox version".into()),
    }
}

/// Whether the daemon itself takes this session cookie for the owner's.
pub fn signed_in(options: &Options, cookie: &str) -> Result<bool> {
    let base = options
        .health
        .strip_suffix("health")
        .ok_or("the health address does not end in health")?;
    let header = format!("Cookie: oai_session={cookie}\n");
    let address = format!("{base}session");
    let body = curl(Endpoint::Health, &address, None, 4096, 3, Some(&header))?;
    let session: Value = serde_json::from_slice(&body).map_err(|_| "session is not JSON")?;
    Ok(session["name"].is_string())
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// The upgrades the updater started, newest first.
pub fn history(options: &Options) -> Value {
    let before = remembered(options);
    let idle = !busy(options);
    let mut entries = remembered(options);
    // A run records how it ended before it lets go of its lock. So one listed as started both
    // before and after nobody held a lock never finished. This only changes what is shown.
    if idle {
        for entry in entries.iter_mut().filter(|entry| before.contains(entry)) {
            close_abandoned(std::slice::from_mut(entry));
        }
    }
    entries.reverse();
    for entry in &mut entries {
        if let Some(entry) = entry.as_object_mut() {
            entry.remove("run");
        }
    }
    entries.into()
}

/// Whether an updater or installer holds its lock. It only looks: taking a lock here, even for a
/// moment, would turn away the run that wants it. When it cannot tell, it says yes.
fn busy(options: &Options) -> bool {
    let Ok(locks) = fs::read_to_string("/proc/locks") else {
        return true;
    };
    ["update.lock", "install.lock"].iter().any(|name| {
        match fs::metadata(options.base.join(name)) {
            Ok(file) => listed(&locks, file.ino()),
            // Nobody holds a lock that was never made.
            Err(why) => why.kind() != std::io::ErrorKind::NotFound,
        }
    })
}

/// Whether /proc/locks names this inode, as the last part of `major:minor:inode`.
fn listed(locks: &str, inode: u64) -> bool {
    locks.split_whitespace().any(|field| {
        field.rsplit_once(':').is_some_and(|(device, found)| {
            device.contains(':') && found.parse::<u64>() == Ok(inode)
        })
    })
}

fn remembered(options: &Options) -> Vec<Value> {
    read_json(&options.base.join(HISTORY))
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

/// Record where this run stands, and keep one history entry for it.
fn save(options: &Options, state: &Value) -> Result<()> {
    record(options, STATE, state)?;
    remember(options, state);
    Ok(())
}

/// The history is only shown: failing to write it does not change how the upgrade goes.
fn remember(options: &Options, state: &Value) {
    let mut entries = remembered(options);
    entries.retain(|entry| entry["run"] != state["run"]);
    close_abandoned(&mut entries);
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_secs());
    entries.push(json!({
        "run": state["run"],
        "from": state["from"],
        "to": state["to"],
        "result": state["result"],
        "at": at,
    }));
    let excess = entries.len().saturating_sub(REMEMBERED);
    entries.drain(..excess);
    write_history(options, entries);
}

/// For a caller that holds the update lock, so no other run is still going: whatever is listed as
/// started never finished.
fn close_abandoned(entries: &mut [Value]) {
    for entry in entries {
        if entry["result"] == "started" {
            entry["result"] = "interrupted".into();
        }
    }
}

fn write_history(options: &Options, entries: Vec<Value>) {
    if let Err(why) = record(options, HISTORY, &entries.into()) {
        eprintln!("openagentinbox-update: {why}");
    }
}

/// What the last verified upgrade installed.
pub fn installed(options: &Options) -> Option<Value> {
    read_json(&options.base.join("installed.json"))
}

/// The result of the last upgrade or rollback, without its paths.
pub fn last(options: &Options) -> Value {
    read_json(&options.base.join("update-state.json")).map_or(
        Value::Null,
        |s| json!({"from": s["from"], "to": s["to"], "result": s["result"]}),
    )
}

fn serves(options: &Options, version: &str) -> bool {
    let end = Instant::now() + options.wait;
    loop {
        if running(options).is_ok_and(|v| v == version) {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        thread::sleep(Duration::from_millis(250));
    }
}

fn order(version: &str) -> Vec<u64> {
    version.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// Fetch the manifest of `--to`, or of the latest release, into `dir` and verify it.
fn offered(options: &Options, key: &[u8], dir: &Path) -> Result<(Release, String)> {
    let from = match &options.to {
        Some(v) if manifest::version(v) => format!("{}/download/v{v}", options.releases),
        Some(v) => return Err(format!("not a version: {v}")),
        None => format!("{}/latest/download", options.releases),
    };
    for (name, limit) in [("MANIFEST.json", 65536), ("MANIFEST.json.sig", 1024)] {
        let address = format!("{from}/{name}");
        curl(
            Endpoint::Release,
            &address,
            Some(&dir.join(name)),
            limit,
            60,
            None,
        )?;
    }
    let release = manifest::manifest(dir, key)?;
    if options.to.as_ref().is_some_and(|v| *v != release.version) {
        return Err(format!("that release is {}", release.version));
    }
    let platform = match std::env::consts::ARCH {
        "aarch64" => "linux-arm64",
        "x86_64" => "linux-amd64",
        other => return Err(format!("no release for {other}")),
    };
    if !release.platforms.iter().any(|p| p == platform) {
        return Err(format!("{} has no {platform} installer", release.version));
    }
    // The assets of the release named by the signed manifest, not of whatever is latest by now.
    let assets = format!("{}/download/v{}", options.releases, release.version);
    Ok((release, assets))
}

pub fn check(options: &Options) -> Result<String> {
    let key = key(options)?;
    let staging = Staging::new(&std::env::temp_dir())?;
    let (release, _) = offered(options, &key, &staging.0)?;
    let current = running(options)?;
    Ok(json!({
        "current": current,
        "latest": release.version,
        "commit": release.commit,
        "released_at": release.released_at,
        "sha256": release.digest(),
        "update_available": order(&release.version) > order(&current),
    })
    .to_string())
}

/// As root, reading a stopped store can leave side files the service's own user cannot open.
fn give_back(db: &Path) -> Result<()> {
    let owner = fs::metadata(db).map_err(fail(db.display()))?;
    for suffix in ["-wal", "-shm"] {
        let mut name = db.as_os_str().to_owned();
        name.push(suffix);
        let side = PathBuf::from(name);
        match std::os::unix::fs::lchown(&side, Some(owner.uid()), Some(owner.gid())) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("{}: {e}", side.display()))
            }
            _ => {}
        }
    }
    Ok(())
}

/// Every table, index and trigger, and `user_version`: what an older program would find.
fn schema(db: &Path) -> Result<String> {
    let read = || -> rusqlite::Result<String> {
        let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        c.busy_timeout(Duration::from_secs(10))?;
        let mut all: String = c.query_row("PRAGMA user_version", [], |r| {
            r.get::<_, i64>(0).map(|v| v.to_string())
        })?;
        let mut rows = c.prepare(
            "SELECT type, name, coalesce(sql, '') FROM sqlite_master ORDER BY type, name",
        )?;
        let mut rows = rows.query([])?;
        while let Some(r) = rows.next()? {
            for column in 0..3 {
                all.push('\0');
                all.push_str(&r.get::<_, String>(column)?);
            }
        }
        Ok(all)
    };
    let all = read().map_err(|e| format!("{}: {e}", db.display()))?;
    Ok(digest::digest(&digest::SHA256, all.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn flock(options: &Options, name: &str, held: &str) -> Result<fs::File> {
    let path = options.base.join(name);
    let file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(fail(path.display()))?;
    // SAFETY: flock takes a descriptor that `file` keeps open, and touches no memory.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(held.into());
    }
    Ok(file)
}

/// One update or rollback at a time. The lock lasts as long as the returned file.
fn lock(options: &Options) -> Result<fs::File> {
    flock(
        options,
        "update.lock",
        "another update or rollback is running",
    )
}

pub const INSTALLER_BUSY: &str = "an installer is still running";

/// The installer's own lock. An installer outlives a stopped updater, and holds this while it runs.
fn no_installer(options: &Options) -> Result<fs::File> {
    flock(options, "install.lock", INSTALLER_BUSY)
}

/// The release directory that `active` names.
fn active(options: &Options) -> Result<PathBuf> {
    let releases = fs::canonicalize(options.base.join("releases")).map_err(fail("releases"))?;
    let active = fs::canonicalize(options.base.join("active")).map_err(fail("active"))?;
    if active.parent() != Some(&releases) {
        return Err("the active release is not under releases/".into());
    }
    Ok(active)
}

fn record(options: &Options, name: &str, state: &Value) -> Result<()> {
    let path = options.base.join(name);
    let next = options.base.join(format!("{name}.next"));
    fs::File::create(&next)
        .and_then(|mut file| {
            file.write_all(format!("{state}\n").as_bytes())?;
            // The unprivileged service reads these; the umask of a root unit would hide them.
            file.set_permissions(fs::Permissions::from_mode(0o644))?;
            file.sync_all()
        })
        .map_err(fail(next.display()))?;
    fs::rename(&next, &path).map_err(fail(path.display()))
}

fn systemctl(args: &[&str]) -> Result<std::process::Output> {
    program("systemctl")
        .args(args)
        .output()
        .map_err(fail("systemctl"))
}

/// The units that write the store: the service, and the installer's private check of a release.
const CHECK_UNIT: &str = "openagentinbox-upgrade-check.service";

fn property(unit: &str, name: &str) -> Result<String> {
    let out = systemctl(&["show", "-p", name, "--value", unit])?;
    if !out.status.success() {
        return Err(format!("could not ask systemd about {unit}"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().into())
}

/// Whether no process is left in the control group. A group that is gone has none.
fn empty(group: &str) -> Result<bool> {
    if group.is_empty() {
        return Ok(true);
    }
    let root = match std::env::var("OAI_CGROUP_ROOT") {
        Ok(root) if cfg!(feature = "fixture") => root,
        _ => "/sys/fs/cgroup".into(),
    };
    match fs::read_to_string(format!("{root}{group}/cgroup.procs")) {
        Ok(members) => Ok(members.trim().is_empty()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(format!("could not read the processes of {group}: {e}")),
    }
}

fn stop(unit: &str) -> Result<()> {
    systemctl(&["stop", unit])?;
    let state = property(unit, "ActiveState")?;
    if !matches!(state.as_str(), "inactive" | "failed")
        || property(unit, "MainPID")? != "0"
        || !empty(&property(unit, "ControlGroup")?)?
    {
        return Err(format!(
            "could not confirm {unit} stopped; nothing was switched"
        ));
    }
    Ok(())
}

/// The release the installer says it switched to in this update's run, from the release recorded here.
fn switched_to(options: &Options, state: &Value) -> Option<PathBuf> {
    let text = fs::read_to_string(options.base.join("transition")).ok()?;
    let mut lines = text.lines();
    let (run, previous, release) = (lines.next()?, lines.next()?, lines.next()?);
    let ours = state["run"].as_str() == Some(run) && state["previous"].as_str() == Some(previous);
    ours.then(|| release.into())
}

/// Point `active` back at the release recorded before the upgrade and start it. The store is left
/// as it is, so this is refused once the schema differs from the one that release last saw.
/// The caller holds the installer's lock.
fn switch_back(options: &Options, state: &Value) -> Result<()> {
    let text = |name: &str| {
        state[name]
            .as_str()
            .ok_or_else(|| format!("the update record has no {name}"))
    };
    let (from, previous) = (text("from")?, PathBuf::from(text("previous")?));
    let current = active(options)?;
    // An installer that never switched releases has its own reason for how it left things.
    if current == previous {
        return Err(format!(
            "{from} is still the active release; follow the installer's message"
        ));
    }
    // Only the switch the installer recorded for this update, and only while it is still in place.
    match switched_to(options, state) {
        Some(candidate) if candidate == current => {}
        Some(_) => return Err("the active release is not the one this update activated".into()),
        None => return Err("the installer recorded no switch for this update".into()),
    }
    let releases = fs::canonicalize(options.base.join("releases")).map_err(fail("releases"))?;
    if fs::canonicalize(&previous).ok().as_ref() != Some(&previous)
        || previous.parent() != Some(&releases)
        || !previous.join("openagentinboxd").is_file()
    {
        return Err(format!("the {from} release is no longer there"));
    }
    let expected = text("schema")?;
    let was_active = property(&options.service, "ActiveState")? == "active";
    stop(CHECK_UNIT)?;
    stop(&options.service)?;
    // With no writer left, what is read here is what the previous release will find.
    let found = schema(&options.db).and_then(|found| give_back(&options.db).map(|()| found));
    if found.as_deref() != Ok(expected) {
        if was_active {
            systemctl(&["start", &options.service])?;
        }
        found?;
        return Err(format!(
            "not rolling back: the store's schema changed since {from} last ran. The store and the pre-upgrade copy are kept; recover by hand"
        ));
    }
    let next = options
        .base
        .join(format!("active.next.{}", std::process::id()));
    std::os::unix::fs::symlink(&previous, &next).map_err(fail(next.display()))?;
    if let Err(e) = fs::rename(&next, options.base.join("active")) {
        let _ = fs::remove_file(&next);
        return Err(format!("active: {e}"));
    }
    if !systemctl(&["start", &options.service])?.status.success() || !serves(options, from) {
        return Err(format!("switched to {from}, but it is not serving"));
    }
    Ok(())
}

/// Try `held` until it succeeds or well inside the apply unit's start timeout.
fn eventually<T>(held: impl Fn() -> Result<T>) -> Result<T> {
    let end = Instant::now() + Duration::from_secs(20 * 60);
    loop {
        match held() {
            Ok(value) => return Ok(value),
            Err(why) if Instant::now() >= end => return Err(why),
            Err(_) => thread::sleep(Duration::from_millis(250)),
        }
    }
}

/// Hold the update lock once no other update and no installer is running, waiting for both.
pub fn wait_until_free(options: &Options) -> Result<fs::File> {
    eventually(|| lock(options).and_then(|held| no_installer(options).map(|_| held)))
}

pub fn wait_for_installer(options: &Options) -> Result<()> {
    eventually(|| no_installer(options).map(drop))
}

/// Where the last request stands, for the service to show.
pub fn attempted(
    options: &Options,
    version: &str,
    state: &str,
    error: Option<&String>,
) -> Result<()> {
    record(
        options,
        "apply.json",
        &json!({"version": version, "state": state, "error": error}),
    )
}

pub fn attempt(options: &Options) -> Value {
    read_json(&options.base.join("apply.json")).unwrap_or_default()
}

pub fn update(options: &Options) -> Result<String> {
    let _lock = lock(options)?;
    update_locked(options)
}

/// `update`, for a caller that holds the update lock.
pub fn update_locked(options: &Options) -> Result<String> {
    // Before anything can return: a resumed request may find its version already serving.
    if let Ok(_free) = no_installer(options) {
        let mut entries = remembered(options);
        if entries.iter().any(|entry| entry["result"] == "started") {
            close_abandoned(&mut entries);
            write_history(options, entries);
        }
    }
    let key = key(options)?;
    let staging = Staging::new(&options.base)?;
    let (release, assets) = offered(options, &key, &staging.0)?;
    let (from, to) = (running(options)?, release.version.clone());
    if from == to {
        return Ok(format!("{to} is already serving"));
    }
    if order(&to) < order(&from) {
        return Err(format!("{to} is older than {from}; use rollback"));
    }
    let installer = release.installer();
    for (name, limit) in [
        (installer.clone(), 512 << 20),
        (format!("{installer}.sig"), 1024),
    ] {
        let address = format!("{assets}/{name}");
        let path = staging.0.join(&name);
        curl(Endpoint::Release, &address, Some(&path), limit, 600, None)?;
    }
    manifest::verify(&staging.0, &key)?;
    // Never replace the record of an upgrade that may still be running.
    let installer_lock = no_installer(options)?;
    let run = format!(
        "{}.{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    );
    let mut state = json!({
        "run": run,
        "from": from,
        "to": to,
        "previous": active(options)?,
        "schema": schema(&options.db)?,
        "result": "started",
    });
    save(options, &state)?;
    drop(installer_lock);
    let installed = program("bash")
        .arg(staging.0.join(&installer))
        .arg("--upgrade")
        .env("INBOX_UPDATE_RUN", &run)
        .status()
        .map_err(fail("bash"))
        .inspect_err(|_| {
            state["result"] = "not updated".into();
            remember(options, &state);
        })?
        .success();
    // Another installer got in first, so how this run ended is not known. The update record keeps
    // saying started, for rollback; the history does not.
    let _installer_lock = no_installer(options).inspect_err(|_| {
        state["result"] = "interrupted".into();
        remember(options, &state);
    })?;
    let mut finish = |result: &str| {
        state["result"] = result.into();
        save(options, &state).map(|()| state.clone())
    };
    if installed && serves(options, &to) {
        finish("updated")?;
        let release =
            json!({"version": to, "commit": release.commit, "released_at": release.released_at});
        record(options, "installed.json", &release)?;
        return Ok(format!("updated {from} to {to}"));
    }
    // Before the public port, the installer restores the previous release itself.
    if serves(options, &from) {
        finish("not updated")?;
        return Err(format!("the upgrade to {to} failed; {from} is serving"));
    }
    let state = finish("failed")?;
    switch_back(options, &state).map_err(|why| format!("the upgrade to {to} failed; {why}"))?;
    finish("rolled back")?;
    Err(format!(
        "the upgrade to {to} failed; switched back to {from} and kept the store"
    ))
}

pub fn rollback(options: &Options) -> Result<String> {
    let _lock = lock(options)?;
    let _installer_lock = no_installer(options)?;
    let path = options.base.join("update-state.json");
    let text = fs::read_to_string(&path).map_err(fail("there is no update to roll back"))?;
    let mut state: Value =
        serde_json::from_str(&text).map_err(|_| "the update record is not JSON")?;
    if !matches!(
        state["result"].as_str(),
        Some("updated" | "failed" | "started")
    ) {
        return Err(format!(
            "nothing to roll back: the last update is {}",
            state["result"]
        ));
    }
    switch_back(options, &state)?;
    state["result"] = "rolled back".into();
    save(options, &state)?;
    Ok(format!(
        "switched back to {}; the store is unchanged",
        state["from"].as_str().unwrap_or_default()
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_release_key_is_looked_for_at_the_ac_zeo_places_first() {
        let root = std::env::temp_dir().join(format!("oai-trust-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let found = || super::trust_key(&root);
        let at = |i: usize| {
            root.join(super::TRUST_KEYS[i])
                .to_string_lossy()
                .into_owned()
        };
        let put = |i: usize| {
            let path = root.join(super::TRUST_KEYS[i]);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "key").unwrap();
        };
        assert_eq!(found(), at(0));
        // The same options follow the key to a new place; a key that was given stays.
        let usual = super::Options::default();
        let given = super::Options {
            key: "/given.pub".into(),
            ..super::Options::default()
        };
        put(2);
        assert_eq!(found(), at(2));
        assert_eq!(usual.key_under(&root), at(2));
        put(1);
        assert_eq!(usual.key_under(&root), at(1));
        assert_eq!(given.key_under(&root), "/given.pub");
        assert_eq!(found(), at(1));
        // A link that leads nowhere is there, so it is chosen and then refused.
        std::fs::create_dir_all(root.join("etc/ac.zeo/trust")).unwrap();
        std::os::unix::fs::symlink("nowhere", root.join(super::TRUST_KEYS[0])).unwrap();
        assert_eq!(found(), at(0));
        std::fs::remove_dir_all(&root).unwrap();
    }

    use super::loopback;

    #[test]
    fn health_is_asked_of_this_host_alone() {
        assert!(loopback("http://127.0.0.1:4310/api/health"));
        assert!(loopback("http://127.0.0.1:4310"));
        for other in [
            "http://127.0.0.1:4310@example.com/api/health",
            "http://127.0.0.1:@example.com/",
            "http://127.0.0.1.example.com:80/",
            "http://127.0.0.1:0/",
            "http://127.0.0.1:65536/",
            "http://127.0.0.1:/",
            "http://localhost:4310/",
            "https://127.0.0.1:4310/",
        ] {
            assert!(!loopback(other), "{other}");
        }
    }
}
