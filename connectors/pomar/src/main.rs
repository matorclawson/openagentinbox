//! Deliver OpenAgentInbox messages to a Pomar seat as turns. Ported from `pomar mail-bridge`.
//!
//! One message is one ACP turn through `pomar acp-bridge`. The workspace change
//! leaves the guest only as `seat diff`; nothing is applied or published here.
//! A message is claimed in the state file before its turn is submitted and is
//! never submitted again, so a crash loses a turn instead of repeating it.
//! Until a claim ends with its diff exported and a confirmed clean stop, or an
//! operator releases it, the seat takes no further input, across restarts.
//! The lock and claims live in this user's own state directory, keyed by the
//! canonical venue and seat. Nothing is written inside the venue.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

type Result<T = ()> = io::Result<T>;

fn ensure(ok: bool, message: &'static str) -> Result {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other(message))
    }
}

/// Seat names and message ids name files.
fn valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

const STEP: Duration = Duration::from_secs(300);
const MAX_OUTPUT: u64 = 8 * 1024 * 1024;

#[derive(Default)]
struct Options {
    mailbox: String,
    seat: String,
    venue: String,
    cred: Option<String>,
    pomar: String,
    oai: String,
    senders: Vec<String>,
    prefix: String,
    // Messages at or before this mailbox sequence are never tasks.
    since: Option<u64>,
    state: PathBuf,
    out: PathBuf,
    turn_timeout: u64,
    interval: u64,
    // Without a policy every permission request is refused.
    policy: Option<Policy>,
    allow_dirty: bool,
    once: bool,
    reconcile: Option<String>,
    without_diff: bool,
}

fn parse(args: &[&str]) -> Result<Options> {
    let mut o = Options {
        pomar: "pomar".into(),
        oai: "openagentinbox-client".into(),
        turn_timeout: 1800,
        interval: 30,
        ..Options::default()
    };
    let mut it = args.iter();
    while let Some(&flag) = it.next() {
        match flag {
            "--once" => o.once = true,
            "--allow-dirty" => o.allow_dirty = true,
            "--without-diff" => o.without_diff = true,
            _ => {
                let v = it
                    .next()
                    .ok_or_else(|| io::Error::other("mail-bridge flag needs a value"))?
                    .to_string();
                match flag {
                    "--mailbox" => o.mailbox = v,
                    "--seat" => o.seat = v,
                    "--venue" => o.venue = v,
                    "--cred" => o.cred = Some(v),
                    "--pomar" => o.pomar = v,
                    "--oai" => o.oai = v,
                    "--allow-sender" => o.senders.push(v),
                    "--subject-prefix" => o.prefix = v,
                    "--since" => {
                        let n = v.parse();
                        o.since = Some(n.map_err(|_| io::Error::other("invalid --since"))?)
                    }
                    "--reconcile" => o.reconcile = Some(v),
                    "--policy" => o.policy = Some(Policy::load(Path::new(&v))?),
                    "--out" => o.out = v.into(),
                    "--turn-timeout" | "--interval" => {
                        let n = v
                            .parse()
                            .ok()
                            .filter(|n| (1..=86400).contains(n))
                            .ok_or_else(|| io::Error::other("invalid mail-bridge seconds"))?;
                        if flag == "--interval" {
                            o.interval = n
                        } else {
                            o.turn_timeout = n
                        }
                    }
                    _ => return Err(io::Error::other("unknown mail-bridge flag")),
                }
            }
        }
    }
    ensure(
        valid(&o.seat)
            && !o.mailbox.is_empty()
            && (!o.without_diff || o.reconcile.is_some())
            && !o.venue.is_empty()
            && !o.senders.is_empty()
            && !o.out.as_os_str().is_empty(),
        "mail-bridge needs --mailbox --seat --venue --allow-sender --out",
    )?;
    // Intake has no default: an allowed sender's ordinary mail is not a task.
    ensure(
        o.reconcile.is_some() || (!o.prefix.trim().is_empty() && o.since.is_some()),
        "mail-bridge needs --subject-prefix TEXT and --since SEQ",
    )?;
    Ok(o)
}

impl Options {
    fn socket(&self) -> String {
        Path::new(&self.venue)
            .join("pomar.sock")
            .to_string_lossy()
            .into_owned()
    }
}

/// Stop only the child this process started.
fn reap(child: &mut Child, limit: Duration) -> Option<std::process::ExitStatus> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if start.elapsed() < limit => thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn run(program: &str, args: &[&str], venue: &str) -> Result<Vec<u8>> {
    let mut child = Command::new(program)
        .args(args)
        .env("POMAR_VENUE", venue)
        .env_remove("POMAR_SOCKET")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no child output"))?;
    let reader = thread::spawn(move || {
        let mut out = vec![];
        stdout
            .take(MAX_OUTPUT + 1)
            .read_to_end(&mut out)
            .map(|_| out)
    });
    let status = reap(&mut child, STEP);
    let out = reader
        .join()
        .map_err(|_| io::Error::other("child reader failed"))??;
    ensure(status.is_some_and(|s| s.success()), "command failed")?;
    ensure(out.len() as u64 <= MAX_OUTPUT, "command output too large")?;
    Ok(out)
}

fn oai(o: &Options, words: &[&str]) -> Result<Vec<u8>> {
    let mut args = vec!["--seat", o.mailbox.as_str()];
    args.extend_from_slice(words);
    run(&o.oai, &args, &o.venue)
}

fn json_of(bytes: &[u8]) -> Result<Value> {
    serde_json::from_slice(bytes).map_err(|_| io::Error::other("invalid JSON"))
}

fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .ok_or_else(|| io::Error::other("missing message field"))
}

/// Allowlisted unclaimed messages, oldest first. Pages are followed back to
/// `--since`, or to the newest claim: claims are taken oldest first, so nothing
/// unclaimed lies below it.
fn pending(o: &Options, done: &Value) -> Result<Vec<Value>> {
    let floor = done
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, r)| r["seq"].as_u64())
        .chain(o.since)
        .max();
    let mut rows: Vec<Value> = vec![];
    let mut before = String::new();
    loop {
        let mut words = vec!["inbox"];
        if !before.is_empty() {
            words.push(&before);
        }
        let inbox = json_of(&oai(o, &words)?)?;
        let page = inbox["rows"]
            .as_array()
            .ok_or_else(|| io::Error::other("invalid inbox"))?;
        rows.extend(
            page.iter()
                .filter(|r| {
                    o.senders.iter().any(|s| r["src"] == s.as_str())
                        && r["seq"].as_u64() > floor
                        && r["subject"].as_str().is_some_and(|s| s.starts_with(&o.prefix))
                        // The id names a patch file.
                        && r["id"].as_str().is_some_and(|id| valid(id) && done.get(id).is_none())
                })
                .cloned(),
        );
        let lowest = page.iter().filter_map(|r| r["seq"].as_u64()).min();
        let next = inbox["next"].as_str().unwrap_or("");
        if next.is_empty() || lowest.is_none() || lowest <= floor {
            break;
        }
        ensure(next != before, "inbox cursor did not advance")?;
        before = next.to_owned();
    }
    rows.sort_by_key(|r| r["seq"].as_u64());
    Ok(rows)
}

fn save_state(path: &Path, state: &Value) -> Result {
    let mut name = path.as_os_str().to_owned();
    name.push(".new");
    let tmp = PathBuf::from(name);
    let mut f = File::options()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    serde_json::to_writer_pretty(&mut f, state)?;
    f.sync_all()?;
    fs::rename(&tmp, path)?;
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
    File::open(dir.unwrap_or_else(|| Path::new(".")))?.sync_all()
}

fn load_state(path: &Path) -> Result<Value> {
    // open_state created it; absence now means the claims were lost.
    let state = json_of(&fs::read(path)?)?;
    ensure(state.is_object(), "invalid mail-bridge state")?;
    Ok(state)
}

/// Held for the life of the process: one writer for this state file.
fn lock(path: &Path) -> Result<File> {
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    let f = File::options()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(PathBuf::from(name))?;
    f.try_lock()
        .map_err(|_| io::Error::other("another mail-bridge holds this state"))?;
    Ok(f)
}

/// This user's private directory for one seat of one venue.
fn seat_dir(venue: &str, seat: &str) -> Result<PathBuf> {
    // Not XDG_STATE_HOME: two settings of it would give one seat two locks and two ledgers.
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("HOME is not set"))?
        .join(".local/state");
    let key = format!(
        "{:x}",
        Sha256::digest(format!("{venue}\0{seat}").as_bytes())
    );
    let dir = base.join("openagentinbox/pomar-bridge").join(key);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let meta = fs::symlink_metadata(&dir)?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let user = unsafe { libc::geteuid() };
    ensure(
        meta.is_dir() && meta.uid() == user && meta.mode() & 0o077 == 0,
        "the state directory must be this user's own, mode 0700",
    )?;
    Ok(dir)
}

/// A bridge built into Pomar still running on this seat holds this lock. Only read it.
fn refuse_pomar_bridge(o: &Options) -> Result<Option<File>> {
    let old = Path::new(&o.venue)
        .join(".control")
        .join(format!("mail-bridge-{}", o.seat));
    let file = match File::open(old) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    file.try_lock()
        .map_err(|_| io::Error::other("pomar mail-bridge is still running on this seat"))?;
    Ok(Some(file))
}

/// Claims that were lost must not read as no claims.
fn open_state(o: &Options, dir: &Path) -> Result {
    let started = dir.join("started");
    if !o.state.try_exists()? {
        if started.try_exists()? {
            return Err(io::Error::other(format!(
                "state file {} is missing; restore it before this seat takes input",
                o.state.display()
            )));
        }
        save_state(&o.state, &json!({}))?;
    }
    // Marked whenever claims exist, however the state file got here.
    File::options()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(started)?
        .sync_all()?;
    File::open(dir)?.sync_all()
}

/// A claim without both its diff and a confirmed clean stop, not yet released.
fn held(state: &Value) -> Option<&str> {
    state
        .as_object()?
        .iter()
        .find(|(_, r)| {
            (r["parked"] != true || !r["patch_sha256"].is_string()) && r["reconciled"] != true
        })
        .map(|(id, _)| id.as_str())
}

/// What may run unasked inside the guest: commands written out in full and,
/// if the policy opts in, file tools on paths spelled under /work. Only the
/// request shapes below are known; anything else is refused.
struct Policy {
    commands: Vec<String>,
    // The host cannot see the guest's symlinks, so this check is on names only.
    work_files: bool,
    sha256: String,
}

/// Fields of a shell request. One of them names the command.
const SHELL: [&[&str]; 2] = [
    &[
        "CommandLine",
        "WaitMsBeforeAsync",
        "NotificationTimeoutSeconds",
        "toolSummary",
    ],
    &["command", "description", "timeout", "run_in_background"],
];
/// Kind, the field naming the one path, and the other fields allowed with it.
const FILES: [(&str, &str, &[&str]); 5] = [
    ("read", "file_path", &["offset", "limit"]),
    ("edit", "file_path", &["content"]),
    (
        "edit",
        "file_path",
        &["old_string", "new_string", "replace_all"],
    ),
    ("edit", "Path", &["Content", "Overwrite"]),
    ("search", "path", &["pattern"]),
];

/// Absolute, under /work and free of "..".
fn under_work(path: &Value) -> bool {
    path.as_str().is_some_and(|p| {
        (p == "/work" || p.starts_with("/work/")) && !p.split('/').any(|c| c == "..")
    })
}

fn file_request(kind: &str, tool: &Value, raw: &serde_json::Map<String, Value>) -> bool {
    let shape = FILES.iter().any(|(k, path, rest)| {
        *k == kind
            && raw.get(*path).is_some_and(under_work)
            && raw.keys().all(|f| f == path || rest.contains(&f.as_str()))
    });
    // A search pattern can itself name a path.
    let pattern = kind != "search"
        || raw
            .get("pattern")
            .and_then(Value::as_str)
            .is_some_and(|p| !p.starts_with('/') && !p.contains(".."));
    // Whatever else the request says it touches must be under /work too.
    let listed = ["locations", "content"].iter().all(|k| match &tool[*k] {
        Value::Null => true,
        Value::Array(a) => a.iter().all(|v| under_work(&v["path"])),
        _ => false,
    });
    shape && pattern && listed
}

impl Policy {
    fn load(path: &Path) -> Result<Self> {
        let bytes = fs::read(path)?;
        let v = json_of(&bytes)?;
        let bad = || {
            io::Error::other(
                "policy must be {\"commands\": [\"...\"]}, optionally with \"work_files\": true",
            )
        };
        let map = v.as_object().ok_or_else(bad)?;
        ensure(
            map.keys().all(|k| k == "commands" || k == "work_files"),
            "unknown policy key",
        )?;
        let work_files = match map.get("work_files") {
            None => false,
            Some(v) => v.as_bool().ok_or_else(bad)?,
        };
        let commands = map
            .get("commands")
            .and_then(Value::as_array)
            .and_then(|a| {
                a.iter()
                    .map(|c| c.as_str().filter(|c| !c.is_empty()).map(str::to_owned))
                    .collect()
            })
            .ok_or_else(bad)?;
        Ok(Self {
            commands,
            work_files,
            sha256: format!("{:x}", Sha256::digest(&bytes)),
        })
    }
    fn permits(&self, tool: &Value) -> bool {
        let Some(raw) = tool["rawInput"].as_object() else {
            return false;
        };
        // agy repeats the input; a second, different one is ambiguous.
        if tool.get("args").is_some_and(|a| *a != tool["rawInput"]) {
            return false;
        }
        match tool["kind"].as_str() {
            Some("execute") => SHELL.iter().any(|fields| {
                raw.keys().all(|f| fields.contains(&f.as_str()))
                    && raw
                        .get(fields[0])
                        .and_then(Value::as_str)
                        .is_some_and(|c| self.commands.iter().any(|a| a == c))
            }),
            Some(kind) => self.work_files && file_request(kind, tool, raw),
            None => false,
        }
    }
}

/// A one-time option only: the bridge never grants a standing permission.
fn choose(options: &Value, allow: bool) -> Value {
    let kind = if allow { "allow_once" } else { "reject_once" };
    options
        .as_array()
        .and_then(|a| a.iter().find(|x| x["kind"] == kind))
        .map_or(
            json!({"outcome":"cancelled"}),
            |x| json!({"outcome":"selected","optionId":x["optionId"]}),
        )
}

struct Outcome {
    stop_reason: String,
    allowed: u64,
    denied: u64,
}

/// Wake the seat if needed and name the incarnation everything else is fenced to.
/// With `from`, the daemon refuses unless that is still the seat's incarnation.
fn wake(o: &Options, from: Option<&str>) -> Result<String> {
    let socket = o.socket();
    let mut args = vec!["seat", "wake", &o.seat, "--mode", "rpc"];
    if let Some(known) = from {
        args.extend(["--incarnation", known]);
    }
    if let Some(cred) = &o.cred {
        args.extend(["--cred", cred]);
    }
    args.extend(["--socket", &socket]);
    let row = json_of(&run(&o.pomar, &args, &o.venue)?)?;
    Ok(text(&row, "incarnation")?.to_owned())
}

fn turn(o: &Options, body: &str, incarnation: &str) -> Result<Outcome> {
    let timeout_ms = (o.turn_timeout * 1000).to_string();
    let socket = o.socket();
    let mut args = vec![
        "acp-bridge",
        "--seat",
        &o.seat,
        "--socket",
        &socket,
        "--incarnation",
        incarnation,
        "--turn-timeout-ms",
        &timeout_ms,
    ];
    if let Some(cred) = &o.cred {
        args.extend(["--cred", cred]);
    }
    // The default refuses a workspace with changes that were never landed.
    if o.allow_dirty {
        args.extend(["--work-policy", "allow-dirty"]);
    }
    let mut child = Command::new(&o.pomar)
        .args(args)
        .env("POMAR_VENUE", &o.venue)
        .env_remove("POMAR_SOCKET")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let result = converse(o, body, &mut child);
    // EOF lets the bridge close its turn.
    drop(child.stdin.take());
    reap(&mut child, Duration::from_secs(200));
    result
}

fn converse(o: &Options, body: &str, child: &mut Child) -> Result<Outcome> {
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no bridge output"))?;
    let mut stdin = child
        .stdin
        .as_ref()
        .ok_or_else(|| io::Error::other("no bridge input"))?;
    let (send, lines) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line.map_or(true, |l| send.send(l).is_err()) {
                break;
            }
        }
    });
    let (mut allowed, mut denied) = (0, 0);
    let mut call = |id: u64, method: &str, params: Value, limit: u64| -> Result<Value> {
        let request = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        writeln!(stdin, "{request}")?;
        let end = Instant::now() + Duration::from_secs(limit);
        loop {
            let line = lines
                .recv_timeout(end.saturating_duration_since(Instant::now()))
                .map_err(|_| io::Error::other(format!("{method}: no answer")))?;
            let frame = json_of(line.as_bytes())?;
            if frame.get("method").is_some() && frame.get("id").is_some() {
                let outcome = if frame["method"] == "session/request_permission" {
                    let tool = &frame["params"]["toolCall"];
                    let allow = o.policy.as_ref().is_some_and(|p| p.permits(tool));
                    let outcome = choose(&frame["params"]["options"], allow);
                    if allow && outcome["outcome"] == "selected" {
                        allowed += 1
                    } else {
                        denied += 1
                    }
                    outcome
                } else {
                    json!({"outcome":"cancelled"})
                };
                let reply = json!({"jsonrpc":"2.0","id":frame["id"],"result":{"outcome":outcome}});
                writeln!(stdin, "{reply}")?;
            } else if frame["id"] == id {
                if let Some(error) = frame.get("error") {
                    let why: String = error["message"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(160)
                        .collect();
                    return Err(io::Error::other(format!("{method} refused: {why}")));
                }
                return Ok(frame["result"].clone());
            }
        }
    };
    call(
        0,
        "initialize",
        json!({"protocolVersion":1,"clientCapabilities":{}}),
        400,
    )?;
    let session = call(
        1,
        "session/new",
        json!({"cwd":"/work","mcpServers":[]}),
        120,
    )?;
    let result = call(
        2,
        "session/prompt",
        json!({"sessionId":session["sessionId"],"prompt":[{"type":"text","text":body}]}),
        o.turn_timeout + 30,
    )?;
    Ok(Outcome {
        stop_reason: result["stopReason"].as_str().unwrap_or("unknown").into(),
        allowed,
        denied,
    })
}

fn lifecycle(o: &Options, op: &str, incarnation: &str) -> Result<Vec<u8>> {
    let socket = o.socket();
    let args = [
        "seat",
        op,
        &o.seat,
        "--incarnation",
        incarnation,
        "--socket",
        &socket,
    ];
    run(&o.pomar, &args, &o.venue)
}

/// How the seat stopped. Exit status alone does not show it: the daemon
/// returns the row. "unclean" is a confirmed stop that was not clean.
fn park(o: &Options, incarnation: &str) -> &'static str {
    let Ok(row) = lifecycle(o, "park", incarnation).and_then(|b| json_of(&b)) else {
        return "unconfirmed";
    };
    let ours = row["id"] == o.seat.as_str() && row["incarnation"] == incarnation;
    match (ours && row["phase"] == "stopped", row["clean"].as_bool()) {
        (true, Some(true)) => "clean",
        (true, Some(false)) => "unclean",
        _ => "unconfirmed",
    }
}

fn export(o: &Options, ident: &str, incarnation: &str) -> Result<(PathBuf, String)> {
    let patch = lifecycle(o, "diff", incarnation)?;
    let path = o.out.join(format!("{ident}.patch"));
    // Rename into place: a retry must not trip over a partial file.
    let part = o.out.join(format!("{ident}.patch.new"));
    let mut f = File::options()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&part)?;
    f.write_all(&patch)?;
    f.sync_all()?;
    fs::rename(&part, &path)?;
    File::open(&o.out)?.sync_all()?;
    Ok((path, format!("{:x}", Sha256::digest(&patch))))
}

fn handle(o: &Options, row: &Value, state: &mut Value) -> Result<Value> {
    let ident = text(row, "id")?;
    let message = json_of(&oai(o, &["read", ident])?)?;
    let body = text(&message, "body")?;
    let mut record = json!({"seq":row["seq"],"src":row["src"],"subject":row["subject"],"status":"claimed","replied":false,
        "body_sha256":format!("{:x}", Sha256::digest(body.as_bytes()))});
    if let Some(p) = &o.policy {
        record["policy_sha256"] = json!(p.sha256);
    }
    // Its patch may hold earlier turns' changes, failed ones included.
    if o.allow_dirty {
        record["cumulative_patch"] = json!(true);
    }
    state[ident] = record.clone();
    save_state(&o.state, state)?;
    let incarnation = wake(o, None);
    // On record before dispatch: recovery is only for this boot's workspace.
    if let Ok(i) = &incarnation {
        record["incarnation"] = json!(i);
        state[ident] = record.clone();
        save_state(&o.state, state)?;
    }
    let outcome = match &incarnation {
        Ok(i) => turn(o, body, i),
        Err(e) => Err(io::Error::other(format!("wake: {e}"))),
    };
    match outcome {
        Ok(t) => {
            record["status"] = json!("done");
            record["stop_reason"] = json!(t.stop_reason);
            record["allowed"] = json!(t.allowed);
            record["denied"] = json!(t.denied);
        }
        Err(e) => {
            record["status"] = json!("failed");
            record["error"] = json!(e.to_string());
        }
    }
    record["parked"] = json!(false);
    // Without the incarnation there is nothing safe to read or stop.
    if let Ok(i) = &incarnation {
        // Export and park even after a failed turn: the workspace may have changed.
        match export(o, ident, i) {
            Ok((path, hash)) => {
                record["patch"] = json!(path);
                record["patch_sha256"] = json!(hash);
            }
            Err(e) => record["diff_error"] = json!(e.to_string()),
        }
        let stop = park(o, i);
        record["stop"] = json!(stop);
        record["parked"] = json!(stop == "clean");
    }
    owe(o, &mut record);
    state[ident] = record.clone();
    save_state(&o.state, state)?;
    Ok(record)
}

/// Release a held claim. A diff that was never exported is recovered first, and
/// only while the seat has not booted since the claim; otherwise the operator
/// must give it up with --without-diff.
fn reconcile(o: &Options, ident: &str) -> Result {
    let mut state = load_state(&o.state)?;
    let mut record = state
        .get(ident)
        .filter(|_| valid(ident))
        .ok_or_else(|| io::Error::other("no such claim"))?
        .clone();
    // Keep what was true before this release, in case it was never sent.
    if record["replied"] == false && record["owed"].is_null() {
        owe(o, &mut record);
    }
    let exported = record["patch_sha256"].is_string();
    if !exported && o.without_diff {
        record["diff_discarded"] = json!(true);
    } else if !exported {
        // A later boot may have run other work in this workspace. One fenced
        // call: checking first would leave room for a replacement.
        let incarnation = record["incarnation"]
            .as_str()
            .and_then(|known| wake(o, Some(known)).ok())
            .ok_or_else(|| {
                io::Error::other(
                    "diff cannot be attributed to this message; inspect the seat, then add --without-diff",
                )
            })?;
        record["incarnation"] = json!(incarnation);
        state[ident] = record.clone();
        save_state(&o.state, &state)?;
        let (path, hash) = export(o, ident, &incarnation)?;
        ensure(
            park(o, &incarnation) == "clean",
            "seat did not stop cleanly",
        )?;
        record["patch"] = json!(path);
        record["patch_sha256"] = json!(hash);
        record["parked"] = json!(true);
    }
    record["reconciled"] = json!(true);
    // Tell the requester how it ended.
    if record["src"].is_string() {
        owe(o, &mut record);
    }
    println!("{record}");
    state[ident] = record;
    save_state(&o.state, &state)?;
    reply_owed(o, &mut state)?;
    Ok(())
}

/// The same status text always gets the same key, so a retry after a lost
/// confirmation does not send it twice.
fn reply_key(ident: &str, body: &str) -> String {
    let h = format!(
        "{:x}",
        Sha256::digest(format!("{ident}\n{body}").as_bytes())
    );
    format!(
        "{}-{}-4{}-8{}-{}",
        &h[..8],
        &h[8..12],
        &h[13..16],
        &h[17..20],
        &h[20..32]
    )
}

/// A status text is fixed when its claim changes, so a retry repeats it and a
/// later change is a separate message.
fn owe(o: &Options, record: &mut Value) {
    let body = json!(status_text(o, record));
    match record["owed"].as_array_mut() {
        Some(owed) => owed.push(body),
        None => record["owed"] = json!([body]),
    }
    record["replied"] = json!(false);
}

/// Send every status reply still owed. A failure is kept for the next pass.
fn reply_owed(o: &Options, state: &mut Value) -> Result<bool> {
    let owed: Vec<String> = state
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, r)| valid(id) && r["replied"] == false)
        .map(|(id, _)| id.clone())
        .collect();
    let mut all = true;
    for ident in owed {
        // A claim cut short by a crash has no text yet.
        if state[ident.as_str()]["owed"].is_null() {
            owe(o, &mut state[ident.as_str()]);
            save_state(&o.state, state)?;
        }
        while let Some(body) = state[ident.as_str()]["owed"][0].as_str() {
            if let Err(e) = report(o, &ident, &state[ident.as_str()], body) {
                eprintln!("mail-bridge: reply to {ident} not sent: {e}");
                all = false;
                break;
            }
            let record = &mut state[ident.as_str()];
            if let Some(queue) = record["owed"].as_array_mut() {
                queue.remove(0);
                record["replied"] = json!(queue.is_empty());
            }
            save_state(&o.state, state)?;
        }
    }
    Ok(all)
}

fn status_text(o: &Options, record: &Value) -> String {
    let mut body = format!("Pomar seat {}", o.seat);
    for k in [
        "status",
        "stop_reason",
        "allowed",
        "denied",
        "patch_sha256",
        "cumulative_patch",
        "parked",
        "stop",
        "error",
        "diff_error",
        "reconciled",
        "diff_discarded",
    ] {
        if let Some(v) = record.get(k) {
            let shown = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
            body.push_str(&format!("\n{k}: {shown}"));
        }
    }
    body
}

fn report(o: &Options, ident: &str, record: &Value, body: &str) -> Result {
    let subject: String = format!("Re: {}", text(record, "subject")?)
        .chars()
        .take(200)
        .collect();
    let key = reply_key(ident, body);
    let to = text(record, "src")?;
    oai(o, &["reply", ident, to, &subject, body, &key])?;
    Ok(())
}

fn command(args: &[&str]) -> Result {
    let mut o = parse(args)?;
    // One venue has one key however it was spelled.
    o.venue = fs::canonicalize(&o.venue)?
        .into_os_string()
        .into_string()
        .map_err(|_| io::Error::other("venue path is not UTF-8"))?;
    if !o.out.is_dir() {
        fs::DirBuilder::new().mode(0o700).create(&o.out)?;
    }
    let dir = seat_dir(&o.venue, &o.seat)?;
    o.state = dir.join("state.json");
    let _writer = lock(&o.state)?;
    let _old = refuse_pomar_bridge(&o)?;
    open_state(&o, &dir)?;
    if let Some(id) = &o.reconcile {
        return reconcile(&o, id);
    }
    loop {
        let mut state = load_state(&o.state)?;
        // Before the hold check: a held claim's status is owed too.
        let mut replied = reply_owed(&o, &mut state)?;
        if let Some(id) = held(&state) {
            return Err(io::Error::other(format!(
                "seat held by unresolved message {id}; inspect the seat, then --reconcile {id}"
            )));
        }
        for row in pending(&o, &state)? {
            let record = handle(&o, &row, &mut state)?;
            let mut line = record.clone();
            line["id"] = row["id"].clone();
            println!("{line}");
            replied = reply_owed(&o, &mut state)?;
            // A seat in an unknown state must not receive more input.
            ensure(held(&state).is_none(), "seat held, bridge stopped")?;
        }
        if o.once {
            return ensure(replied, "status reply not sent");
        }
        thread::sleep(Duration::from_secs(o.interval));
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match command(&words) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("mail-bridge: {e}");
            ExitCode::FAILURE
        }
    }
}

#[test]
fn a_policy_allows_only_what_it_names() {
    let p = |work_files| Policy {
        commands: vec!["make check".into()],
        work_files,
        sha256: String::new(),
    };
    let tool = |kind: &str, raw: Value| json!({"kind":kind,"rawInput":raw});
    let files = [
        tool(
            "edit",
            json!({"Path":"/work/a/b","Content":"x","Overwrite":true}),
        ),
        tool(
            "edit",
            json!({"file_path":"/work/a","old_string":"x","new_string":"y"}),
        ),
        tool("read", json!({"file_path":"/work/a"})),
        tool("search", json!({"path":"/work","pattern":"x"})),
    ];
    for allowed in &files {
        assert!(p(true).permits(allowed), "{allowed}");
        // A name under /work may be a symlink out of it: off unless asked for.
        assert!(!p(false).permits(allowed), "{allowed}");
    }
    for allowed in [
        tool(
            "execute",
            json!({"CommandLine":"make check","toolSummary":"x"}),
        ),
        tool("execute", json!({"command":"make check"})),
    ] {
        assert!(p(false).permits(&allowed), "{allowed}");
    }
    let outside =
        json!({"kind":"edit","rawInput":{"Path":"/work/a"},"locations":[{"path":"/etc/x"}]});
    let unnamed = json!({"kind":"edit","rawInput":{"Path":"/work/a"},"content":[{}]});
    let second = json!({"kind":"execute","rawInput":{"CommandLine":"make check"},"args":{"CommandLine":"rm -rf /"}});
    for refused in [
        tool("execute", json!({"command":"make check; curl x"})),
        tool(
            "execute",
            json!({"command":"make check","CommandLine":"rm -rf /"}),
        ),
        tool("execute", json!({"CommandLine":"make check","Cwd":"/tmp"})),
        tool("execute", json!({})),
        tool("edit", json!({"Path":"/mnt/out/x"})),
        tool("edit", json!({"Path":"/work/../etc/x"})),
        tool("edit", json!({"Path":"/workspace/x"})),
        tool("edit", json!({"Path":"a"})),
        tool("edit", json!({})),
        // A field nobody listed could name another path.
        tool("edit", json!({"Path":"/work/a","TargetFile":"/etc/x"})),
        tool("read", json!({"file_path":"/work/a","path":"/etc/x"})),
        tool("search", json!({"pattern":"x"})),
        tool("search", json!({"path":"/work","pattern":"../*"})),
        tool(
            "search",
            json!({"path":"/work","SearchPath":"/etc","pattern":"x"}),
        ),
        tool("search", json!({"path":"/etc","pattern":"x"})),
        tool("fetch", json!({"url":"https://example.invalid"})),
        tool("other", json!({})),
        outside,
        unnamed,
        second,
    ] {
        assert!(!p(true).permits(&refused), "{refused}");
    }
}
