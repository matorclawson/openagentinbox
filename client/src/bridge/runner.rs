//! The loop's two steps. `scan` stages the mail newer than the ledger's boundary and then moves the boundary; `pass`
//! advances every thread as far as it goes once: the oldest unfinished message of a thread is handled, later ones wait
//! for it, threads run in parallel, and transport runs are bounded across all of them.

use super::ledger::{Identity, Item, Ledger, Reply, DEAD, POSTED, READY, STAGED};
use super::transport::{self, Cancel, Envelope, Refused};
use crate::{Error, Result};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::Duration;

/// One inbox listing entry.
pub struct Row {
    pub seq: i64,
    pub id: String,
    pub src: String,
}

/// A received message as read.
pub struct Message {
    pub id: String,
    pub thread: String,
    pub from: String,
    pub subject: String,
    pub body: String,
}

/// Reads the seat's mailbox. `page` lists newest first: `before` 0 starts at the newest, and the next cursor is 0 at
/// the end.
pub trait Source: Sync {
    fn page(&self, before: i64) -> Result<(Vec<Row>, i64)>;
    fn read(&self, id: &str) -> Result<Message>;
}

/// How a post ended when it did not succeed.
pub enum PostError {
    /// The daemon answered and said no: a definite outcome, never retried.
    Refused(String),
    /// Anything else: the outcome is unknown and the same request goes again with the same key.
    Unknown(String),
    /// The credential no longer works, which no message can fix: like an unknown outcome for the message (it is kept
    /// and retried), but the bridge stops.
    Auth(String),
}

/// The daemon refused the seat's credential.
#[derive(Debug)]
pub struct AuthRefused(pub String);
impl std::fmt::Display for AuthRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "the daemon refused the seat's credential: {}", self.0)
    }
}
impl std::error::Error for AuthRefused {}

pub trait Poster: Sync {
    fn post(&self, r: &Reply, key: &str) -> std::result::Result<String, PostError>;
}

/// The mailbox is behind the ledger: the server was restored or replaced. The bridge stops rather than guess which of
/// its records still exist there.
#[derive(Debug)]
pub struct Rollback;
impl std::fmt::Display for Rollback {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("mailbox is behind the ledger boundary: the server may have been restored; reset the state directory after checking")
    }
}
impl std::error::Error for Rollback {}

pub struct Bridge<'a> {
    pub ledger: Mutex<Ledger>,
    pub source: &'a dyn Source,
    pub poster: &'a dyn Poster,
    pub identity: Identity,
    pub command: Vec<String>,
    pub timeout: Duration,
    pub max_concurrent: usize,
    pub max_attempts: i64,
    pub cancel: &'a Cancel,
    /// How many workers the last `pass` started (at most `max_concurrent`, however many threads were pending).
    pub workers_started: std::sync::atomic::AtomicUsize,
    pub log: &'a (dyn Fn(&str) + Sync),
}

fn cancelled() -> Error {
    "cancelled".into()
}

/// A random version 4 UUID, the form of the daemon's send keys.
fn new_key() -> Result<String> {
    let mut b = crate::files::random::<16>()?;
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    ))
}

impl Bridge<'_> {
    fn logf(&self, s: String) {
        (self.log)(&s)
    }

    fn ledger(&self) -> std::sync::MutexGuard<'_, Ledger> {
        self.ledger.lock().unwrap()
    }

    /// Stages every message newer than the boundary, then moves the boundary. A crash before the move only repeats the
    /// scan: staging is idempotent.
    pub fn scan(&self) -> Result<usize> {
        let bound = self.ledger().boundary();
        let (mut rows, mut seen, mut before, mut first) = (Vec::new(), HashSet::new(), 0, true);
        'pages: loop {
            let (page, next) = self.source.page(before)?;
            // A mailbox whose newest message is older than the boundary, or that is empty although the ledger has seen
            // mail, is not the one the ledger was built from.
            if first
                && ((page.is_empty() && bound > 0) || page.first().is_some_and(|r| r.seq < bound))
            {
                return Err(Rollback.into());
            }
            first = false;
            for r in page {
                if r.seq <= bound {
                    break 'pages;
                }
                if seen.insert(r.id.clone()) {
                    rows.push(r);
                }
            }
            if next == 0 {
                break;
            }
            before = next;
        }
        rows.sort_by_key(|r| r.seq);
        let (mut top, mut staged) = (bound, 0);
        for r in rows {
            top = top.max(r.seq);
            if r.src == self.identity.seat {
                continue; // a seat's own mail is not work for itself
            }
            let m = self.source.read(&r.id)?;
            if m.id != r.id || m.from.is_empty() || m.thread.is_empty() {
                return Err(format!("message {} read back inconsistently", r.id).into());
            }
            let it = Item {
                message_id: m.id,
                seq: r.seq,
                thread: m.thread,
                from: m.from,
                subject: m.subject,
                body: m.body,
                ..Default::default()
            };
            if self.ledger().stage(it)? {
                staged += 1;
            }
        }
        self.ledger().set_boundary(top)?;
        Ok(staged)
    }

    fn input_id(&self, id: &str) -> String {
        let h = Sha256::digest(format!(
            "{}\0{}\0{}",
            self.identity.origin, self.identity.seat, id
        ));
        h.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// One round of the loop: scan, then pass. A scan that finds the mailbox rolled back or the credential refused ends
    /// the round at once with that error as fatal: nothing already staged may run a transport or post a reply
    /// against a server the bridge now knows is not the one its ledger was built from. Any other error is returned
    /// with the pass's, for the caller to retry after a delay.
    pub fn cycle(&self) -> std::result::Result<(bool, Vec<Error>), Error> {
        let scan = self.scan();
        if let Err(e) = &scan {
            if is_fatal(e) {
                return scan.map(|_| (false, Vec::new()));
            }
        }
        let (moved, pass) = self.pass();
        let mut errors: Vec<Error> = scan.err().into_iter().collect();
        if let Some(e) = pass {
            if is_fatal(&e) {
                return Err(e);
            }
            errors.push(e);
        }
        Ok((moved, errors))
    }

    /// Advances every thread once. Reports whether anything moved and the first error worth showing.
    pub fn pass(&self) -> (bool, Option<Error>) {
        let items = match self.ledger().list() {
            Ok(i) => i,
            Err(e) => return (false, Some(e)),
        };
        let mut threads: HashMap<String, Vec<Item>> = HashMap::new();
        let mut order = Vec::new();
        for it in items
            .into_iter()
            .filter(|i| i.state != POSTED && i.state != DEAD)
        {
            if !threads.contains_key(&it.thread) {
                order.push(it.thread.clone());
            }
            threads.entry(it.thread.clone()).or_default().push(it);
        }
        // A bounded pool: at most `max_concurrent` workers, each taking whole threads from the queue, so the number of
        // OS threads and of transport runs is the limit however many threads are pending.
        let queue: Mutex<VecDeque<Vec<Item>>> = Mutex::new(
            order
                .into_iter()
                .filter_map(|t| threads.remove(&t))
                .collect(),
        );
        let workers = self.max_concurrent.max(1).min(queue.lock().unwrap().len());
        self.workers_started.store(workers, Ordering::Relaxed);
        let result: Mutex<(bool, Option<Error>)> = Mutex::new((false, None));
        std::thread::scope(|sc| {
            for _ in 0..workers {
                let (queue, result) = (&queue, &result);
                sc.spawn(move || {
                    loop {
                        // the lock is released at the end of this statement, not held while the thread is worked
                        let next = queue.lock().unwrap().pop_front();
                        let Some(list) = next else { break };
                        for mut it in list {
                            let r = if self.cancel.load(Ordering::Relaxed) {
                                Err((false, cancelled()))
                            } else {
                                self.step(&mut it)
                            };
                            let (moved, err) = match r {
                                Ok(m) => (m, None),
                                Err((m, e)) => (m, Some(e)),
                            };
                            let mut g = result.lock().unwrap();
                            g.0 |= moved;
                            let failed = err.is_some();
                            // The first error is kept for showing, but a fatal one (a refused credential) is never
                            // hidden by an earlier transient error from another worker.
                            let replace = match (&g.1, &err) {
                                (None, _) => true,
                                (Some(old), Some(new)) => is_fatal(new) && !is_fatal(old),
                                _ => false,
                            };
                            if replace {
                                g.1 = err;
                            }
                            drop(g);
                            if failed || (it.state != POSTED && it.state != DEAD) {
                                break; // this thread waits on its oldest message
                            }
                        }
                    }
                });
            }
        });
        result.into_inner().unwrap()
    }

    fn dead(&self, it: &mut Item, reason: String) -> Result<()> {
        it.state = DEAD.into();
        it.reason = reason.clone();
        self.logf(format!("dead {}: {reason}", it.message_id));
        self.ledger().save(it)
    }

    /// Takes one item as far as it goes in this pass: (moved, nothing) or (moved, the error).
    fn step(&self, it: &mut Item) -> std::result::Result<bool, (bool, Error)> {
        let mut moved = false;
        if it.state == STAGED {
            moved = true;
            if it.attempts >= self.max_attempts {
                return self
                    .dead(it, format!("out of attempts: {}", it.last_error))
                    .map(|_| true)
                    .map_err(|e| (true, e));
            }
            self.run_transport(it).map_err(|e| (true, e))?;
            if it.state != READY {
                return Ok(true);
            }
        }
        if it.state == READY {
            moved = true;
            let reply = it
                .reply
                .clone()
                .ok_or_else(|| (true, Error::from("ready item without a reply")))?;
            match self.poster.post(&reply, &it.key) {
                Ok(id) => {
                    it.state = POSTED.into();
                    it.daemon_id = id;
                    self.ledger().save(it).map_err(|e| (true, e))?;
                }
                Err(PostError::Refused(why)) => {
                    return self.dead(it, why).map(|_| true).map_err(|e| (true, e))
                }
                Err(e @ (PostError::Unknown(_) | PostError::Auth(_))) => {
                    let (why, auth) = match e {
                        PostError::Auth(w) => (w, true),
                        PostError::Unknown(w) | PostError::Refused(w) => (w, false),
                    };
                    it.last_error = why.clone(); // the same bytes and key go again
                    self.ledger().save(it).map_err(|e| (true, e))?;
                    let err: Error = if auth {
                        Box::new(AuthRefused(why))
                    } else {
                        why.into()
                    };
                    return Err((true, err));
                }
            }
        }
        Ok(moved)
    }

    /// One transport run for a staged item; leaves it `ready`, still staged with the failure noted, or dead.
    fn run_transport(&self, it: &mut Item) -> Result<()> {
        // Count the run before it starts, so a crash during it is visible in the ledger.
        it.attempts += 1;
        self.ledger().save(it)?;
        let input = Envelope {
            seat: self.identity.seat.clone(),
            message_id: it.message_id.clone(),
            thread_id: it.thread.clone(),
            from: it.from.clone(),
            subject: it.subject.clone(),
            body: it.body.clone(),
            input_id: self.input_id(&it.message_id),
            attempt: it.attempts,
        };
        let work = self.ledger().work_dir(&it.message_id)?;
        let out = transport::run(
            &self.command,
            &work,
            input.encode().as_bytes(),
            self.timeout,
            self.cancel,
        );
        if self.cancel.load(Ordering::Relaxed) {
            // Shutdown asked for by this process: the run was cut short by the bridge, not by the message, so it does not
            // use up an attempt. (A crash or kill -9 cannot do this and leaves the attempt counted, on purpose.)
            it.attempts -= 1;
            self.ledger().save(it)?;
            return Err(cancelled());
        }
        let parsed = out
            .map_err(|e| Refused::Other(e.to_string()))
            .and_then(|o| transport::parse_output(&o, &it.message_id, &it.from));
        match parsed {
            Err(Refused::Structured) => self.dead(it, transport::STRUCTURED_UNSUPPORTED.into()),
            Err(e) => {
                it.last_error = e.to_string();
                self.logf(format!(
                    "transport for {} failed (attempt {}): {e}",
                    it.message_id, it.attempts
                ));
                if it.attempts >= self.max_attempts {
                    let why = format!("out of attempts: {}", it.last_error);
                    return self.dead(it, why);
                }
                self.ledger().save(it)
            }
            Ok(reply) => {
                // The validated output and its send key are saved together, before any post.
                it.reply = Some(reply);
                it.key = new_key()?;
                it.state = READY.into();
                it.last_error.clear();
                self.ledger().save(it)
            }
        }
    }
}

/// Whether an error stops the bridge: a mailbox behind the ledger, or a credential the daemon refused.
pub fn is_fatal(e: &Error) -> bool {
    is_rollback(e)
        || e.downcast_ref::<AuthRefused>().is_some()
        || matches!(crate::http::status_of(e), Some(401 | 403))
}

/// Whether `e` is the rollback refusal.
pub fn is_rollback(e: &Error) -> bool {
    e.downcast_ref::<Rollback>().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;

    const SEAT: &str = "worker";

    fn dir(name: &str) -> PathBuf {
        let base = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let d = base.join(format!("bridge-runner-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn identity() -> Identity {
        Identity {
            origin: "http://127.0.0.1:1".into(),
            seat: SEAT.into(),
            mailbox_id: "m".into(),
        }
    }
    /// A ledger opened again after a drop; see the ledger tests for why this retries.
    fn open(d: &Path, top: i64) -> Ledger {
        for _ in 0..300 {
            match Ledger::open(d, identity(), top) {
                Err(e) if super::super::ledger::is(&e, super::super::ledger::Refusal::Locked) => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                r => return r.unwrap(),
            }
        }
        Ledger::open(d, identity(), top).unwrap()
    }

    struct FakeSource {
        msgs: Mutex<Vec<(String, String, String)>>, // thread, from, id; seq is index + 1
        page_size: usize,
        refuse: Mutex<bool>, // the daemon refuses the credential on the next listing
    }
    impl FakeSource {
        fn new() -> Self {
            FakeSource {
                msgs: Mutex::new(Vec::new()),
                page_size: 2,
                refuse: Mutex::new(false),
            }
        }
        fn add(&self, thread: &str, from: &str) -> String {
            let mut m = self.msgs.lock().unwrap();
            let id = format!("m{:03}", m.len() + 1);
            m.push((thread.into(), from.into(), id.clone()));
            id
        }
    }
    impl Source for FakeSource {
        fn page(&self, before: i64) -> Result<(Vec<Row>, i64)> {
            if *self.refuse.lock().unwrap() {
                return Err(Box::new(AuthRefused("HTTP 401".into())));
            }
            let m = self.msgs.lock().unwrap();
            let top = if before == 0 {
                m.len() as i64
            } else {
                before - 1
            };
            let rows: Vec<Row> = (1..=top)
                .rev()
                .take(self.page_size)
                .map(|s| Row {
                    seq: s,
                    id: m[s as usize - 1].2.clone(),
                    src: m[s as usize - 1].1.clone(),
                })
                .collect();
            let next = rows.last().map_or(0, |r| if r.seq > 1 { r.seq } else { 0 });
            Ok((rows, next))
        }
        fn read(&self, id: &str) -> Result<Message> {
            let m = self.msgs.lock().unwrap();
            let (thread, from, id) = m
                .iter()
                .find(|x| x.2 == id)
                .ok_or("unknown message")?
                .clone();
            Ok(Message {
                subject: format!("S {id}"),
                body: format!("body {id}"),
                id,
                thread,
                from,
            })
        }
    }

    /// A daemon that deduplicates by key, as the real one does, and can be told how each attempt ends.
    #[derive(Default)]
    struct FakePoster {
        state: Mutex<PosterState>,
    }
    #[derive(Default)]
    struct PosterState {
        attempts: Vec<(String, String)>, // key, subject+body
        by_key: HashMap<String, String>,
        script: HashMap<usize, &'static str>, // attempt number (1-based) -> "refuse" | "lost" (committed, answer lost) | "down"
    }
    impl FakePoster {
        fn messages(&self) -> usize {
            self.state.lock().unwrap().by_key.len()
        }
        fn attempts(&self) -> Vec<(String, String)> {
            self.state.lock().unwrap().attempts.clone()
        }
    }
    impl Poster for FakePoster {
        fn post(&self, r: &Reply, key: &str) -> std::result::Result<String, PostError> {
            let mut s = self.state.lock().unwrap();
            let n = s.attempts.len() + 1;
            s.attempts
                .push((key.into(), format!("{}|{}|{}", r.to, r.subject, r.body)));
            match s.script.get(&n).copied() {
                Some("refuse") => return Err(PostError::Refused("daemon said no".into())),
                Some("down") => return Err(PostError::Unknown("connection refused".into())),
                Some("auth") => return Err(PostError::Auth("HTTP 401".into())),
                _ => {}
            }
            let next = format!("d{}", s.by_key.len() + 1);
            let id = s.by_key.entry(key.into()).or_insert(next).clone();
            if s.script.get(&n).copied() == Some("lost") {
                return Err(PostError::Unknown("answer lost".into()));
            }
            Ok(id)
        }
    }

    /// A transport as a shell script: it answers every message with a plain reply, and logs what it does to `log`.
    fn script(d: &Path, extra: &str) -> Vec<String> {
        let body = format!(
            r#"in=$(cat)
id=$(printf '%s' "$in" | sed 's/.*"message_id":"\([^"]*\)".*/\1/')
from=$(printf '%s' "$in" | sed 's/.*"from":"\([^"]*\)".*/\1/')
echo "start $id" >> {log}
{extra}
printf '{{"reply_to":"%s","to":"%s","subject":"Re: s","body":"ok"}}' "$id" "$from"
echo "end $id" >> {log}"#,
            log = d.join("runs.log").display()
        );
        vec!["/bin/sh".into(), "-c".into(), body]
    }
    fn runs(d: &Path) -> Vec<String> {
        std::fs::read_to_string(d.join("runs.log"))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }
    fn starts(d: &Path) -> Vec<String> {
        runs(d)
            .into_iter()
            .filter_map(|l| l.strip_prefix("start ").map(String::from))
            .collect()
    }

    struct Rig {
        d: PathBuf,
        src: FakeSource,
        post: FakePoster,
        cancel: Cancel,
    }
    impl Rig {
        fn new(name: &str) -> Rig {
            Rig {
                d: dir(name),
                src: FakeSource::new(),
                post: FakePoster::default(),
                cancel: AtomicBool::new(false),
            }
        }
        fn bridge<'a>(
            &'a self,
            ledger: Ledger,
            command: Vec<String>,
            max_concurrent: usize,
            max_attempts: i64,
        ) -> Bridge<'a> {
            static LOG: fn(&str) = |_| {};
            Bridge {
                ledger: Mutex::new(ledger),
                source: &self.src,
                poster: &self.post,
                identity: identity(),
                command,
                timeout: Duration::from_secs(10),
                max_concurrent,
                max_attempts,
                cancel: &self.cancel,
                workers_started: Default::default(),
                log: &LOG,
            }
        }
        fn state_of(&self, b: &Bridge, id: &str) -> Item {
            b.ledger().get(id).unwrap().unwrap()
        }
    }

    #[test]
    fn staged_mail_is_answered_once_in_a_threaded_reply_and_a_seats_own_mail_is_skipped() {
        let r = Rig::new("basic");
        let ids: Vec<String> = ["T1", "T2", "T3"]
            .iter()
            .map(|t| r.src.add(t, "sparring"))
            .collect();
        r.src.add("T1", SEAT); // the seat's own message
        let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, ""), 2, 3);
        assert_eq!(b.scan().unwrap(), 3);
        let (moved, err) = b.pass();
        assert!(moved && err.is_none(), "{err:?}");
        for id in &ids {
            let it = r.state_of(&b, id);
            assert_eq!(
                (it.state.as_str(), it.daemon_id.is_empty()),
                (POSTED, false)
            );
            assert_eq!(it.reply.as_ref().unwrap().reply_to, *id);
        }
        assert_eq!(r.post.messages(), 3);
        let keys: HashSet<String> = r.post.attempts().into_iter().map(|a| a.0).collect();
        assert_eq!(keys.len(), 3, "one send key per message");
        assert!(
            keys.iter()
                .all(|k| k.len() == 36 && k.as_bytes()[14] == b'4'),
            "{keys:?}"
        );
        assert_eq!(b.scan().unwrap(), 0, "a second scan stages nothing");
        let (moved, err) = b.pass();
        assert!(!moved && err.is_none());
        assert_eq!(starts(&r.d).len(), 3);
    }

    #[test]
    fn mail_that_arrived_before_the_first_run_is_not_replayed() {
        let r = Rig::new("old");
        r.src.add("T1", "sparring");
        r.src.add("T1", "sparring");
        let b = r.bridge(open(&r.d.join("state"), 2), script(&r.d, ""), 1, 3);
        assert_eq!(b.scan().unwrap(), 0);
        r.src.add("T1", "sparring");
        assert_eq!(b.scan().unwrap(), 1);
    }

    #[test]
    fn a_mailbox_behind_the_boundary_stops_the_bridge() {
        let r = Rig::new("rollback");
        let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, ""), 1, 3);
        assert_eq!(
            b.scan().unwrap(),
            0,
            "a new empty mailbox is not a rollback"
        );
        for _ in 0..5 {
            r.src.add("T1", "sparring");
        }
        assert_eq!(b.scan().unwrap(), 5);
        r.src.msgs.lock().unwrap().truncate(3);
        assert!(
            is_rollback(&b.scan().unwrap_err()),
            "a newest message older than the boundary"
        );
        r.src.msgs.lock().unwrap().clear();
        assert!(
            is_rollback(&b.scan().unwrap_err()),
            "an empty mailbox behind a positive boundary"
        );
    }

    #[test]
    fn a_failing_transport_is_retried_and_then_dead_with_nothing_posted() {
        let r = Rig::new("dead");
        let id = r.src.add("T1", "sparring");
        let b = r.bridge(
            open(&r.d.join("state"), 0),
            vec![
                "/bin/sh".into(),
                "-c".into(),
                "cat >/dev/null; exit 1".into(),
            ],
            1,
            2,
        );
        b.scan().unwrap();
        for _ in 0..3 {
            b.pass();
        }
        let it = r.state_of(&b, &id);
        assert_eq!((it.state.as_str(), it.attempts), (DEAD, 2));
        assert!(it.reason.starts_with("out of attempts"), "{}", it.reason);
        assert_eq!(r.post.attempts().len(), 0);
    }

    #[test]
    fn a_daemon_refusal_is_dead_and_not_retried() {
        let r = Rig::new("refused");
        let id = r.src.add("T1", "sparring");
        r.post.state.lock().unwrap().script.insert(1, "refuse");
        let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, ""), 1, 3);
        b.scan().unwrap();
        b.pass();
        b.pass();
        let it = r.state_of(&b, &id);
        assert_eq!(
            (it.state.as_str(), it.reason.as_str()),
            (DEAD, "daemon said no")
        );
        assert_eq!(r.post.attempts().len(), 1);
        assert_eq!(starts(&r.d).len(), 1, "the transport does not run again");
    }

    #[test]
    fn an_unknown_outcome_sends_the_same_bytes_and_key_again_and_makes_one_message() {
        let r = Rig::new("lost");
        let id = r.src.add("T1", "sparring");
        r.post.state.lock().unwrap().script.insert(1, "lost");
        r.post.state.lock().unwrap().script.insert(2, "down");
        let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, ""), 1, 3);
        b.scan().unwrap();
        for _ in 0..3 {
            b.pass();
        }
        let it = r.state_of(&b, &id);
        assert_eq!(it.state, POSTED);
        let a = r.post.attempts();
        assert_eq!(a.len(), 3);
        assert!(
            a.iter().all(|x| *x == a[0]),
            "every attempt carries the same key and bytes: {a:?}"
        );
        assert_eq!(r.post.messages(), 1, "the daemon recovered the original");
        assert_eq!(it.daemon_id, "d1");
        assert_eq!(
            starts(&r.d).len(),
            1,
            "the saved reply was posted again, the transport did not rerun"
        );
    }

    #[test]
    fn structured_output_with_a_reply_is_a_dead_letter_that_is_not_retried() {
        let r = Rig::new("structured");
        let id = r.src.add("T1", "sparring");
        let cmd = vec![
            "/bin/sh".into(),
            "-c".into(),
            format!(
                r#"in=$(cat); echo run >> {}; printf '{{"reply_to":"{id}","to":"sparring","subject":"s","body":"b","structured":{{"kind":"x"}}}}'"#,
                r.d.join("n.log").display()
            ),
        ];
        let b = r.bridge(open(&r.d.join("state"), 0), cmd, 1, 3);
        b.scan().unwrap();
        b.pass();
        b.pass();
        let it = r.state_of(&b, &id);
        assert_eq!(
            (it.state.as_str(), it.reason.as_str()),
            (DEAD, "structured_with_reply_unsupported")
        );
        assert_eq!(
            std::fs::read_to_string(r.d.join("n.log"))
                .unwrap()
                .lines()
                .count(),
            1
        );
        assert_eq!(r.post.attempts().len(), 0);
    }

    #[test]
    fn a_thread_waits_for_its_oldest_message_and_another_thread_is_not_held_up() {
        let r = Rig::new("order");
        let first = r.src.add("T1", "sparring");
        let second = r.src.add("T1", "sparring");
        let other = r.src.add("T2", "sparring");
        // the first run of the first message fails; everything else answers
        let marker = r.d.join("failed-once");
        let extra = format!(
            "if [ \"$id\" = {first} ] && [ ! -f {m} ]; then touch {m}; exit 1; fi",
            m = marker.display()
        );
        let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, &extra), 1, 3);
        b.scan().unwrap();
        b.pass();
        assert_eq!(
            starts(&r.d).iter().filter(|s| **s == second).count(),
            0,
            "the second message waited"
        );
        assert_eq!(
            r.state_of(&b, &other).state,
            POSTED,
            "the other thread went on"
        );
        b.pass();
        assert_eq!(r.state_of(&b, &first).state, POSTED);
        assert_eq!(r.state_of(&b, &second).state, POSTED);
        let s = starts(&r.d);
        let (i1, i2) = (
            s.iter().rposition(|x| *x == first).unwrap(),
            s.iter().position(|x| *x == second).unwrap(),
        );
        assert!(i1 < i2, "arrival order within a thread: {s:?}");
    }

    #[test]
    fn transport_runs_never_exceed_the_concurrency_limit_across_threads() {
        let r = Rig::new("conc");
        for t in ["A", "B", "C", "D"] {
            r.src.add(t, "sparring");
        }
        let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, "sleep 1"), 2, 3);
        b.scan().unwrap();
        let (moved, err) = b.pass();
        assert!(moved && err.is_none());
        let (mut cur, mut peak) = (0i32, 0i32);
        for l in runs(&r.d) {
            if l.starts_with("start ") {
                cur += 1;
            } else if l.starts_with("end ") {
                cur -= 1;
            }
            peak = peak.max(cur);
        }
        assert_eq!(peak, 2, "four threads, two slots");
        assert_eq!(r.post.messages(), 4);
    }

    #[test]
    fn a_crash_at_each_durable_step_ends_with_one_reply() {
        // (save number that fails, transport runs at the end)
        for (n, want_runs, name) in [
            (1, 1, "before the attempt is counted"),
            (2, 2, "after the run, before the output is saved"),
            (3, 1, "after the post, before it is recorded"),
        ] {
            let r = Rig::new("kill");
            let id = r.src.add("T1", "sparring");
            let cmd = script(&r.d, "");
            {
                let b = r.bridge(open(&r.d.join("state"), 0), cmd.clone(), 1, 3);
                b.scan().unwrap();
                let mut saves = 0;
                b.ledger().fail_save = Some(Box::new(move |_| {
                    saves += 1;
                    saves == n
                }));
                let (_, err) = b.pass(); // the "crash"
                assert!(
                    err.is_some(),
                    "{name}: the injected failure was not reported"
                );
            }
            let b = r.bridge(open(&r.d.join("state"), 0), cmd, 1, 3);
            b.scan().unwrap();
            b.pass();
            assert_eq!(r.state_of(&b, &id).state, POSTED, "{name}");
            assert_eq!(r.post.messages(), 1, "{name}");
            assert_eq!(starts(&r.d).len(), want_runs, "{name}");
        }
    }

    #[test]
    fn a_cancelled_bridge_stops_without_counting_a_failure() {
        let r = Rig::new("cancel");
        let id = r.src.add("T1", "sparring");
        let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, ""), 1, 3);
        b.scan().unwrap();
        r.cancel.store(true, Ordering::Relaxed);
        let (_, err) = b.pass();
        assert!(err.unwrap().to_string().contains("cancelled"));
        let it = r.state_of(&b, &id);
        assert_eq!(
            (it.state.as_str(), it.attempts, it.last_error.as_str()),
            (STAGED, 0, "")
        );
        assert!(starts(&r.d).is_empty());
    }

    #[test]
    fn an_in_flight_cancellation_does_not_use_up_an_attempt_and_the_restart_runs_it() {
        let r = Rig::new("inflight");
        let id = r.src.add("T1", "sparring");
        {
            let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, "sleep 30"), 1, 1);
            b.scan().unwrap();
            let (cancel, d) = (&r.cancel, r.d.clone());
            let start = std::time::Instant::now();
            let (_, err) = std::thread::scope(|sc| {
                sc.spawn(move || {
                    // cancel once the transport is really running
                    // bounded: if the transport never starts the test fails by its own assertions, not by hanging
                    let deadline = std::time::Instant::now() + Duration::from_secs(10);
                    while starts(&d).is_empty() && std::time::Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    cancel.store(true, Ordering::Relaxed);
                });
                b.pass()
            });
            assert!(err.unwrap().to_string().contains("cancelled"));
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the run was not cut short"
            );
            let it = r.state_of(&b, &id);
            assert_eq!(
                (it.state.as_str(), it.attempts, it.last_error.as_str()),
                (STAGED, 0, ""),
                "{it:?}"
            );
        }
        // the restart, with only one attempt allowed: it must run, not be dead-lettered as out of attempts
        r.cancel.store(false, Ordering::Relaxed);
        let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, ""), 1, 1);
        b.scan().unwrap();
        b.pass();
        assert_eq!(r.state_of(&b, &id).state, POSTED);
        assert_eq!(r.post.messages(), 1);
    }

    #[test]
    fn many_pending_threads_use_a_bounded_pool_and_all_finish() {
        let r = Rig::new("many");
        for n in 0..300 {
            r.src.add(&format!("T{n}"), "sparring");
        }
        let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, ""), 3, 3);
        assert_eq!(b.scan().unwrap(), 300);
        let (moved, err) = b.pass();
        assert_eq!(
            b.workers_started.load(Ordering::Relaxed),
            3,
            "one worker per slot, not one per pending thread"
        );
        assert!(moved && err.is_none(), "{err:?}");
        assert_eq!(r.post.messages(), 300);
        let (mut cur, mut hi) = (0i32, 0i32);
        for l in runs(&r.d) {
            cur += if l.starts_with("start ") {
                1
            } else if l.starts_with("end ") {
                -1
            } else {
                0
            };
            hi = hi.max(cur);
        }
        assert!(
            (2..=3).contains(&hi),
            "{hi} runs at once, the pool has 3 workers and 300 threads"
        );
    }
    // Proposed policy: a clean shutdown does not consume the final retry.
    #[test]
    fn review_inflight_cancel_does_not_dead_letter_on_restart() {
        let r = Rig::new("review-inflight-cancel");
        let id = r.src.add("T1", "sparring");
        let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, "sleep 60"), 1, 1);
        b.scan().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..500 {
                    if !starts(&r.d).is_empty() {
                        r.cancel.store(true, Ordering::Relaxed);
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                r.cancel.store(true, Ordering::Relaxed);
            });
            let (_, err) = b.pass();
            assert!(err.unwrap().to_string().contains("cancelled"));
        });
        assert!(!starts(&r.d).is_empty(), "transport never started");
        drop(b);
        r.cancel.store(false, Ordering::Relaxed);
        let resumed = r.bridge(open(&r.d.join("state"), 0), script(&r.d, ""), 1, 1);
        let (_, err) = resumed.pass();
        assert!(err.is_none(), "{err:?}");
        assert_eq!(r.state_of(&resumed, &id).state, POSTED);
    }

    #[test]
    fn a_rollback_or_a_refused_credential_found_by_the_scan_stops_before_any_queued_work_runs() {
        for what in ["rollback", "credential"] {
            let r = Rig::new("fatal");
            for t in ["A", "B", "C"] {
                r.src.add(t, "sparring");
            }
            let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, ""), 2, 3);
            assert_eq!(b.scan().unwrap(), 3, "three items are queued and staged");
            if what == "rollback" {
                r.src.msgs.lock().unwrap().truncate(1); // the server was restored to an older copy
            } else {
                *r.src.refuse.lock().unwrap() = true;
            }
            let e = b.cycle().expect_err(what);
            assert!(is_fatal(&e), "{what}: {e}");
            assert!(
                starts(&r.d).is_empty(),
                "{what}: a transport ran against a mailbox known to be wrong"
            );
            assert_eq!(r.post.attempts().len(), 0, "{what}: a reply was posted");
            for it in b.ledger().list().unwrap() {
                assert_eq!(
                    (it.state.as_str(), it.attempts),
                    (STAGED, 0),
                    "{what}: {it:?}"
                );
            }
        }
        // with nothing wrong, queued work goes on in the same round
        let r = Rig::new("ordinary");
        r.src.add("A", "sparring");
        let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, ""), 1, 3);
        b.scan().unwrap();
        r.src.add("A", "sparring");
        r.src
            .msgs
            .lock()
            .unwrap()
            .push(("T".into(), "x".into(), "gone".into())); // a row whose read fails
        r.src.msgs.lock().unwrap().retain(|m| m.2 != "gone");
        let (moved, errors) = b.cycle().unwrap();
        assert!(moved && errors.is_empty(), "{errors:?}");
        assert_eq!(r.post.messages(), 2);
    }

    #[test]
    fn a_refused_credential_is_not_hidden_by_an_earlier_transient_error_in_the_same_pass() {
        let r = Rig::new("masked");
        for t in ["A", "B"] {
            r.src.add(t, "sparring");
        }
        // one worker takes the threads in order: the first post fails transiently, the second is refused as unauthorized
        r.post.state.lock().unwrap().script.insert(1, "down");
        r.post.state.lock().unwrap().script.insert(2, "auth");
        let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, ""), 1, 3);
        b.scan().unwrap();
        let e = b
            .cycle()
            .expect_err("the refusal must stop the bridge, not be retried");
        assert!(is_fatal(&e), "{e}");
        // the other way round the fatal error is also what is reported
        let r = Rig::new("masked2");
        for t in ["A", "B"] {
            r.src.add(t, "sparring");
        }
        r.post.state.lock().unwrap().script.insert(1, "auth");
        r.post.state.lock().unwrap().script.insert(2, "down");
        let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, ""), 1, 3);
        b.scan().unwrap();
        assert!(is_fatal(&b.cycle().expect_err("fatal")));
        // transient errors alone are returned for a retry, not as fatal
        let r = Rig::new("transient");
        for t in ["A", "B"] {
            r.src.add(t, "sparring");
        }
        r.post.state.lock().unwrap().script.insert(1, "down");
        r.post.state.lock().unwrap().script.insert(2, "down");
        let b = r.bridge(open(&r.d.join("state"), 0), script(&r.d, ""), 1, 3);
        b.scan().unwrap();
        let (_, errors) = b.cycle().unwrap();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(!is_fatal(&errors[0]));
    }
}
