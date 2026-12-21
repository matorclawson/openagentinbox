//! The private state of one bridge process: one file per staged message and one metadata file, written atomically
//! and durably, under an exclusive directory lock.

#[cfg(test)]
use crate::Error;
use crate::{files, json, Result};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

pub const STAGED: &str = "staged";
pub const READY: &str = "ready";
pub const POSTED: &str = "posted";
pub const DEAD: &str = "dead";

/// The validated transport output: a plain threaded reply to the sender of the triggering message.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Reply {
    pub reply_to: String,
    pub to: String,
    pub subject: String,
    pub body: String,
}

/// One staged message and everything the bridge decided about it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Item {
    pub message_id: String,
    pub seq: i64,
    pub thread: String,
    pub from: String,
    pub subject: String,
    pub body: String,
    pub state: String,
    pub attempts: i64,
    pub last_error: String,
    pub reply: Option<Reply>,
    pub key: String,
    pub daemon_id: String,
    pub reason: String,
    pub updated: String,
}

/// A mailbox on an origin; a state directory is never reused for another.
#[derive(Clone, Debug, PartialEq)]
pub struct Identity {
    pub origin: String,
    pub seat: String,
    pub mailbox_id: String,
}

#[derive(Debug, PartialEq)]
pub enum Refusal {
    Locked,
    Identity,
    MetaMissing,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Refusal::Locked => "another bridge process owns this state directory",
            Refusal::Identity => "state directory belongs to another mailbox or origin",
            Refusal::MetaMissing => {
                "state directory has items but no metadata; restore it or choose a new directory"
            }
        })
    }
}
impl std::error::Error for Refusal {}

/// Whether `e` is the given refusal (used by the tests).
#[cfg(test)]
pub fn is(e: &Error, r: Refusal) -> bool {
    e.downcast_ref::<Refusal>() == Some(&r)
}

fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

impl Item {
    /// What each state requires, so a damaged file fails closed instead of reaching a missing reply.
    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.attempts < 0 {
            return Err("negative attempts".into());
        }
        let (has_reply, has_key, has_id) = (
            self.reply.is_some(),
            !self.key.is_empty(),
            !self.daemon_id.is_empty(),
        );
        match self.state.as_str() {
            STAGED if has_reply || has_id => Err("staged item carries a reply or daemon id".into()),
            STAGED => Ok(()),
            READY if !has_reply || !has_key || has_id => {
                Err("ready item needs a reply and a key and no daemon id".into())
            }
            READY => Ok(()),
            POSTED if !has_reply || !has_key || !has_id => {
                Err("posted item needs a reply, a key and a daemon id".into())
            }
            POSTED => Ok(()),
            DEAD if self.reason.is_empty() && self.last_error.is_empty() => {
                Err("dead item needs a reason".into())
            }
            DEAD if has_id => Err("dead item has a daemon id".into()),
            DEAD => Ok(()),
            other => Err(format!("unknown state {other:?}")),
        }
    }

    pub fn encode(&self) -> String {
        let mut f: Vec<(&str, String)> = vec![
            ("message_id", json::quote(&self.message_id)),
            ("seq", self.seq.to_string()),
            ("thread", json::quote(&self.thread)),
            ("from", json::quote(&self.from)),
            ("subject", json::quote(&self.subject)),
            ("body", json::quote(&self.body)),
            ("state", json::quote(&self.state)),
            ("attempts", self.attempts.to_string()),
        ];
        if !self.last_error.is_empty() {
            f.push(("last_error", json::quote(&self.last_error)));
        }
        if let Some(r) = &self.reply {
            f.push((
                "reply",
                json::object(&[
                    ("reply_to", json::quote(&r.reply_to)),
                    ("to", json::quote(&r.to)),
                    ("subject", json::quote(&r.subject)),
                    ("body", json::quote(&r.body)),
                ]),
            ));
        }
        if !self.key.is_empty() {
            f.push(("key", json::quote(&self.key)));
        }
        if !self.daemon_id.is_empty() {
            f.push(("daemon_id", json::quote(&self.daemon_id)));
        }
        if !self.reason.is_empty() {
            f.push(("reason", json::quote(&self.reason)));
        }
        f.push(("updated", json::quote(&self.updated)));
        json::object(&f)
    }

    fn decode(raw: &[u8]) -> Option<Item> {
        let m = json::members(raw)?;
        let int = |name: &str| -> Option<i64> {
            m.iter()
                .rfind(|(k, v)| json::names(k, name) && *v != b"null")
                .map_or(Some(0), |(_, v)| {
                    std::str::from_utf8(v).ok()?.trim().parse().ok()
                })
        };
        let s = |name: &str| json::string_field(&m, name);
        let reply = match m.iter().rfind(|(k, _)| json::names(k, "reply")) {
            Some((_, v)) if *v != b"null" => {
                let r = json::members(v)?;
                Some(Reply {
                    reply_to: json::string_field(&r, "reply_to")?,
                    to: json::string_field(&r, "to")?,
                    subject: json::string_field(&r, "subject")?,
                    body: json::string_field(&r, "body")?,
                })
            }
            _ => None,
        };
        Some(Item {
            message_id: s("message_id")?,
            seq: int("seq")?,
            thread: s("thread")?,
            from: s("from")?,
            subject: s("subject")?,
            body: s("body")?,
            state: s("state")?,
            attempts: int("attempts")?,
            last_error: s("last_error")?,
            reply,
            key: s("key")?,
            daemon_id: s("daemon_id")?,
            reason: s("reason")?,
            updated: s("updated")?,
        })
    }
}

/// The directory sync that makes a rename durable; a test can replace it to fail after the rename happened.
type SyncDir = fn(&File) -> std::io::Result<()>;
fn real_sync(d: &File) -> std::io::Result<()> {
    d.sync_all()
}

/// A test hook that answers true to fail a save before it writes.
pub type Hook<T> = Box<dyn FnMut(&T) -> bool + Send>;

pub struct Ledger {
    dir: PathBuf,
    _lock: File,
    identity: Identity,
    boundary: i64,
    sync_dir: SyncDir,
    /// Test hooks: a true answer fails the save before it writes.
    pub fail_save: Option<Hook<Item>>,
    pub fail_meta: Option<Hook<()>>,
}

impl Ledger {
    /// Takes the directory's exclusive lock and checks, or records, its identity. `top` is the newest inbox seq now: a
    /// new ledger starts its boundary there, so mail that arrived before the bridge first ran is not replayed.
    pub fn open(dir: &Path, id: Identity, top: i64) -> Result<Ledger> {
        files::private_dir(&dir.join("items"))?;
        fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        let lock = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .open(dir.join("lock"))?;
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(Refusal::Locked.into());
        }
        let mut l = Ledger {
            dir: dir.to_path_buf(),
            _lock: lock,
            identity: id.clone(),
            boundary: top,
            sync_dir: real_sync,
            fail_save: None,
            fail_meta: None,
        };
        refuse_irregular(&dir.join("meta.json"))?;
        match fs::read(dir.join("meta.json")) {
            Ok(b) => {
                let (found, boundary) = Self::decode_meta(&b).ok_or("corrupt ledger metadata")?;
                if found != id {
                    return Err(Refusal::Identity.into());
                }
                l.boundary = boundary;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // The metadata is written before the first item is staged: items without it mean it was lost.
                for e in fs::read_dir(dir.join("items"))? {
                    let e = e?;
                    // by the directory entry, as Go does: a dangling link is an item that cannot be read, not an absence
                    let dir_entry = e.file_type()?.is_dir();
                    if !dir_entry && e.path().extension().is_some_and(|x| x == "json") {
                        return Err(Refusal::MetaMissing.into());
                    }
                }
                l.save_meta()?;
            }
            Err(e) => return Err(e.into()),
        }
        Ok(l)
    }

    /// The metadata, or None when it is damaged or ambiguous. A field that appears twice (in any letter case, as Go
    /// matches names) is refused: Go would let the later value win and this decoder must never read a different one.
    fn decode_meta(b: &[u8]) -> Option<(Identity, i64)> {
        let once = |m: &'_ [(String, &'_ [u8])], name: &str| -> Option<()> {
            (m.iter().filter(|(k, _)| json::names(k, name)).count() <= 1).then_some(())
        };
        let m = json::members(b)?;
        once(&m, "identity")?;
        once(&m, "boundary")?;
        let id = m.iter().find(|(k, _)| json::names(k, "identity"))?.1;
        let im = json::members(id)?;
        for f in ["origin", "seat", "mailbox_id"] {
            once(&im, f)?;
        }
        let boundary = m.iter().find(|(k, _)| json::names(k, "boundary"))?.1;
        Some((
            Identity {
                origin: json::string_field(&im, "origin")?,
                seat: json::string_field(&im, "seat")?,
                mailbox_id: json::string_field(&im, "mailbox_id")?,
            },
            std::str::from_utf8(boundary).ok()?.trim().parse().ok()?,
        ))
    }

    fn encode_meta(&self, boundary: i64) -> String {
        json::object(&[
            (
                "identity",
                json::object(&[
                    ("origin", json::quote(&self.identity.origin)),
                    ("seat", json::quote(&self.identity.seat)),
                    ("mailbox_id", json::quote(&self.identity.mailbox_id)),
                ]),
            ),
            ("boundary", boundary.to_string()),
        ])
    }

    fn save_meta(&mut self) -> Result<()> {
        if self.fail_meta.as_mut().is_some_and(|f| f(&())) {
            return Err("injected failure before the metadata save".into());
        }
        let text = self.encode_meta(self.boundary);
        self.write(&self.dir.join("meta.json"), text.as_bytes())
    }

    /// A private working directory for one message's transport runs.
    pub fn work_dir(&self, id: &str) -> Result<PathBuf> {
        if !safe_id(id) {
            return Err(format!("unsafe message id {id:?}").into());
        }
        let d = self.dir.join("work").join(id);
        files::private_dir(&d)?;
        Ok(d)
    }

    pub fn boundary(&self) -> i64 {
        self.boundary
    }

    /// Advances (never lowers) the boundary after every message up to it has been staged. A failed save puts the
    /// previous value back, so the next scan reads the same pages again.
    pub fn set_boundary(&mut self, seq: i64) -> Result<()> {
        if seq <= self.boundary {
            return Ok(());
        }
        let old = std::mem::replace(&mut self.boundary, seq);
        if let Err(e) = self.save_meta() {
            self.boundary = old;
            return Err(e);
        }
        Ok(())
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join("items").join(format!("{id}.json"))
    }

    /// The item, or None when the message is not staged.
    pub fn get(&self, id: &str) -> Result<Option<Item>> {
        if !safe_id(id) {
            return Err(format!("unsafe message id {id:?}").into());
        }
        let mut b = Vec::new();
        if !refuse_irregular(&self.path(id))? {
            return Ok(None);
        }
        match File::open(self.path(id)) {
            Ok(mut f) => f.read_to_end(&mut b).map(|_| ())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        let it = Item::decode(&b)
            .filter(|it| it.message_id == id)
            .ok_or_else(|| format!("corrupt ledger item {id}"))?;
        it.validate()
            .map_err(|e| format!("corrupt ledger item {id}: {e}"))?;
        Ok(Some(it))
    }

    /// Saves a received message once; one already staged is left exactly as it is.
    pub fn stage(&mut self, mut it: Item) -> Result<bool> {
        if !safe_id(&it.message_id) {
            return Err(format!("unsafe message id {:?}", it.message_id).into());
        }
        if self.get(&it.message_id)?.is_some() {
            return Ok(false);
        }
        it.state = STAGED.into();
        self.save(&mut it)?;
        Ok(true)
    }

    /// Writes an item atomically and durably.
    pub fn save(&mut self, it: &mut Item) -> Result<()> {
        if self.fail_save.as_mut().is_some_and(|f| f(it)) {
            return Err("injected failure before save".into());
        }
        it.updated = now();
        let text = it.encode();
        self.write(&self.path(&it.message_id), text.as_bytes())
    }

    /// Every item in arrival order (seq, then id).
    pub fn list(&self) -> Result<Vec<Item>> {
        let mut out = Vec::new();
        for e in fs::read_dir(self.dir.join("items"))? {
            let e = e?;
            let p = e.path();
            if e.file_type()?.is_dir() || p.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let id = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string();
            out.extend(self.get(&id)?);
        }
        out.sort_by(|a, b| (a.seq, &a.message_id).cmp(&(b.seq, &b.message_id)));
        Ok(out)
    }

    /// Replaces `path`: a private temporary file in the same directory, synced, renamed, and the directory synced.
    fn write(&self, path: &Path, content: &[u8]) -> Result<()> {
        // Threat assumption: the state directory is private (0700, the bridge's own user) and locked by this process.
        // The check and the rename are separate steps; a path changed between them by another process of the same user is
        // outside what this guards (that user can edit the state files directly). The check refuses damage and mistakes,
        // it is not a defence against a concurrent attacker.
        // The invariant for every state file: it is replaced only when absent or a regular file, so a link, a
        // directory or a device put there is never overwritten by a rename
        refuse_irregular(path)?;
        let dir = files::parent(path);
        let tmp = files::Temporary::write(&dir, ".tmp-", content, true)?;
        fs::rename(&tmp.path, path)?;
        let d = File::open(&dir)?;
        (self.sync_dir)(&d)?;
        Ok(())
    }
}

/// Whether a state file exists. A path that exists but is not a regular file (a link, even a dangling one, a
/// directory, a device) is refused, never read as absent and never replaced.
fn refuse_irregular(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_file() => Ok(true),
        Ok(_) => Err(format!("{} is not a regular file", path.display()).into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub fn now() -> String {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let (days, rem) = ((d.as_secs() / 86400) as i64, d.as_secs() % 86400);
    // civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:09}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        d.subsec_nanos()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opens again after a drop. A transport spawned by another test thread holds a copy of the lock's file between
    /// fork and exec, so the lock can outlive the drop by a moment; a real restart is a new process and has no such
    /// window.
    fn reopen(d: &Path, id: Identity, top: i64) -> Result<Ledger> {
        for _ in 0..200 {
            match Ledger::open(d, id.clone(), top) {
                Err(e) if is(&e, Refusal::Locked) => {
                    std::thread::sleep(std::time::Duration::from_millis(10))
                }
                r => return r,
            }
        }
        Ledger::open(d, id, top)
    }

    fn id() -> Identity {
        Identity {
            origin: "http://127.0.0.1:1".into(),
            seat: "worker".into(),
            mailbox_id: "m1".into(),
        }
    }
    fn dir(name: &str) -> PathBuf {
        // under the build's target directory, never the system temporary directory
        let base = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let d = base.join(format!("bridge-ledger-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn item(n: i64) -> Item {
        Item {
            message_id: format!("m{n}"),
            seq: n,
            thread: "T".into(),
            from: "s".into(),
            subject: "S".into(),
            body: "b".into(),
            ..Default::default()
        }
    }

    #[test]
    fn stages_once_and_lists_in_arrival_order() {
        let d = dir("stage");
        let mut l = reopen(&d, id(), 0).unwrap();
        assert!(l.stage(item(2)).unwrap());
        assert!(l.stage(item(1)).unwrap());
        assert!(
            !l.stage(item(1)).unwrap(),
            "a staged message is not staged twice"
        );
        let seqs: Vec<i64> = l.list().unwrap().iter().map(|i| i.seq).collect();
        assert_eq!(seqs, [1, 2]);
        assert_eq!(l.get("m1").unwrap().unwrap().state, STAGED);
    }

    #[test]
    fn item_round_trips_with_a_reply() {
        let d = dir("roundtrip");
        let mut l = reopen(&d, id(), 0).unwrap();
        let mut it = item(1);
        it.state = READY.into();
        it.key = "k".into();
        it.reply = Some(Reply {
            reply_to: "m1".into(),
            to: "s".into(),
            subject: "Re: \"S\" <x>".into(),
            body: "line\nä".into(),
        });
        l.save(&mut it).unwrap();
        assert_eq!(l.get("m1").unwrap().unwrap(), it);
    }

    #[test]
    fn a_second_owner_and_another_identity_are_refused() {
        let d = dir("owner");
        let l = reopen(&d, id(), 0).unwrap();
        assert!(is(&reopen(&d, id(), 0).err().unwrap(), Refusal::Locked));
        drop(l);
        let mut other = id();
        other.mailbox_id = "m2".into();
        assert!(is(&reopen(&d, other, 0).err().unwrap(), Refusal::Identity));
        let mut other = id();
        other.origin = "https://elsewhere.example".into();
        assert!(is(&reopen(&d, other, 0).err().unwrap(), Refusal::Identity));
        reopen(&d, id(), 0).unwrap();
    }

    #[test]
    fn a_new_ledger_starts_at_the_top_and_the_boundary_never_lowers() {
        let d = dir("boundary");
        let mut l = reopen(&d, id(), 7).unwrap();
        assert_eq!(l.boundary(), 7);
        l.set_boundary(3).unwrap();
        assert_eq!(l.boundary(), 7);
        l.set_boundary(9).unwrap();
        drop(l);
        assert_eq!(
            reopen(&d, id(), 100).unwrap().boundary(),
            9,
            "an existing ledger keeps its own"
        );
    }

    #[test]
    fn a_failed_boundary_save_restores_the_old_value_and_a_retry_saves() {
        let d = dir("failmeta");
        let mut l = reopen(&d, id(), 0).unwrap();
        l.fail_meta = Some(Box::new(|_| true));
        assert!(l.set_boundary(3).is_err());
        assert_eq!(l.boundary(), 0);
        l.fail_meta = None;
        l.set_boundary(3).unwrap();
        drop(l);
        assert_eq!(reopen(&d, id(), 0).unwrap().boundary(), 3);
    }

    #[test]
    fn corrupt_and_semantically_corrupt_items_fail_closed() {
        type Damage = Box<dyn Fn(&mut Item)>;
        let cases: Vec<(&str, Damage)> = vec![
            (
                "ready without reply",
                Box::new(|i| {
                    i.state = READY.into();
                    i.key = "k".into();
                }),
            ),
            (
                "ready without key",
                Box::new(|i| {
                    i.state = READY.into();
                    i.reply = Some(Reply::default());
                }),
            ),
            (
                "posted without daemon id",
                Box::new(|i| {
                    i.state = POSTED.into();
                    i.key = "k".into();
                    i.reply = Some(Reply::default());
                }),
            ),
            (
                "posted without reply",
                Box::new(|i| {
                    i.state = POSTED.into();
                    i.key = "k".into();
                    i.daemon_id = "d".into();
                }),
            ),
            (
                "staged with a reply",
                Box::new(|i| {
                    i.reply = Some(Reply::default());
                }),
            ),
            (
                "dead with daemon id",
                Box::new(|i| {
                    i.state = DEAD.into();
                    i.reason = "r".into();
                    i.daemon_id = "d".into();
                }),
            ),
            (
                "dead without reason",
                Box::new(|i| {
                    i.state = DEAD.into();
                }),
            ),
            (
                "unknown state",
                Box::new(|i| {
                    i.state = "done".into();
                }),
            ),
            (
                "empty state",
                Box::new(|i| {
                    i.state = String::new();
                }),
            ),
            (
                "negative attempts",
                Box::new(|i| {
                    i.attempts = -1;
                }),
            ),
        ];
        for (name, mutate) in cases {
            let d = dir("semantic");
            let l = reopen(&d, id(), 0).unwrap();
            let mut it = item(1);
            mutate(&mut it);
            fs::write(l.path("m1"), it.encode()).unwrap(); // around save(): a damaged file
            assert!(l.get("m1").is_err(), "{name} was accepted");
            assert!(l.list().is_err(), "{name} was listed");
        }
        let d = dir("broken");
        let l = reopen(&d, id(), 0).unwrap();
        fs::write(l.path("m1"), "{broken").unwrap();
        assert!(l.get("m1").is_err());
        fs::write(l.path("m1"), item(2).encode()).unwrap();
        assert!(
            l.get("m1").is_err(),
            "a file whose message id is not its name"
        );
        assert!(l.get("../x").is_err(), "an unsafe id");
    }

    #[test]
    fn missing_metadata_with_items_fails_closed_and_an_empty_directory_starts_again() {
        let d = dir("nometa");
        let mut l = reopen(&d, id(), 0).unwrap();
        l.stage(item(1)).unwrap();
        drop(l);
        fs::remove_file(d.join("meta.json")).unwrap();
        let mut other = id();
        other.mailbox_id = "another".into();
        for who in [id(), other] {
            assert!(is(
                &reopen(&d, who, 99).err().unwrap(),
                Refusal::MetaMissing
            ));
        }
        assert!(!d.join("meta.json").exists(), "the metadata was recreated");
        let d = dir("interrupted");
        fs::create_dir_all(d.join("items")).unwrap();
        assert_eq!(reopen(&d, id(), 7).unwrap().boundary(), 7);
    }

    #[test]
    fn a_directory_sync_failure_after_the_rename_leaves_the_new_file() {
        let d = dir("syncfail");
        let mut l = reopen(&d, id(), 0).unwrap();
        l.sync_dir = |_| Err(std::io::Error::other("injected directory sync failure"));
        assert!(l.stage(item(1)).is_err(), "the failure is reported");
        l.sync_dir = real_sync;
        drop(l);
        let mut l = reopen(&d, id(), 0).unwrap();
        assert_eq!(
            l.get("m1").unwrap().unwrap().state,
            STAGED,
            "the renamed file survived"
        );
        assert!(!l.stage(item(1)).unwrap(), "so it is not staged twice");
    }

    #[test]
    fn the_state_directory_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("mode");
        let mut l = reopen(&d, id(), 0).unwrap();
        l.stage(item(1)).unwrap();
        assert_eq!(
            fs::metadata(&d).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(l.path("m1")).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn duplicate_or_mixed_case_metadata_fields_are_refused() {
        let d = dir("dupmeta");
        drop(reopen(&d, id(), 5).unwrap());
        let ident =
            r#""identity":{"origin":"http://127.0.0.1:1","seat":"worker","mailbox_id":"m1"}"#;
        for (name, text) in [
            ("boundary twice", format!("{{{ident},\"boundary\":5,\"boundary\":9}}")),
            ("boundary in two cases", format!("{{{ident},\"boundary\":5,\"Boundary\":9}}")),
            ("identity twice", format!("{{{ident},{ident},\"boundary\":5}}")),
            ("identity in two cases", format!("{{{ident},\"IDENTITY\":{{\"origin\":\"x\",\"seat\":\"y\",\"mailbox_id\":\"z\"}},\"boundary\":5}}")),
            ("mailbox twice", r#"{"identity":{"origin":"http://127.0.0.1:1","seat":"worker","mailbox_id":"m1","Mailbox_ID":"m2"},"boundary":5}"#.to_string()),
        ] {
            fs::write(d.join("meta.json"), text).unwrap();
            assert!(reopen(&d, id(), 0).is_err(), "{name} was accepted");
        }
        fs::write(d.join("meta.json"), format!("{{{ident},\"boundary\":5}}")).unwrap();
        assert_eq!(reopen(&d, id(), 0).unwrap().boundary(), 5);
    }

    #[test]
    fn a_link_in_place_of_a_state_file_is_refused_and_nothing_is_rewritten() {
        use std::os::unix::fs::symlink;
        // a dangling link where an item would be, with no metadata
        let d = dir("linkitem");
        let l = reopen(&d, id(), 0).unwrap();
        drop(l);
        fs::remove_file(d.join("meta.json")).unwrap();
        symlink(d.join("nowhere"), d.join("items").join("m1.json")).unwrap();
        assert!(is(
            &reopen(&d, id(), 9).err().unwrap(),
            Refusal::MetaMissing
        ));
        assert!(!d.join("meta.json").exists(), "the metadata was recreated");
        // a dangling link where an item is read or staged
        let d = dir("linkread");
        let mut l = reopen(&d, id(), 0).unwrap();
        symlink(d.join("nowhere"), l.path("m1")).unwrap();
        assert!(l.get("m1").is_err());
        assert!(
            l.stage(item(1)).is_err(),
            "a link is not replaced by a new item"
        );
        assert!(fs::symlink_metadata(l.path("m1"))
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(l.list().is_err());
        // a link where the metadata would be
        let d = dir("linkmeta");
        fs::create_dir_all(d.join("items")).unwrap();
        symlink(d.join("nowhere"), d.join("meta.json")).unwrap();
        assert!(reopen(&d, id(), 0).is_err());
        assert!(fs::symlink_metadata(d.join("meta.json"))
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn a_metadata_sync_failure_after_the_rename_restarts_from_the_surviving_file() {
        let d = dir("metasync");
        let mut l = reopen(&d, id(), 0).unwrap();
        l.sync_dir = |_| Err(std::io::Error::other("injected directory sync failure"));
        assert!(l.set_boundary(4).is_err(), "the failure is reported");
        assert_eq!(l.boundary(), 0, "the old value is put back in memory");
        drop(l);
        // the new file is on disk, so a restart continues from it; it never skips what was staged before
        assert_eq!(reopen(&d, id(), 0).unwrap().boundary(), 4);
    }

    #[test]
    fn a_direct_save_or_boundary_update_never_replaces_an_irregular_destination() {
        use std::os::unix::fs::symlink;
        let d = dir("directsave");
        let mut l = reopen(&d, id(), 0).unwrap();
        symlink(d.join("nowhere"), l.path("m1")).unwrap();
        let mut it = item(1);
        it.state = STAGED.into();
        assert!(l.save(&mut it).is_err());
        assert!(
            fs::symlink_metadata(l.path("m1"))
                .unwrap()
                .file_type()
                .is_symlink(),
            "the link was replaced"
        );
        // the metadata path becomes a link after open
        fs::remove_file(d.join("meta.json")).unwrap();
        symlink(d.join("nowhere"), d.join("meta.json")).unwrap();
        assert!(l.set_boundary(5).is_err());
        assert_eq!(l.boundary(), 0, "the old value stays in memory");
        assert!(fs::symlink_metadata(d.join("meta.json"))
            .unwrap()
            .file_type()
            .is_symlink());
    }
    // Proposed fail-closed policy: ambiguous metadata must not choose different
    // identity or boundary values in different implementations.
    fn review_ambiguous_metadata(name: &str, raw: &str) {
        let d = dir(name);
        drop(Ledger::open(&d, id(), 0).unwrap());
        fs::write(d.join("meta.json"), raw).unwrap();
        let result = Ledger::open(&d, id(), 0);
        assert!(result.is_err(), "ambiguous metadata accepted: {raw}");
        assert_eq!(fs::read(d.join("meta.json")).unwrap(), raw.as_bytes());
    }

    #[test]
    fn review_duplicate_boundary_is_refused_without_rewrite() {
        review_ambiguous_metadata(
            "review-duplicate-boundary",
            r#"{"identity":{"origin":"http://127.0.0.1:1","seat":"worker","mailbox_id":"m1"},"boundary":1,"BOUNDARY":99}"#,
        );
    }

    #[test]
    fn review_duplicate_identity_is_refused_without_rewrite() {
        review_ambiguous_metadata(
            "review-duplicate-identity",
            r#"{"identity":{"origin":"http://127.0.0.1:1","seat":"worker","mailbox_id":"m1"},"IDENTITY":{"origin":"http://127.0.0.1:1","seat":"worker","mailbox_id":"other"},"boundary":1}"#,
        );
    }

    #[test]
    fn review_missing_metadata_with_dangling_item_fails_closed() {
        use std::os::unix::fs::symlink;
        let d = dir("review-dangling-item");
        drop(Ledger::open(&d, id(), 0).unwrap());
        symlink("missing-target", d.join("items/m1.json")).unwrap();
        fs::remove_file(d.join("meta.json")).unwrap();
        let result = Ledger::open(&d, id(), 99);
        assert!(
            result.is_err(),
            "dangling item must not permit reinitialization"
        );
        assert!(!d.join("meta.json").exists(), "metadata was recreated");
    }

    #[test]
    fn review_direct_save_refuses_irregular_destination() {
        use std::os::unix::fs::symlink;
        let d = dir("review-save-link");
        let mut ledger = Ledger::open(&d, id(), 0).unwrap();
        let path = ledger.path("m1");
        symlink("missing-target", &path).unwrap();
        let mut entry = item(1);
        entry.state = STAGED.into();
        assert!(
            ledger.save(&mut entry).is_err(),
            "direct save replaced a state link"
        );
        assert!(fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn review_boundary_update_refuses_irregular_metadata_path() {
        use std::os::unix::fs::symlink;
        let d = dir("review-boundary-link");
        let mut ledger = Ledger::open(&d, id(), 0).unwrap();
        let path = d.join("meta.json");
        fs::remove_file(&path).unwrap();
        symlink("missing-target", &path).unwrap();
        assert!(
            ledger.set_boundary(5).is_err(),
            "boundary update replaced a metadata link"
        );
        assert_eq!(
            ledger.boundary(),
            0,
            "failed update must retain the boundary"
        );
        assert!(fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    /// Copies the checked-in state directory written by the Go bridge (from a real drill) into a fresh one.
    fn copy_fixture(name: &str, from: &str) -> PathBuf {
        let d = dir(name);
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join(from);
        fs::create_dir_all(d.join("items")).unwrap();
        fs::copy(src.join("meta.json"), d.join("meta.json")).unwrap();
        for e in fs::read_dir(src.join("items")).unwrap() {
            let e = e.unwrap();
            fs::copy(e.path(), d.join("items").join(e.file_name())).unwrap();
        }
        d
    }

    #[test]
    fn a_state_directory_written_by_the_go_bridge_opens_lists_and_round_trips() {
        let d = copy_fixture("gostate", "testdata/go-written-state");
        // the identity is the one recorded in the Go-written metadata
        let meta = fs::read(d.join("meta.json")).unwrap();
        let (identity, boundary) = Ledger::decode_meta(&meta).expect("the Go metadata decodes");
        let mut l = reopen(&d, identity.clone(), 0).unwrap();
        assert_eq!(l.boundary(), boundary);
        let items = l.list().unwrap();
        let states: Vec<&str> = items.iter().map(|i| i.state.as_str()).collect();
        assert_eq!(
            states.iter().filter(|s| **s == POSTED).count(),
            4,
            "{states:?}"
        );
        assert_eq!(
            states.iter().filter(|s| **s == DEAD).count(),
            1,
            "{states:?}"
        );
        assert!(items
            .iter()
            .filter(|i| i.state == POSTED)
            .all(|i| i.reply.is_some() && !i.key.is_empty() && !i.daemon_id.is_empty()));
        assert!(items
            .iter()
            .filter(|i| i.state == DEAD)
            .all(|i| !i.reason.is_empty()));
        // a re-delivered message is not staged again, and a Go item survives a Rust write unchanged in meaning
        assert!(!l.stage(items[0].clone()).unwrap());
        let mut again = items[0].clone();
        l.save(&mut again).unwrap();
        assert_eq!(
            l.get(&again.message_id).unwrap().unwrap().reply,
            items[0].reply
        );
        // and another identity is refused as it is for a Rust-written directory
        drop(l);
        let mut other = identity;
        other.mailbox_id = "another".into();
        assert!(is(
            &Ledger::open(&d, other, 0).err().unwrap(),
            Refusal::Identity
        ));
    }
}
