//! The transport: a command that receives one JSON envelope on stdin and prints one JSON reply on stdout. It runs
//! without a shell, with an environment of PATH and LANG only, in its own process group that is killed at the
//! timeout, with its output bounded but always drained.

use crate::{json, Result};
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const MAX_OUTPUT_BYTES: usize = 256 << 10;
pub const MAX_STDERR_BYTES: usize = 16 << 10;
const MAX_SUBJECT: usize = 240; // characters, as the daemon
const MAX_BODY: usize = 48000; // characters, as the daemon

/// The dead-letter reason for output that carries structured data with a reply (the v1 rule).
pub const STRUCTURED_UNSUPPORTED: &str = "structured_with_reply_unsupported";

/// The one JSON object a transport receives. It holds the message and nothing of the profile or the token.
pub struct Envelope {
    pub seat: String,
    pub message_id: String,
    pub thread_id: String,
    pub from: String,
    pub subject: String,
    pub body: String,
    /// Stable for a message across attempts and restarts: a transport that can run twice keys its side effects on it.
    pub input_id: String,
    pub attempt: i64,
}

impl Envelope {
    pub fn encode(&self) -> String {
        json::object(&[
            ("event", json::quote("message")),
            ("seat", json::quote(&self.seat)),
            ("message_id", json::quote(&self.message_id)),
            ("thread_id", json::quote(&self.thread_id)),
            ("from", json::quote(&self.from)),
            ("subject", json::quote(&self.subject)),
            ("body", json::quote(&self.body)),
            ("input_id", json::quote(&self.input_id)),
            ("attempt", self.attempt.to_string()),
        ])
    }
}

/// Keeps at most `max` bytes and reads on to the end, so a child that keeps writing is never blocked on a full pipe.
fn drain(mut r: impl Read, max: usize) -> (Vec<u8>, bool) {
    let (mut kept, mut over, mut buf) = (Vec::new(), false, [0u8; 8192]);
    loop {
        match r.read(&mut buf) {
            Ok(0) | Err(_) => return (kept, over),
            Ok(n) => {
                let room = max.saturating_sub(kept.len());
                if n > room {
                    over = true;
                }
                kept.extend_from_slice(&buf[..n.min(room)]);
            }
        }
    }
}

/// Runs `argv` and returns its stdout when it exited 0 within the limits.
pub fn run(argv: &[String], workdir: &Path, input: &[u8], timeout: Duration) -> Result<Vec<u8>> {
    let Some((program, args)) = argv.split_first() else {
        return Err("no transport command".into());
    };
    let path = std::env::var("PATH").unwrap_or_default();
    let mut child = Command::new(program)
        .args(args)
        .current_dir(workdir)
        .env_clear()
        .env("PATH", path)
        .env("LANG", "C")
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let pgid = child.id() as i32;
    let kill_group = || unsafe {
        libc::killpg(pgid, libc::SIGKILL);
    };
    let (mut stdin, stdout, stderr) = (
        child.stdin.take().ok_or("no stdin pipe")?,
        child.stdout.take().ok_or("no stdout pipe")?,
        child.stderr.take().ok_or("no stderr pipe")?,
    );
    let input = input.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input); // a child that does not read it is its own business
    });
    let out = std::thread::spawn(move || drain(stdout, MAX_OUTPUT_BYTES));
    let err = std::thread::spawn(move || drain(stderr, MAX_STDERR_BYTES));
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() >= deadline {
            kill_group();
            let _ = child.wait();
            // the readers end when the group's pipes close
            let _ = (writer.join(), out.join(), err.join());
            return Err(format!("transport timed out after {timeout:?}").into());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    kill_group(); // anything the command left behind
    let _ = writer.join();
    let (stdout, over) = out.join().map_err(|_| "stdout reader failed")?;
    let (stderr, _) = err.join().map_err(|_| "stderr reader failed")?;
    if !status.success() {
        let tail: String = String::from_utf8_lossy(&stderr).chars().take(200).collect();
        return Err(format!("transport failed: {status}: {tail}").into());
    }
    if over {
        return Err(format!("transport printed more than {MAX_OUTPUT_BYTES} bytes").into());
    }
    Ok(stdout)
}

/// What a transport output is refused for.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// Structured data with a reply: deterministic, so it is not retried.
    Structured,
    Other(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Refused::Structured => f.write_str(STRUCTURED_UNSUPPORTED),
            Refused::Other(s) => f.write_str(s),
        }
    }
}
impl std::error::Error for Refused {}

fn other(s: impl Into<String>) -> Refused {
    Refused::Other(s.into())
}

/// The output must be exactly one JSON object that is a plain threaded reply, from this seat, to the sender of the
/// triggering message. Unknown members, repeated members and anything else are refused and nothing is posted.
pub fn parse_output(
    out: &[u8],
    message_id: &str,
    from: &str,
) -> std::result::Result<super::ledger::Reply, Refused> {
    let end = json::value_end(out, skip_space(out))
        .ok_or_else(|| other("transport output is not one valid JSON object"))?;
    if out[end..]
        .iter()
        .any(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
    {
        return Err(other("transport output has more than one JSON value"));
    }
    let m = json::members(&out[..end])
        .ok_or_else(|| other("transport output is not one valid JSON object"))?;
    if m.is_empty() && &out[skip_space(out)..end] != b"{}" {
        return Err(other("transport output is not one valid JSON object"));
    }
    let known = ["reply_to", "to", "subject", "body", "structured"];
    for (i, (k, _)) in m.iter().enumerate() {
        if !known.iter().any(|f| json::names(k, f)) {
            return Err(other(format!(
                "transport output has an unknown member {k:?}"
            )));
        }
        if m[..i]
            .iter()
            .any(|(p, _)| known.iter().any(|f| json::names(p, f) && json::names(k, f)))
        {
            return Err(other(format!("transport output repeats the member {k:?}")));
        }
    }
    if let Some((_, v)) = m.iter().find(|(k, _)| json::names(k, "structured")) {
        if v.trim_ascii() != b"null" {
            return Err(Refused::Structured);
        }
    }
    let field =
        |f: &str| json::string_field(&m, f).ok_or_else(|| other(format!("{f} is not a string")));
    let (reply_to, to, subject, body) = (
        field("reply_to")?,
        field("to")?,
        field("subject")?,
        field("body")?,
    );
    if reply_to != message_id {
        return Err(other(format!(
            "reply_to {reply_to:?} is not the triggering message"
        )));
    }
    if to != from {
        return Err(other(format!(
            "to {to:?} is not the sender of the triggering message"
        )));
    }
    if subject.is_empty() || subject.chars().count() > MAX_SUBJECT {
        return Err(other("subject is empty or too long"));
    }
    if body.is_empty() || body.chars().count() > MAX_BODY {
        return Err(other("body is empty or too long"));
    }
    Ok(super::ledger::Reply {
        reply_to,
        to,
        subject,
        body,
    })
}

fn skip_space(b: &[u8]) -> usize {
    b.iter()
        .position(|c| !matches!(c, b' ' | b'\t' | b'\r' | b'\n'))
        .unwrap_or(b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Vec<String> {
        vec!["/bin/sh".into(), "-c".into(), script.into()]
    }
    fn work() -> std::path::PathBuf {
        let base = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let d = base.join(format!("bridge-transport-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    const T: Duration = Duration::from_secs(10);

    #[test]
    fn the_input_arrives_on_stdin_and_stdout_is_returned() {
        let out = run(&sh("cat"), &work(), b"{\"a\":1}", T).unwrap();
        assert_eq!(out, b"{\"a\":1}");
    }

    #[test]
    fn the_environment_is_scrubbed_to_path_and_lang() {
        std::env::set_var("BRIDGE_SECRET_TEST", "leak");
        let out = String::from_utf8(run(&sh("env | sort"), &work(), b"", T).unwrap()).unwrap();
        let names: Vec<&str> = out.lines().filter_map(|l| l.split('=').next()).collect();
        assert!(
            names
                .iter()
                .all(|n| matches!(*n, "PATH" | "LANG" | "PWD" | "SHLVL" | "_" | "OLDPWD")),
            "{out}"
        );
        assert!(!out.contains("leak"));
        assert!(out.contains("LANG=C"));
    }

    #[test]
    fn a_nonzero_exit_fails_with_the_start_of_stderr() {
        let e = run(&sh("echo oops >&2; exit 3"), &work(), b"", T)
            .unwrap_err()
            .to_string();
        assert!(e.contains("transport failed") && e.contains("oops"), "{e}");
    }

    #[test]
    fn a_hang_is_killed_at_the_timeout_with_its_children() {
        let marker = work().join("child-alive");
        let _ = std::fs::remove_file(&marker);
        let script = format!("(sleep 1; touch {}) & sleep 60", marker.display());
        let start = Instant::now();
        let e = run(&sh(&script), &work(), b"", Duration::from_millis(300))
            .unwrap_err()
            .to_string();
        assert!(e.contains("timed out"), "{e}");
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1500));
        assert!(
            !marker.exists(),
            "a child of the transport outlived the timeout"
        );
    }

    #[test]
    fn sustained_stdout_and_stderr_overflow_keeps_draining() {
        // the child keeps writing far past both limits and exits cleanly; it must never block on a full pipe
        let flood = "i=0; while [ \"$i\" -lt 10000 ]; do printf '0123456789012345678901234567890123456789'; i=$((i+1)); done";
        let start = Instant::now();
        let e = run(&sh(flood), &work(), b"", Duration::from_secs(5))
            .unwrap_err()
            .to_string();
        assert!(e.contains("printed more than"), "{e}");
        let on_stderr = "i=0; while [ \"$i\" -lt 10000 ]; do printf '0123456789012345678901234567890123456789' >&2; i=$((i+1)); done; printf '{}'";
        assert_eq!(
            run(&sh(on_stderr), &work(), b"", Duration::from_secs(5)).unwrap(),
            b"{}"
        );
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "a pipe filled and the child waited"
        );
    }

    #[test]
    fn a_command_that_is_missing_or_empty_fails() {
        assert!(run(&["/nonexistent/transport".into()], &work(), b"", T).is_err());
        assert!(run(&[], &work(), b"", T).is_err());
    }

    fn ok(s: &str) -> std::result::Result<crate::bridge::ledger::Reply, Refused> {
        parse_output(s.as_bytes(), "m1", "sparring")
    }
    const GOOD: &str = r#"{"reply_to":"m1","to":"sparring","subject":"Re: S","body":"done"}"#;

    #[test]
    fn a_plain_threaded_reply_is_accepted_with_surrounding_space() {
        let r = ok(&format!("  {GOOD}\n")).unwrap();
        assert_eq!(
            (
                r.reply_to.as_str(),
                r.to.as_str(),
                r.subject.as_str(),
                r.body.as_str()
            ),
            ("m1", "sparring", "Re: S", "done")
        );
        assert!(
            ok(&GOOD.replace("\"body\":\"done\"", "\"body\":\"done\",\"structured\":null")).is_ok()
        );
    }

    #[test]
    fn anything_else_is_refused() {
        let cases = [
            ("not json", "not json".to_string()),
            ("empty", String::new()),
            ("two values", format!("{GOOD}{GOOD}")),
            ("trailing text", format!("{GOOD} x")),
            ("an array", "[]".to_string()),
            ("an empty object", "{}".to_string()),
            ("an unknown member", GOOD.replace("}", ",\"extra\":1}")),
            (
                "a repeated member",
                GOOD.replace("}", ",\"body\":\"other\"}"),
            ),
            (
                "a repeated member in another case",
                GOOD.replace("}", ",\"Body\":\"other\"}"),
            ),
            ("another message", GOOD.replace("\"m1\"", "\"m2\"")),
            (
                "another recipient",
                GOOD.replace("sparring", "someone-else"),
            ),
            ("an empty subject", GOOD.replace("Re: S", "")),
            ("an empty body", GOOD.replace("done", "")),
            ("a non-string body", GOOD.replace("\"done\"", "7")),
            ("a long subject", GOOD.replace("Re: S", &"x".repeat(241))),
            ("a long body", GOOD.replace("done", &"x".repeat(48001))),
        ];
        for (name, text) in cases {
            assert!(
                matches!(ok(&text), Err(Refused::Other(_))),
                "{name} was accepted or mis-classified"
            );
        }
        assert!(ok(&GOOD.replace("Re: S", &"x".repeat(240))).is_ok());
        assert!(
            ok(&GOOD.replace("done", &"é".repeat(48000))).is_ok(),
            "limits count characters, not bytes"
        );
    }

    #[test]
    fn structured_data_with_a_reply_is_the_dead_letter_reason() {
        let r = ok(&GOOD.replace("}", ",\"structured\":{\"kind\":\"patch_report\"}}"));
        assert_eq!(r.unwrap_err(), Refused::Structured);
        assert_eq!(
            Refused::Structured.to_string(),
            "structured_with_reply_unsupported"
        );
    }

    #[test]
    fn the_envelope_names_the_message_and_nothing_of_the_profile() {
        let e = Envelope {
            seat: "worker".into(),
            message_id: "m1".into(),
            thread_id: "T".into(),
            from: "s".into(),
            subject: "S".into(),
            body: "b\n".into(),
            input_id: "i".into(),
            attempt: 2,
        };
        let t = e.encode();
        let m = json::members(t.as_bytes()).unwrap();
        let names: Vec<&str> = m.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            names,
            [
                "event",
                "seat",
                "message_id",
                "thread_id",
                "from",
                "subject",
                "body",
                "input_id",
                "attempt"
            ]
        );
        assert!(t.contains("\"attempt\":2") && t.contains("\"event\":\"message\""));
    }

    // Proposed contract: a child that closes stdin before receiving the envelope
    // must not be treated as a successful transport merely because it exits zero.
    #[test]
    fn review_incomplete_envelope_write_is_not_success() {
        let input = vec![b'x'; 4 * 1024 * 1024];
        let result = run(&sh("exec 0<&-; printf '{}'"), &work(), &input, T);
        assert!(result.is_err(), "an incomplete stdin write was reported as success");
    }

}
