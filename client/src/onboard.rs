//! Onboarding: the paired CLI asks the workspace which seats are waiting, connects each one, and says
//! what became of it. With `--watch` it asks again every minute and also answers the workspace's
//! reachability probe, as the Go client does.

use crate::files::{self, Profile};
use crate::http::Http;
use crate::supervise::Ctl;
use crate::{json, text, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// A seat the workspace has work for.
#[derive(Debug, Default, PartialEq)]
pub struct OnboardingSeat {
    pub id: String,
    pub name: String,
    pub ticket: String,
    pub mailbox: String,
}

/// The seats of an `onboarding/work` answer. Member names match without regard to case, as Go's
/// decoder matches them; an absent or null list is empty.
pub fn parse_work(raw: &[u8]) -> Result<Vec<OnboardingSeat>> {
    let bad = || "invalid onboarding answer";
    let members = json::members(raw).ok_or_else(bad)?;
    let mut seats = Vec::new();
    for (key, value) in &members {
        if !json::names(key, "seats") || *value == b"null" {
            continue;
        }
        seats.clear();
        for element in json::elements(value).ok_or_else(bad)? {
            let m = json::members(element).ok_or_else(bad)?;
            let field = |name| json::string_field(&m, name).ok_or_else(bad);
            seats.push(OnboardingSeat {
                id: field("id")?,
                name: field("name")?,
                ticket: field("ticket")?,
                mailbox: field("mailbox_id")?,
            });
        }
    }
    Ok(seats)
}

/// Connects one seat and returns its status: `verified`, or the reason it was not.
pub fn connect_seat(http: &Http, home: &Path, host: &Profile, s: &OnboardingSeat) -> &'static str {
    if !text::safe_name(&s.name) {
        return "invalid-seat";
    }
    let Ok(dir) = crate::paths::config_dir(home) else {
        return "profile-conflict";
    };
    let path = dir.join("seats").join(format!("{}.json", s.name));
    let p = if !s.ticket.is_empty() && s.mailbox.is_empty() {
        let Ok(target) = crate::paths::writable(&path) else {
            return "profile-conflict";
        };
        let Ok(p) = files::ensure(&target, &host.origin, &s.name) else {
            return "profile-conflict";
        };
        let body = json::object(&[
            ("name", json::quote(&s.name)),
            ("ticket", json::quote(&s.ticket)),
        ]);
        let active = http
            .api(&p, "enroll", Some(body), None)
            .ok()
            .and_then(|b| json::members(&b).and_then(|m| json::string_field(&m, "status")))
            .is_some_and(|status| status == "active");
        if !active {
            return "enrollment-failed";
        }
        p
    } else {
        match files::find_profile(&path) {
            Ok(None) => return "profile-missing",
            Ok(Some(p)) if p.name == s.name && p.origin == host.origin => p,
            _ => return "profile-conflict",
        }
    };
    let Ok(answer) = crate::verify(http, &p, &s.name, &s.mailbox) else {
        return "identity-failed";
    };
    let Some(mailbox) = json::members(&answer).and_then(|m| json::string_field(&m, "mailbox_id"))
    else {
        return "identity-failed";
    };
    if http.api(&p, "inbox", None, None).is_err() {
        return "inbox-unavailable";
    }
    let body = json::object(&[
        ("id", json::quote(&s.id)),
        ("mailboxID", json::quote(&mailbox)),
        ("hostCredential", json::quote(&host.token)),
    ]);
    if http
        .api(&p, "onboarding/confirm", Some(body), None)
        .is_err()
    {
        return "confirmation-failed";
    }
    "verified"
}

/// The line printed for a seat: `{"name":...,"status":...}`.
pub fn status_line(name: &str, status: &str) -> String {
    json::object(&[("name", json::quote(name)), ("status", json::quote(status))]) + "\n"
}

/// The paired CLI exercises the same watch hub as a seat, without notifying a harness.
fn probe_host(host: Profile, done: Arc<AtomicBool>) {
    let Ok(http) = Http::new() else { return };
    let nap = |d: Duration| {
        let end = std::time::Instant::now() + d;
        while !done.load(Ordering::SeqCst) && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50).min(end - std::time::Instant::now()));
        }
    };
    let marker_of = |raw: &[u8]| json::members(raw).and_then(|m| json::string_field(&m, "marker"));
    let mut last = String::new();
    while !done.load(Ordering::SeqCst) {
        let step = || -> Result<Option<String>> {
            let watch = marker_of(&http.api(
                &host,
                &format!("probe/watch?after={}", text::query_escape(last.as_bytes())),
                None,
                None,
            )?)
            .ok_or("invalid probe answer")?;
            if watch.is_empty() || watch == last {
                return Ok(None);
            }
            let fetched = marker_of(&http.api(&host, "probe/fetch", None, None)?)
                .ok_or("invalid probe answer")?;
            if fetched != watch {
                return Ok(None);
            }
            http.api(
                &host,
                "probe/confirm",
                Some(json::object(&[("marker", json::quote(&fetched))])),
                None,
            )?;
            Ok(Some(fetched))
        };
        match step() {
            Ok(Some(marker)) => last = marker,
            Ok(None) => {}
            Err(_) => nap(Duration::from_secs(5)),
        }
    }
}

/// Onboards the seats the workspace has waiting. Without `watch` it does that once and fails if any
/// seat needs attention. With it, it repeats every minute until the process ends or `ctl` says stop;
/// then only a refused credential ends it with an error.
pub fn onboard(home: &Path, origin: &str, watch: bool, ctl: Option<&Ctl>) -> Result<()> {
    if !text::valid_origin(origin) {
        return Err("invalid workspace origin".into());
    }
    let host = files::read_profile(&crate::host::path(home, origin)?)?;
    if host.origin != origin {
        return Err("paired profile belongs to another workspace".into());
    }
    let http = Http::new()?;
    let stopping = || ctl.is_some_and(Ctl::stopping);
    let pause = |d: Duration| match ctl {
        Some(c) => c.pause(d),
        None => std::thread::sleep(d),
    };
    let done = Arc::new(AtomicBool::new(false));
    if watch {
        // Not joined: it ends within its current request, and with the process.
        let (host, done) = (host.clone(), done.clone());
        std::thread::spawn(move || probe_host(host, done));
    }
    struct EndProbe(Arc<AtomicBool>);
    impl Drop for EndProbe {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let _end = EndProbe(done);
    while !stopping() {
        let answer = http.api(&host, "onboarding/work", Some("{}".into()), None);
        if let Some(c) = ctl {
            c.saw(
                &answer
                    .as_ref()
                    .map(|_| ())
                    .map_err(|e| e.to_string().into()),
            );
        }
        let raw = match answer {
            Ok(raw) => raw,
            Err(e) => {
                if !watch || matches!(crate::http::status_of(&e), Some(401 | 403)) {
                    return Err(e);
                }
                eprintln!("Workspace unavailable; retrying");
                pause(Duration::from_secs(60));
                continue;
            }
        };
        let seats = parse_work(&raw)?;
        let mut failed = 0;
        for s in &seats {
            if stopping() {
                return Err("stopping".into());
            }
            let status = connect_seat(&http, home, &host, s);
            if status != "verified" {
                failed += 1;
                let body =
                    json::object(&[("id", json::quote(&s.id)), ("reason", json::quote(status))]);
                if http
                    .api(&host, "onboarding/problem", Some(body), None)
                    .is_err()
                {
                    eprintln!("Could not report seat status");
                }
            }
            print!("{}", status_line(&s.name, status));
        }
        if !watch {
            return if failed > 0 {
                Err(format!("{failed} of {} seats need attention", seats.len()).into())
            } else {
                Ok(())
            };
        }
        pause(Duration::from_secs(60));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_work_answer_is_read_without_regard_to_case() {
        let raw = br#"{"Seats":[{"ID":"1","Name":"a","Ticket":"t","mailbox_id":""},{"id":"2","name":"b","mailbox_id":"abc"}]}"#;
        let seats = parse_work(raw).unwrap();
        assert_eq!(seats.len(), 2);
        assert_eq!(
            seats[0],
            OnboardingSeat {
                id: "1".into(),
                name: "a".into(),
                ticket: "t".into(),
                mailbox: "".into()
            }
        );
        assert_eq!(seats[1].mailbox, "abc");
        assert!(seats[1].ticket.is_empty());
    }

    #[test]
    fn no_seats_is_an_empty_list_and_a_wrong_shape_is_refused() {
        assert!(parse_work(b"{}").unwrap().is_empty());
        assert!(parse_work(br#"{"seats":null}"#).unwrap().is_empty());
        assert!(parse_work(br#"{"seats":[]}"#).unwrap().is_empty());
        assert!(parse_work(br#"{"seats":{}}"#).is_err());
        assert!(parse_work(br#"{"seats":[{"id":1}]}"#).is_err());
        assert!(parse_work(b"[").is_err());
    }

    #[test]
    fn a_status_line_is_one_json_object() {
        assert_eq!(
            status_line("a", "verified"),
            "{\"name\":\"a\",\"status\":\"verified\"}\n"
        );
    }

    #[test]
    fn a_seat_with_an_unsafe_name_is_refused_before_anything_else() {
        let http = Http::new().unwrap();
        let host = Profile {
            origin: "https://x.example".into(),
            name: "host".into(),
            token: "t".repeat(43),
            read_origin: String::new(),
        };
        let s = OnboardingSeat {
            id: "1".into(),
            name: "../x".into(),
            ..Default::default()
        };
        assert_eq!(
            connect_seat(&http, Path::new("/nonexistent"), &host, &s),
            "invalid-seat"
        );
    }

    #[test]
    fn an_invalid_origin_or_a_missing_host_profile_fails_at_once() {
        assert_eq!(
            onboard(Path::new("/nonexistent"), "ftp://x", false, None)
                .unwrap_err()
                .to_string(),
            "invalid workspace origin"
        );
        assert!(onboard(Path::new("/nonexistent"), "https://x.example", false, None).is_err());
    }
}
