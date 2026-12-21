//! The host bridge: stages the mail a seat receives in a private ledger, hands each message to a transport
//! command, and posts its validated output as a threaded reply under a send key saved before the first attempt.
//! The contract is `docs/design/bridge.md` of the Go reference branch; this module is its Rust port, and
//! `docs/design/bridge-rust-plan.md` records where it deliberately differs.

pub mod ledger;
pub mod runner;
pub mod transport;

use crate::files::Profile;
use crate::http::{self, Http};
use crate::{json, Result, Stop};
use ledger::{Identity, Ledger, Reply};
use runner::{Bridge, Message, PostError, Poster, Row, Source};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::Duration;

pub const HELP: &str = "openagentinbox-client --seat NAME bridge --origin ORIGIN --transport-cmd \"PROGRAM [ARG...]\" --state-dir DIR [--max-concurrent N] [--max-attempts N] [--timeout DURATION]

Relays the seat's mail to a command on this host and posts what the command prints as a threaded reply. The command is
split on spaces (no quoting, no shell) and receives one JSON message on stdin and a minimal environment; it must print one
JSON object {reply_to,to,subject,body}. It may run again for a message after a crash, so make its effects idempotent
on the input_id it is given. It must read its whole input. Mail that arrived before the first run is not replayed.";

thread_local! {
    /// One client per thread: the connection pool is not shared between the workers.
    static CLIENT: std::cell::RefCell<Option<Http>> = const { std::cell::RefCell::new(None) };
}

fn api(p: &Profile, route: &str, body: Option<String>) -> Result<Vec<u8>> {
    CLIENT.with(|c| {
        let mut c = c.borrow_mut();
        if c.is_none() {
            *c = Some(Http::new()?);
        }
        c.as_ref()
            .map_or_else(|| Err("no client".into()), |h| h.api(p, route, body, None))
    })
}

fn is_auth(e: &crate::Error) -> bool {
    matches!(http::status_of(e), Some(401 | 403))
        || e.downcast_ref::<runner::AuthRefused>().is_some()
}

fn text_field(m: &[(String, &[u8])], name: &str) -> Result<String> {
    json::string_field(m, name).ok_or_else(|| format!("{name} is not a string").into())
}

fn whole(raw: &[u8]) -> Option<i64> {
    std::str::from_utf8(raw).ok()?.trim().parse().ok()
}

/// The seat's inbox and messages through the client's own routes.
pub struct MailSource(pub Profile);

impl Source for MailSource {
    fn page(&self, before: i64) -> Result<(Vec<Row>, i64)> {
        let route = if before > 0 {
            format!("inbox?folder=inbox&before={before}")
        } else {
            "inbox?folder=inbox".to_string()
        };
        let answer = api(&self.0, &route, None)?;
        let m = json::members(&answer).ok_or("unexpected inbox answer")?;
        let mut rows = Vec::new();
        for (k, v) in &m {
            if json::names(k, "rows") && *v != b"null" {
                for e in json::elements(v).ok_or("unexpected inbox rows")? {
                    let r = json::members(e).ok_or("unexpected inbox row")?;
                    let seq = r
                        .iter()
                        .rfind(|(k, _)| json::names(k, "seq"))
                        .and_then(|(_, v)| whole(v))
                        .ok_or("inbox row without a seq")?;
                    rows.push(Row {
                        seq,
                        id: text_field(&r, "id")?,
                        src: text_field(&r, "src")?,
                    });
                }
            }
        }
        let mut next = 0;
        for (k, v) in &m {
            if json::names(k, "next") && *v != b"null" {
                next = match v.first() {
                    Some(b'"') => json::text(v).and_then(|t| t.parse().ok()),
                    _ => whole(v),
                }
                .ok_or("invalid inbox cursor")?;
            }
        }
        Ok((rows, next))
    }

    fn read(&self, id: &str) -> Result<Message> {
        let answer = api(
            &self.0,
            &format!("message/{}", crate::text::path_escape(id.as_bytes())),
            None,
        )?;
        let m = json::members(&answer).ok_or("unexpected message answer")?;
        Ok(Message {
            id: text_field(&m, "id")?,
            from: text_field(&m, "src")?,
            subject: text_field(&m, "subject")?,
            body: text_field(&m, "body")?,
            thread: text_field(&m, "thread")?,
        })
    }
}

/// Posts a threaded reply under a caller-chosen send key.
pub struct MailPoster(pub Profile);

impl Poster for MailPoster {
    fn post(&self, r: &Reply, key: &str) -> std::result::Result<String, PostError> {
        let body = json::object(&[
            ("to", json::quote(&r.to)),
            ("subject", json::quote(&r.subject)),
            ("body", json::quote(&r.body)),
            ("key", json::quote(key)),
            ("intent", json::quote("fyi")),
            ("replyTo", json::quote(&r.reply_to)),
        ]);
        match api(&self.0, "send", Some(body)) {
            Ok(answer) => json::members(&answer)
                .and_then(|m| json::string_field(&m, "id"))
                .filter(|id| !id.is_empty())
                .ok_or_else(|| {
                    PostError::Unknown("the daemon answered a send without a message id".into())
                }),
            Err(e) => Err(match http::status_of(&e) {
                // 401 and 403: the credential, which no message can fix
                Some(401 | 403) => PostError::Auth(e.to_string()),
                // the outcome is not known: the same request goes again
                Some(408 | 425 | 429) => PostError::Unknown(e.to_string()),
                Some(s) if s >= 500 => PostError::Unknown(e.to_string()),
                Some(s) if s >= 400 => PostError::Refused(e.to_string()),
                _ => PostError::Unknown(e.to_string()),
            }),
        }
    }
}

#[derive(Debug)]
struct Options {
    origin: String,
    command: String,
    state_dir: PathBuf,
    max_concurrent: usize,
    max_attempts: i64,
    timeout: Duration,
}

/// A Go-style duration: a sequence of numbers each with a unit of h, m, s, ms.
fn duration(s: &str) -> Option<Duration> {
    let (mut total, mut rest) = (0f64, s);
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let n = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .filter(|&i| i > 0)?;
        let value: f64 = rest[..n].parse().ok()?;
        rest = &rest[n..];
        let (unit, len) = if rest.starts_with("ms") {
            (0.001, 2)
        } else if rest.starts_with('h') {
            (3600.0, 1)
        } else if rest.starts_with('m') {
            (60.0, 1)
        } else if rest.starts_with('s') {
            (1.0, 1)
        } else {
            return None;
        };
        total += value * unit;
        rest = &rest[len..];
    }
    Some(Duration::from_secs_f64(total))
}

fn options(a: &[&str], p: &Profile) -> Result<Options> {
    let (mut origin, mut command, mut dir) = (None, None, None);
    let (mut conc, mut attempts, mut timeout) = (1i64, 5i64, Duration::from_secs(15 * 60));
    let mut i = 0;
    while i < a.len() {
        let arg = a[i].trim_start_matches('-');
        if !a[i].starts_with("--") && !a[i].starts_with('-') {
            return Err(HELP.into());
        }
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (arg, None),
        };
        let value = match inline {
            Some(v) => v,
            None => {
                i += 1;
                a.get(i).ok_or(HELP)?.to_string()
            }
        };
        match name {
            "origin" => origin = Some(value),
            "transport-cmd" => command = Some(value),
            "state-dir" => dir = Some(value),
            "max-concurrent" => {
                conc = value
                    .parse()
                    .map_err(|_| "--max-concurrent is not a number")?
            }
            "max-attempts" => {
                attempts = value
                    .parse()
                    .map_err(|_| "--max-attempts is not a number")?
            }
            "timeout" => timeout = duration(&value).ok_or("--timeout is not a duration")?,
            _ => return Err(HELP.into()),
        }
        i += 1;
    }
    if origin.as_deref() != Some(p.origin.as_str()) {
        return Err("--origin must be the origin of the seat's profile".into());
    }
    let (Some(command), Some(dir)) = (
        command.filter(|c| !c.trim().is_empty()),
        dir.filter(|d| !d.is_empty()),
    ) else {
        return Err(HELP.into());
    };
    if !(1..=16).contains(&conc)
        || !(1..=50).contains(&attempts)
        || timeout < Duration::from_secs(1)
        || timeout > Duration::from_secs(24 * 3600)
    {
        return Err("--max-concurrent, --max-attempts or --timeout is out of range".into());
    }
    let dir = std::path::absolute(dir)?;
    Ok(Options {
        origin: p.origin.clone(),
        command,
        state_dir: dir,
        max_concurrent: conc as usize,
        max_attempts: attempts,
        timeout,
    })
}

/// The `bridge` seat command.
pub fn run(p: &Profile, a: &[&str], stop: &Stop) -> Result<()> {
    let o = options(a, p)?;
    let who = api(p, "whoami", None)?;
    let m = json::members(&who).ok_or("unexpected whoami answer")?;
    let mailbox_id = json::string_field(&m, "mailbox_id").unwrap_or_default();
    if json::string_field(&m, "name").as_deref() != Some(p.name.as_str()) || mailbox_id.len() != 32
    {
        return Err("authenticated mailbox identity differs from the seat's profile".into());
    }
    let source = MailSource(p.clone());
    let (rows, _) = source.page(0)?;
    let top = rows.first().map_or(0, |r| r.seq);
    let identity = Identity {
        origin: p.origin.clone(),
        seat: p.name.clone(),
        mailbox_id,
    };
    let ledger = Ledger::open(&o.state_dir, identity.clone(), top)?;
    let poster = MailPoster(p.clone());
    let log = |s: &str| eprintln!("{} {s}", ledger::now());
    let b = Bridge {
        ledger: Mutex::new(ledger),
        source: &source,
        poster: &poster,
        identity,
        command: o.command.split_whitespace().map(String::from).collect(),
        timeout: o.timeout,
        max_concurrent: o.max_concurrent,
        max_attempts: o.max_attempts,
        cancel: &stop.ended,
        workers_started: Default::default(),
        log: &log,
    };
    let _ = o.origin;
    run_loop(p, &b, top, stop)
}

/// Scans and passes, then waits on the daemon's watch cursor. A wake only says to scan; the scan reads the inbox.
/// Failures are retried with a growing delay; a refused credential or a mailbox behind the ledger stops the bridge.
fn run_loop(p: &Profile, b: &Bridge, mut cursor: i64, stop: &Stop) -> Result<()> {
    let mut delay = Duration::from_secs(1);
    let sleep = |d: Duration| {
        let end = std::time::Instant::now() + d;
        while !stop.ended.load(Ordering::SeqCst) && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    while !stop.ended.load(Ordering::SeqCst) {
        // While scanning and running transports a first signal asks for a clean stop (the second ends the program).
        stop.watching.store(false, Ordering::SeqCst);
        stop.service.store(true, Ordering::SeqCst);
        let scan = b.scan();
        let (moved, pass) = b.pass();
        if stop.ended.load(Ordering::SeqCst) {
            return Ok(());
        }
        let errors: Vec<crate::Error> = scan.err().into_iter().chain(pass).collect();
        if let Some(e) = errors.iter().find(|e| runner::is_rollback(e) || is_auth(e)) {
            return Err(e.to_string().into());
        }
        if !errors.is_empty() {
            for e in &errors {
                eprintln!("{e}");
            }
            sleep(delay);
            delay = (delay * 2).min(Duration::from_secs(30));
            continue;
        }
        delay = Duration::from_secs(1);
        if moved {
            continue; // more may be waiting, and a thread that was blocked can go on
        }
        // Idle: nothing is running, so a signal may end the program at once, as it ends `watch`.
        stop.service.store(false, Ordering::SeqCst);
        stop.watching.store(true, Ordering::SeqCst);
        match api(p, &format!("watch?wait=50&after={cursor}"), None) {
            Ok(answer) => {
                let m = json::members(&answer).ok_or("unexpected watch answer")?;
                let reached = m
                    .iter()
                    .rfind(|(k, _)| json::names(k, "cursor"))
                    .and_then(|(_, v)| whole(v))
                    .unwrap_or(0);
                cursor = cursor.max(reached);
            }
            Err(e) if is_auth(&e) => return Err(e),
            Err(e) => {
                eprintln!("{e}");
                stop.service.store(true, Ordering::SeqCst);
                stop.watching.store(false, Ordering::SeqCst);
                sleep(delay);
                delay = (delay * 2).min(Duration::from_secs(30));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> Profile {
        Profile {
            origin: "http://127.0.0.1:1".into(),
            name: "worker".into(),
            token: "t".into(),
            read_origin: String::new(),
        }
    }
    fn opts(a: &[&str]) -> Result<Options> {
        options(a, &profile())
    }
    const OK: [&str; 6] = [
        "--origin",
        "http://127.0.0.1:1",
        "--transport-cmd",
        "echo hi",
        "--state-dir",
        "st",
    ];

    #[test]
    fn flags_are_parsed_with_the_documented_defaults_and_limits() {
        let o = opts(&OK).unwrap();
        assert_eq!(
            (o.max_concurrent, o.max_attempts, o.timeout),
            (1, 5, Duration::from_secs(900))
        );
        assert!(o.state_dir.is_absolute());
        let mut a = OK.to_vec();
        a.extend([
            "--max-concurrent=4",
            "--max-attempts",
            "7",
            "--timeout",
            "1m30s",
        ]);
        let o = opts(&a).unwrap();
        assert_eq!(
            (o.max_concurrent, o.max_attempts, o.timeout),
            (4, 7, Duration::from_secs(90))
        );
    }

    #[test]
    fn a_wrong_origin_missing_flags_and_out_of_range_values_are_refused() {
        assert!(opts(&[
            "--origin",
            "http://elsewhere",
            "--transport-cmd",
            "x",
            "--state-dir",
            "s"
        ])
        .unwrap_err()
        .to_string()
        .contains("--origin"));
        assert!(opts(&["--origin", "http://127.0.0.1:1"]).is_err());
        assert!(opts(&[
            "--origin",
            "http://127.0.0.1:1",
            "--transport-cmd",
            "  ",
            "--state-dir",
            "s"
        ])
        .is_err());
        for bad in [
            ["--max-concurrent", "0"],
            ["--max-concurrent", "17"],
            ["--max-attempts", "0"],
            ["--max-attempts", "51"],
            ["--timeout", "999ms"],
            ["--timeout", "25h"],
        ] {
            let mut a = OK.to_vec();
            a.extend(bad);
            assert!(
                opts(&a).unwrap_err().to_string().contains("out of range"),
                "{bad:?}"
            );
        }
        for bad in [
            ["--timeout", "soon"],
            ["--max-attempts", "x"],
            ["--nope", "1"],
        ] {
            let mut a = OK.to_vec();
            a.extend(bad);
            assert!(opts(&a).is_err(), "{bad:?}");
        }
        assert!(opts(&["stray"]).is_err());
    }

    #[test]
    fn durations_follow_go_syntax() {
        assert_eq!(duration("20s"), Some(Duration::from_secs(20)));
        assert_eq!(duration("1h30m"), Some(Duration::from_secs(5400)));
        assert_eq!(duration("1.5s"), Some(Duration::from_millis(1500)));
        assert_eq!(duration("250ms"), Some(Duration::from_millis(250)));
        for bad in ["", "s", "10", "1x", "1h 2m", "-5s"] {
            assert_eq!(duration(bad), None, "{bad:?}");
        }
    }
}
