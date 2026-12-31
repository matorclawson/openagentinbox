//! openagentinbox connects a local harness to one remote workspace. What it does is fixed by
//! the cases in contracts/v1.

mod admin;
mod batch;
mod files;
mod host;
mod http;
mod json;
mod mcp;
mod notify;
mod onboard;
mod paths;
mod seat;

mod supervise;
mod text;
mod tmux;
mod watch;

use files::Profile;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

/// Held while a file is written or replaced, so that a signal never ends the program in the middle of it.
pub static COMMIT: Mutex<()> = Mutex::new(());

/// What a signal has to respect before it ends the program.
#[derive(Default)]
pub struct Stop {
    /// Set by `serve` and `supervise`: a first signal asks them to end after their drain instead of
    /// ending the program at once.
    pub service: AtomicBool,
    /// A signal came while `service` was set.
    pub ended: AtomicBool,
    pub watching: AtomicBool,
    pub terminal: Mutex<Option<String>>,
}

const VERSION: &str = include_str!("../../VERSION");
const USAGE: &str = "openagentinbox [--seat NAME] mcp | whoami | authorization | onboard ORIGIN [--watch] | verify ORIGIN CURRENT_NAME [MAILBOX_ID] | use-name ORIGIN CURRENT_NAME MAILBOX_ID | bind ORIGIN --token-stdin | login ORIGIN | status ORIGIN | tickets ORIGIN DIRECTORY | join ORIGIN NAME [--ticket-stdin] | admin archive|unarchive ORIGIN NAME... [--dry-run] | host-info ORIGIN | handshake ORIGIN DIRECTORY | inbox|sent [BEFORE] | threads inbox|sent [--search QUERY] [BEFORE] | thread ROOT [BEFORE] | read ID | email-original ID | email-file TO SUBJECT BODY FILE [UUID] | send TO SUBJECT BODY [UUID] | request|urgent TO SUBJECT BODY [UUID] | reply ID TO SUBJECT BODY [UUID] | send-batch < JSONL | receipt ID | alerts | mail-counts | request-action accept|defer|resolve|decline ID [RFC3339] | watch | notify help | notify supervise [status] CONFIG";
const SEAT_COMMANDS: &[&str] = &[
    "peek",
    "submit",
    "events",
    "search",
    "directory",
    "mcp",
    "mail-counts",
    "sent",
    "thread",
    "threads",
    "receipt",
    "reply",
    "alerts",
    "authorization",
    "notify",
    "whoami",
    "use-name",
    "bind",
    "verify",
    "inbox",
    "read",
    "send",
    "send-batch",
    "watch",
    "join",
    "request",
    "urgent",
    "request-action",
    "email-file",
    "email-original",
    "export",
];

fn print(bytes: &[u8]) -> Result<()> {
    let mut out = std::io::stdout().lock();
    out.write_all(bytes)?;
    out.flush()?;
    Ok(())
}

/// The mailbox the credential opens must be the one expected.
fn verify(http: &http::Http, p: &Profile, name: &str, id: &str) -> Result<Vec<u8>> {
    let answer = http.api(p, "whoami", None, None)?;
    let matches = json::members(&answer).is_some_and(|members| {
        let found = json::string_field(&members, "name");
        let mailbox = json::string_field(&members, "mailbox_id");
        found.as_deref() == Some(name)
            && mailbox.is_some_and(|m| m.len() == 32 && (id.is_empty() || m == id))
    });
    if !matches {
        return Err("authenticated mailbox identity differs from the expected mapping".into());
    }
    Ok(answer)
}

fn uuid() -> Result<String> {
    let mut b = files::random::<16>()?;
    b[6] = b[6] & 15 | 64;
    b[8] = b[8] & 63 | 128;
    let h: String = b.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    ))
}

/// The body of a new message. `a` is TO SUBJECT BODY, with ID before them for a reply.
fn message(command: &str, arguments: &[OsString]) -> Result<String> {
    const LIMIT: u64 = 96 << 10;
    let mut a: Vec<String> = arguments
        .iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    let mut file = None;
    if command == "email-file" {
        let path = PathBuf::from(&arguments[3]);
        let mut data = Vec::new();
        std::fs::File::open(&path)?
            .take(LIMIT + 1)
            .read_to_end(&mut data)?;
        if data.len() as u64 > LIMIT {
            return Err("attachment exceeds 96 KiB".into());
        }
        let name = path
            .file_name()
            .map_or_else(|| arguments[3].to_string_lossy(), |n| n.to_string_lossy())
            .into_owned();
        file = Some((name, data));
        a.remove(3);
    }
    let mut parent = String::new();
    if command == "reply" {
        if a.len() < 4 {
            return Err("reply ID TO SUBJECT BODY [UUID]".into());
        }
        parent = a.remove(0);
    }
    if !(3..=4).contains(&a.len()) {
        return Err(USAGE.into());
    }
    let generated = uuid()?;
    let key = a.get(3).cloned().unwrap_or(generated);
    eprintln!("Retry key: {key}");
    let intent = if matches!(command, "request" | "urgent") {
        command
    } else {
        "fyi"
    };
    let mut fields = vec![("body", json::quote(&a[2]))];
    if let Some((name, data)) = &file {
        use base64::Engine;
        fields.push((
            "fileData",
            json::quote(&base64::engine::general_purpose::STANDARD.encode(data)),
        ));
        fields.push(("fileName", json::quote(name)));
    }
    fields.extend([
        ("intent", json::quote(intent)),
        ("key", json::quote(&key)),
        ("replyTo", json::quote(&parent)),
        ("subject", json::quote(&a[1])),
        ("to", json::quote(&a[0])),
    ]);
    Ok(json::object(&fields))
}

/// Prints a report and fails unless it is good.
fn print_report(report: Result<(String, bool)>, bad: &str) -> Result<()> {
    let (text, good) = report?;
    print!("{text}");
    if good {
        Ok(())
    } else {
        Err(bad.into())
    }
}

/// The onboarding watcher of one paired workspace, for `serve` and `supervise`.
fn onboarding_runner(home: &std::path::Path) -> supervise::Run {
    let home = home.to_path_buf();
    Arc::new(move |origin, ctl| onboard::onboard(&home, origin, true, Some(ctl)))
}

fn service_serve(home: &std::path::Path, a: &[&str], stop: &Stop) -> Result<()> {
    match a {
        [] => {
            stop.service.store(true, Ordering::SeqCst);
            let home_owned = home.to_path_buf();
            let agent: supervise::ServeAgentRun = Arc::new(move |name, c, tmux, socket, ctl| {
                notify::serve_agent(&home_owned, name, c, tmux, socket, ctl)
            });
            supervise::serve(
                home,
                &stop.ended,
                agent,
                onboarding_runner(home),
                std::time::Duration::from_secs(5),
            )
        }
        ["status"] => print_report(
            supervise::serve_status(home),
            "not everything watched is connected",
        ),
        ["refresh" | "install" | "uninstall", ..] => {
            Err("service lifecycle is managed by Nonlinear, use openagentinbox service plan".into())
        }
        _ => Err(notify::HELP.into()),
    }
}

fn service_supervise(home: &std::path::Path, a: &[&str], stop: &Stop) -> Result<()> {
    match a {
        [config] => {
            stop.service.store(true, Ordering::SeqCst);
            let home_owned = home.to_path_buf();
            let agent: supervise::AgentRun =
                Arc::new(move |name, wake, ctl| notify::listen_agent(&home_owned, name, wake, ctl));
            supervise::supervise(
                std::path::Path::new(config),
                &stop.ended,
                agent,
                onboarding_runner(home),
                std::time::Duration::from_secs(5),
            )
        }
        ["status", config] => print_report(
            supervise::supervise_status(std::path::Path::new(config)),
            "not everything configured is connected",
        ),
        _ => Err(notify::HELP.into()),
    }
}

fn run(arguments: Vec<OsString>, stop: &Stop) -> Result<()> {
    let words: Vec<String> = arguments
        .iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    let mut words: Vec<&str> = words.iter().map(String::as_str).collect();
    let mut raw = &arguments[..];
    if words == ["version"] {
        println!("{}", VERSION.trim());
        return Ok(());
    }
    if words.first().is_none_or(|w| *w == "help") {
        println!("{USAGE}");
        return Ok(());
    }
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .ok_or("$HOME is not defined")?;
    let mut seat = "";
    if words[0] == "--seat" {
        if words.len() < 3 || !text::safe_name(words[1]) {
            return Err("expected --seat NAME and a seat command".into());
        }
        seat = words[1];
        words.drain(..2);
        raw = &raw[2..];
        if !SEAT_COMMANDS.contains(&words[0]) {
            return Err("expected a seat command".into());
        }
    }
    let command = words[0];
    let a = &words[1..];
    let raw = &raw[1..];
    // These serve many agents, so they read no single profile first.
    if seat.is_empty() && command == "migrate-paths" && a.is_empty() {
        println!("{}", paths::migrate(&home)?);
        return Ok(());
    }
    if matches!(paths::select(&home)?, paths::ProfileRoot::Legacy(_))
        && !(command == "read" && a.len() == 2 && a[1] == "--peek")
        && !matches!(
            command,
            "inbox"
                | "sent"
                | "whoami"
                | "authorization"
                | "peek"
                | "search"
                | "receipt"
                | "thread"
                | "threads"
                | "events"
                | "directory"
                | "alerts"
                | "mail-counts"
                | "export"
                | "host-info"
                | "status"
        )
    {
        return Err("legacy profiles are read-only. Run openagentinbox migrate-paths".into());
    }
    if seat.is_empty() && command == "notify" && a.first() == Some(&"serve") {
        return service_serve(&home, &a[1..], stop);
    }
    if seat.is_empty() && command == "notify" && a.len() >= 2 && a[0] == "supervise" {
        return service_supervise(&home, &a[1..], stop);
    }
    if command == "onboard" && (a.len() == 1 || a.len() == 2 && a[1] == "--watch") {
        let watch = a.len() == 2;
        // A signal ends a watching onboard with status 0, as it ends `watch`.
        stop.watching.store(watch, Ordering::SeqCst);
        return onboard::onboard(&home, a[0], watch, None);
    }
    let http = http::Http::new()?;
    let origin = |value: &str| -> Result<()> {
        if text::valid_origin(value) {
            Ok(())
        } else {
            Err("invalid origin".into())
        }
    };
    if seat.is_empty() && command == "admin" {
        return admin::run(&http, a, &mut std::io::stdout());
    }
    match (command, a.len()) {
        ("login", 1) => return host::login(&http, &home, a[0], stop),
        ("status", 1) => {
            origin(a[0])?;
            let p = files::read_profile(&host::path(&home, a[0])?)?;
            return print(&http.api(&p, "pair/status", None, None)?);
        }
        ("onboard", 2) if a[1] == "--install-worker" => {
            return Err("use Nonlinear to provision onboard ORIGIN --watch".into())
        }
        ("host-info", 1) => {
            origin(a[0])?;
            return host::info(&http, a[0]);
        }
        ("handshake" | "tickets", 2) => {
            origin(a[0])?;
            return host::tickets(&http, &home, command, a[0], a[1]);
        }
        _ => {}
    }
    // Only here is one profile needed, so only from here does the configuration directory matter.
    let explicit = std::env::var_os("OPENAGENTINBOX_PROFILE").filter(|p| !p.is_empty());
    let named = std::env::var_os("OPENAGENTINBOX_SEATS_DIR").filter(|p| !p.is_empty());
    let seats = || match &named {
        Some(dir) => Ok(PathBuf::from(dir)),
        None => crate::paths::config_dir(&home).map(|dir| dir.join("seats")),
    };
    // The agent that the tmux session names, where nothing else says which.
    let mut detected = None;
    let path = match explicit {
        _ if !seat.is_empty() => seats()?.join(format!("{seat}.json")),
        Some(file) => PathBuf::from(file),
        None => {
            // `bind` and `join` write a profile, so they take no guess.
            let reads = !matches!(command, "bind" | "join");
            if reads && named.is_some() {
                let dir = seats()?;
                let name = seat::detect(&dir)?;
                let file = dir.join(format!("{name}.json"));
                detected = Some(name);
                file
            } else {
                let dir = crate::paths::config_dir(&home)?;
                let default = dir.join("agent.json");
                let found = (reads && !default.exists() && dir.join("seats").is_dir())
                    .then(|| seat::detect(&dir.join("seats")).ok())
                    .flatten();
                match found {
                    Some(name) => {
                        let file = dir.join("seats").join(format!("{name}.json"));
                        detected = Some(name);
                        file
                    }
                    None => default,
                }
            }
        }
    };
    if command == "bind" {
        if seat.is_empty() || a.len() != 2 || !text::valid_origin(a[0]) || a[1] != "--token-stdin" {
            return Err("use --seat NAME bind ORIGIN --token-stdin".into());
        }
        let p = Profile {
            origin: a[0].into(),
            name: seat.into(),
            token: host::secret_from_stdin()?,
            read_origin: String::new(),
        };
        if !text::credential(&p.token) {
            return Err("invalid credential".into());
        }
        verify(&http, &p, seat, "")?;
        return files::install_profile(&paths::writable(&path)?, &p);
    }
    if command == "join" && (a.len() == 2 || a.len() == 3 && a[2] == "--ticket-stdin") {
        if !seat.is_empty() && a[1] != seat {
            return Err("join name differs from selected seat".into());
        }
        // The pairing looked up below is in the configuration directory, also for a named profile:
        // refuse before writing one.
        crate::paths::config_dir(&home)?;
        let p = files::ensure(&paths::writable(&path)?, a[0], a[1])?;
        // The owner sees which machine asks, and whether it is a paired client.
        let mut fields = vec![
            ("host", json::quote(&host::name()?)),
            ("name", json::quote(&p.name)),
        ];
        let paired = files::read_profile(&host::path(&home, &p.origin)?)
            .ok()
            .filter(|h| h.origin == p.origin);
        if a.len() == 3 {
            let ticket = host::secret_from_stdin()?;
            if ticket.len() != 43 {
                return Err("expected one roster ticket on stdin".into());
            }
            fields.push(("ticket", json::quote(&ticket)));
        }
        let token = paired.as_ref().map(|h| h.token.as_str());
        return print(&http.api(&p, "enroll", Some(json::object(&fields)), token)?);
    }
    let mut p = files::read_profile(&path)?;
    if !seat.is_empty() && p.name != seat {
        return Err("profile name differs from selected seat".into());
    }
    if detected.is_some_and(|name| p.name != name) {
        return Err("profile name differs from the detected agent".into());
    }
    if command == "notify" {
        // None: no such form of notify.
        return match notify::run(&http, &path, &p, a, stop)? {
            Some(()) => Ok(()),
            None => Err(notify::HELP.into()),
        };
    }
    let escaped = |i: usize| text::path_escape(raw[i].as_bytes());
    let before = |i: usize| text::query_escape(raw[i].as_bytes());
    let mut body = None;
    let route = match (command, a.len()) {
        ("use-name", 3) => {
            if seat.is_empty() || p.origin != a[0] || !text::safe_name(a[1]) || a[2].len() != 32 {
                return Err("use --seat OLD use-name ORIGIN CURRENT_NAME MAILBOX_ID".into());
            }
            verify(&http, &p, a[1], a[2])?;
            p.name = a[1].into();
            return files::install_profile(
                &paths::writable(&files::parent(&path).join(format!("{}.json", p.name)))?,
                &p,
            );
        }
        ("mcp", 0) => {
            return mcp::serve(
                &http,
                &p,
                &mut std::io::stdin().lock(),
                &mut std::io::stdout().lock(),
            )
        }
        ("verify", 2 | 3) => {
            if p.origin != a[0] {
                return Err("profile belongs to a different workspace".into());
            }
            return print(&verify(&http, &p, a[1], a.get(2).copied().unwrap_or(""))?);
        }
        ("send-batch", 0) => {
            return batch::send(
                &http,
                &p,
                &mut std::io::stdin().lock(),
                &mut std::io::stdout().lock(),
                uuid,
            )
        }
        ("authorization" | "whoami" | "alerts" | "mail-counts", 0) => command.to_string(),
        ("watch", 0) => return watch::run(&http, &path, &p, stop),
        ("sent" | "inbox", 0) => format!("inbox?folder={command}"),
        ("sent" | "inbox", 1) => format!("inbox?folder={command}&before={}", before(0)),
        ("threads", 3 | 4)
            if matches!(a[0], "inbox" | "sent")
                && a[1] == "--search"
                && !a[2].trim().is_empty() =>
        {
            format!(
                "threads?folder={}&q={}&before={}",
                a[0],
                before(2),
                if a.len() == 4 {
                    before(3)
                } else {
                    String::new()
                }
            )
        }
        ("threads", 1 | 2) if matches!(a[0], "inbox" | "sent") => match a.len() {
            1 => format!("threads?folder={}", a[0]),
            _ => format!("threads?folder={}&before={}", a[0], before(1)),
        },
        ("thread", 1) => format!("threads/{}", escaped(0)),
        ("thread", 2) => format!("threads/{}?before={}", escaped(0), before(1)),
        ("events", 0 | 1) => format!("events?after={}", a.first().unwrap_or(&"0").parse::<u64>()?),
        ("directory", 0) => "directory".into(),
        ("search", 1 | 2) => format!(
            "inbox?q={}&before={}",
            escaped(0),
            if a.len() == 2 {
                before(1)
            } else {
                String::new()
            }
        ),
        ("peek", 1) => format!("peek/{}", escaped(0)),
        ("submit", 0) => {
            let mut input = String::new();
            std::io::stdin().take(524289).read_to_string(&mut input)?;
            if input.len() > 524288 || !json::valid(input.as_bytes()) {
                return Err("expected a JSON submission under 512 KiB".into());
            }
            let val: serde_json::Value = serde_json::from_str(&input)?;
            for key in ["subject", "body", "key"] {
                if !val[key].as_str().is_some_and(|s| !s.trim().is_empty()) {
                    return Err("subject, body and a stable key are required".into());
                }
            }
            body = Some(input);
            "send".into()
        }
        ("read", 1) => format!("message/{}", escaped(0)),
        ("read", 2) if a[1] == "--peek" => format!("peek/{}", escaped(0)),
        ("export", _) => {
            let (mut after, mut bodies, mut limit) = (None, true, None);
            let mut i = 0;
            while i < a.len() {
                match a[i] {
                    "--no-bodies" => bodies = false,
                    "--limit" => {
                        i += 1;
                        let n = a.get(i).filter(|n| n.bytes().all(|c| c.is_ascii_digit()));
                        limit = Some(
                            n.and_then(|n| n.parse::<u32>().ok())
                                .filter(|n| (1..=200).contains(n))
                                .ok_or(USAGE)?,
                        );
                    }
                    word if !word.starts_with("--") && after.is_none() => after = Some(i),
                    _ => return Err(USAGE.into()),
                }
                i += 1;
            }
            let mut query = Vec::new();
            if let Some(i) = after {
                query.push(format!("after={}", escaped(i)));
            }
            if !bodies {
                query.push("bodies=0".to_string());
            }
            if let Some(n) = limit {
                query.push(format!("limit={n}"));
            }
            if query.is_empty() {
                "export".to_string()
            } else {
                format!("export?{}", query.join("&"))
            }
        }
        ("email-original" | "receipt", 1) => format!("{command}/{}", escaped(0)),
        ("request-action", 2 | 3) => {
            let until = match a.get(2) {
                Some(when) => text::rfc3339_millis(when).ok_or("invalid RFC 3339 time")?,
                None => 0,
            };
            body = Some(json::object(&[
                ("action", json::quote(a[0])),
                ("id", json::quote(a[1])),
                ("until", until.to_string()),
            ]));
            "request".into()
        }
        ("email-file", 4 | 5) | ("send" | "request" | "urgent", 3 | 4) | ("reply", 3..=5) => {
            body = Some(message(command, raw)?);
            "send".into()
        }
        _ => return Err(USAGE.into()),
    };
    let reads = command == "peek" || command == "export" || command == "read" && a.len() == 2;
    if reads && !p.read_origin.is_empty() {
        // The credential goes there, so the port may differ and the host may not.
        if !text::same_host(&p.origin, &p.read_origin) {
            return Err("read_origin must name the same host as origin".into());
        }
        p.origin = p.read_origin.clone();
    }
    print(&http.api(&p, &route, body, None)?)
}

pub fn execute(arguments: Vec<OsString>, json_errors: bool) {
    let stop = Arc::new(Stop::default());
    match signal_hook::iterator::Signals::new([
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGTERM,
    ]) {
        Ok(mut signals) => {
            let stop = stop.clone();
            std::thread::spawn(move || {
                for _ in signals.forever() {
                    // The first signal asks serve and supervise to drain and end; another ends the
                    // program at once.
                    if stop.service.load(Ordering::SeqCst)
                        && !stop.ended.swap(true, Ordering::SeqCst)
                    {
                        continue;
                    }
                    let _held = COMMIT.lock();
                    host::restore_terminal(&stop);
                    std::process::exit(if stop.watching.load(Ordering::SeqCst) {
                        0
                    } else {
                        1
                    });
                }
            });
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
    if let Err(e) = run(arguments, &stop) {
        if json_errors {
            let status = http::status_of(&e);
            let code = match status {
                Some(401) => "unauthorized",
                Some(403) => "forbidden",
                Some(404) => "not_found",
                Some(409) => "conflict",
                Some(429) => "rate_limited",
                Some(500..) => "server",
                Some(_) => "request",
                None => "local_or_transport",
            };
            eprintln!(
                "{}",
                serde_json::json!({"error":code,"status":status,"retryable":matches!(status,Some(429|503)),"next":if status==Some(401){"verify the selected seat"}else{"check the request and reuse the submission key on retry"}})
            );
        } else {
            eprintln!("{e}");
        }
        std::process::exit(1);
    }
}

pub fn usage() -> &'static str {
    USAGE
}
pub fn profile_directory(home: &std::path::Path) -> Result<PathBuf> {
    paths::config_dir(home)
}

pub fn migrate_profiles(home: &std::path::Path) -> Result<String> {
    paths::migrate(home)
}
