// Data backups have their own trust domain. No signing secrets enter the process.
use super::*;
use openagentinbox_read_service::blob as reader;
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
type Checked<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Refs = Vec<(String, i64)>;
fn file(p: &Path) -> Checked<File> {
    Ok(OpenOptions::new()
        .read(true)
        .write(true)
        .mode(0o600)
        .create_new(true)
        .open(p)?)
}
fn regular(p: &Path) -> Checked<()> {
    if !fs::symlink_metadata(p)?.is_file() {
        return Err("expected regular backup file".into());
    }
    Ok(())
}
fn publish(path: &Path, data: &[u8]) -> Checked<()> {
    let dir = path.parent().unwrap();
    let stage = dir.join(format!(".stage-{}", id()));
    let mut f = file(&stage)?;
    let result = (|| -> Checked<()> {
        f.write_all(data)?;
        f.sync_all()?;
        fs::hard_link(&stage, path)?;
        File::open(dir)?.sync_all()?;
        Ok(())
    })();
    let _ = fs::remove_file(stage);
    result
}
fn refs(c: &Connection) -> Checked<Refs> {
    if !c.table_exists(None, "payload_refs")? || c.table_exists(None, "payload_pack")? {
        return Err("open the current mailbox schema before backup".into());
    }
    let mut stmt =
        c.prepare("SELECT DISTINCT digest,size FROM payload_refs ORDER BY digest,size")?;
    let mut refs = vec![];
    for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
        let (key, n) = row?;
        if key.len() != 64
            || !key.bytes().all(|b| b.is_ascii_hexdigit())
            || !(65537..=524288).contains(&n)
        {
            return Err("invalid payload reference".into());
        }
        refs.push((key, n))
    }
    Ok(refs)
}
fn digest(p: &Path) -> Checked<String> {
    let mut h = Sha256::new();
    std::io::copy(&mut File::open(p)?, &mut h)?;
    Ok(format!("{:x}", h.finalize()))
}
struct Pin(PathBuf, File);
impl Drop for Pin {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
impl Pin {
    fn create(dir: &Path, name: &str, refs: &Refs) -> Checked<Self> {
        let pins = dir.join("gc_pins");
        policy::private(&pins)?;
        let path = pins.join(name);
        let mut pin = Self(path.clone(), file(&path)?);
        pin.1.try_lock()?;
        serde_json::to_writer(&pin.1, refs)?;
        pin.1.flush()?;
        pin.1.sync_all()?;
        File::open(pins)?.sync_all()?;
        File::open(dir)?.sync_all()?;
        Ok(pin)
    }
}
// Caller owns the exclusive GC gate. An unlocked pin belongs to a dead backup.
pub fn protected(dir: &Path) -> Checked<HashSet<String>> {
    let pins = dir.join("gc_pins");
    let mut keep = HashSet::new();
    if pins.is_symlink() {
        return Err("unexpected pin directory".into());
    }
    if !pins.try_exists()? {
        return Ok(keep);
    }
    for e in fs::read_dir(pins)? {
        let path = e?.path();
        if !path.is_file() && !path.try_exists()? {
            continue;
        }
        regular(&path)?;
        Uuid::parse_str(path.file_name().unwrap().to_str().ok_or("invalid pin")?)?;
        let f = File::open(&path)?;
        match f.try_lock() {
            Ok(()) => fs::remove_file(path)?,
            Err(std::fs::TryLockError::WouldBlock) => {
                let refs: Refs = serde_json::from_reader(f)?;
                keep.extend(refs.into_iter().map(|r| r.0));
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(keep)
}
fn repo() -> Checked<PathBuf> {
    Ok(policy::backup_path()?.parent().unwrap().to_owned())
}

const V2: &str = "ac.zeo.openagentinbox.backup/v2";
const BLOCK: usize = 65536;
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn replace(path: &Path, data: &[u8]) -> Checked<()> {
    let dir = path.parent().unwrap();
    let stage = Scratch(dir.join(format!(".stage-{}", id())));
    let mut f = file(&stage.0)?;
    f.write_all(data)?;
    f.sync_all()?;
    fs::rename(&stage.0, path)?;
    File::open(dir)?.sync_all()?;
    Ok(())
}
fn valid(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
}
fn location(root: &Path, key: &str) -> Checked<PathBuf> {
    if !valid(key) || root.is_symlink() {
        return Err("invalid object path".into());
    }
    let shard = root.join(&key[..2]);
    if shard.is_symlink() || shard.join(key).is_symlink() {
        return Err("unexpected symlink".into());
    }
    Ok(shard.join(key))
}
#[derive(Default)]
struct Stats {
    added: usize,
    bytes: i64,
    repaired: usize,
    scrubbed: usize,
}
fn ensure(
    root: &Path,
    key: &str,
    n: i64,
    verify: bool,
    stats: &mut Stats,
    load: impl FnOnce() -> Checked<Vec<u8>>,
) -> Checked<()> {
    let dst = location(root, key)?;
    let exists = dst.try_exists()?;
    if exists {
        regular(&dst)?;
        if dst.metadata()?.len() == n as u64 {
            if !verify {
                return Ok(());
            }
            stats.scrubbed += 1;
            if digest(&dst)? == key {
                return Ok(());
            }
        }
    }
    let data = load()?;
    if data.len() != n as usize || format!("{:x}", Sha256::digest(&data)) != key {
        return Err("unverified repair source".into());
    }
    policy::private(dst.parent().unwrap())?;
    replace(&dst, &data)?;
    if digest(&dst)? != key {
        return Err("failed repository verification".into());
    }
    File::open(root)?.sync_all()?;
    if exists {
        stats.repaired += 1
    } else {
        stats.added += 1;
        stats.bytes += n
    }
    Ok(())
}
pub fn incremental() -> Checked<V> {
    let mailbox = policy::MailboxFile::resolve()?;
    let dir = mailbox.path().parent().unwrap();
    let source = Connection::open_with_flags(
        mailbox.path(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let repo = repo()?;
    let name = id();
    let lock = File::open(&repo)?;
    lock.try_lock()?;
    let scratch = Scratch(repo.join(format!(".stage-{name}.sqlite")));
    let sql = &scratch.0;
    let manifest = repo.join(format!("{name}.manifest"));
    let handle = file(&sql)?;

    let gate = blob::pin(dir, false)?;
    source.backup("main", &sql, None::<fn(rusqlite::backup::Progress)>)?;
    let copy = Connection::open(&sql)?;
    copy.pragma_update(None, "journal_mode", "DELETE")?;
    let objects = refs(&copy)?;
    let _pin = Pin::create(dir, &name, &objects)?;
    drop(gate);
    if copy.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? != "ok" {
        return Err("invalid backup database".into());
    }
    drop(copy);
    handle.sync_all()?;
    let root = repo.join("blobs");
    if root.is_symlink() {
        return Err("unexpected repository symlink".into());
    }
    policy::private(&root)?;
    let phase_file = repo.join("scrub-phase");
    if phase_file.is_symlink() {
        return Err("invalid phase".into());
    }
    let phase: u16 = if phase_file.try_exists()? {
        regular(&phase_file)?;
        fs::read_to_string(&phase_file)?.parse()?
    } else {
        0
    };
    if phase >= 16 {
        return Err("invalid phase".into());
    }
    let mut payload = Stats::default();
    for (key, n) in &objects {
        let verify = u16::from_str_radix(&key[..4], 16)? % 16 == phase;
        ensure(&root, key, *n, verify, &mut payload, || {
            Ok(reader::read(&dir.join("blobs"), key, *n)?)
        })?;
    }
    let mut blocks = Stats::default();
    let mut chunks = Refs::new();
    let mut input = File::open(sql)?;
    let size = input.metadata()?.len();
    let mut remain = size;
    let mut hash = Sha256::new();
    let mut buf = vec![0; BLOCK];
    while remain > 0 {
        let len = remain.min(BLOCK as u64) as usize;
        let block = &mut buf[..len];
        input.read_exact(block)?;
        hash.update(&*block);
        let key = format!("{:x}", Sha256::digest(&*block));
        ensure(&root, &key, len as i64, true, &mut blocks, || {
            Ok(block.to_vec())
        })?;
        chunks.push((key, len as i64));
        remain -= len as u64;
    }
    let record = json!({"format":V2,"snapshot":name,"sqlSha256":format!("{:x}",hash.finalize()),"sqlChunks":chunks,"objects":objects});
    publish(&manifest, &serde_json::to_vec(&record)?)?;
    replace(&phase_file, ((phase + 1) % 16).to_string().as_bytes())?;
    Ok(
        json!({"backup":manifest,"id":name,"objects":objects.len(),"added":payload.added,"addedBytes":payload.bytes,"signed":false,"scrubPhase":phase,"scrubbed":payload.scrubbed,"repaired":payload.repaired,"sqlBytes":size,"sqlAddedBytes":blocks.bytes,"sqlRepaired":blocks.repaired,"sqlChunks":chunks.len(),"next":"sign exact manifest bytes externally, then backup seal ID"}),
    )
}
pub fn inspect(action: &str, name: &str) -> Checked<V> {
    let repo = repo()?;
    let lock = File::open(&repo)?;
    lock.try_lock_shared()?;
    check(&repo, action, name, &mut HashSet::new())
}
fn check(repo: &Path, action: &str, name: &str, marks: &mut HashSet<String>) -> Checked<V> {
    if Uuid::parse_str(name)?.to_string() != name {
        return Err("invalid snapshot ID".into());
    }
    let path = repo.join(format!("{name}.manifest"));
    let sig = path.with_extension("sig");

    regular(&path)?;

    let raw = fs::read(&path)?;
    let Strict(m) = serde_json::from_slice(&raw)?;
    let mut incoming = None;
    if action == "seal" || action == "export" || sig.is_symlink() || sig.try_exists()? {
        let key_path = cli::home()?.join(".config/ac.zeo/openagentinbox/backup-trust.pub");
        regular(&key_path)?;
        let key = fs::read(key_path)?;
        let signature = if action == "seal" {
            let mut s = vec![];
            std::io::stdin().take(65).read_to_end(&mut s)?;
            incoming = Some(s.clone());
            s
        } else {
            regular(&sig)?;
            fs::read(&sig)?
        };
        if !openagentinbox_update::identity_signature(&key, &raw, &signature) {
            return Err("untrusted backup signature".into());
        }
    }
    let _scratch;
    let sql = if m["format"] == V2 {
        let chunks: Refs = serde_json::from_value(m["sqlChunks"].clone())?;
        let stage = repo.join(format!(".stage-{}.sqlite", id()));
        let mut out = file(&stage)?;
        _scratch = Scratch(stage.clone());
        for (i, (key, n)) in chunks.iter().enumerate() {
            let p = location(&repo.join("blobs"), key)?;
            regular(&p)?;
            if !(1..=BLOCK as i64).contains(n)
                || (i + 1 < chunks.len() && *n != BLOCK as i64)
                || p.metadata()?.len() != *n as u64
            {
                return Err("invalid chunk".into());
            }
            let data = fs::read(p)?;
            if format!("{:x}", Sha256::digest(&data)) != *key {
                return Err("chunk digest mismatch".into());
            }
            out.write_all(&data)?;
            marks.insert(key.clone());
        }
        out.flush()?;
        stage
    } else if m["format"] == "ac.zeo.openagentinbox.backup/v1" {
        path.with_extension("sqlite")
    } else {
        return Err("unknown backup format".into());
    };
    regular(&sql)?;
    if m["snapshot"] != name || m["sqlSha256"] != digest(&sql)? {
        return Err("backup manifest mismatch".into());
    }
    let db = Connection::open_with_flags(
        &sql,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let objects = refs(&db)?;
    if m["objects"] != json!(objects) {
        return Err("backup reference mismatch".into());
    }
    for (key, size) in &objects {
        regular(&location(&repo.join("blobs"), key)?)?;
        if action != "export" {
            reader::read(&repo.join("blobs"), key, *size)?;
        }
        marks.insert(key.clone());
    }
    if let Some(s) = incoming {
        publish(&sig, &s)?;
    }
    if action == "export" {
        let dest = policy::backup_path()?;
        upgrade::snapshot(&db, &dest)?;
        return Ok(json!({"backup":dest,"source":name,"signedSource":true}));
    }
    Ok(json!({"id":name,"signed":sig.is_file(),"scrubbed":action=="scrub","objects":objects.len()}))
}
pub fn prune(apply: bool) -> Checked<V> {
    let repo = repo()?;
    let lock = File::open(&repo)?;
    lock.try_lock()?;
    let mut marks = HashSet::new();
    let mut count = 0;
    for e in fs::read_dir(&repo)? {
        let p = e?.path();
        regular_or_dir(&p)?;
        match p.extension().and_then(|s| s.to_str()) {
            Some("manifest") => {
                check(
                    &repo,
                    "scrub",
                    p.file_stem().unwrap().to_str().ok_or("bad ID")?,
                    &mut marks,
                )?;
                count += 1;
            }
            Some("sig") => regular(&p.with_extension("manifest"))?,
            _ => {}
        }
    }
    let mut victims = vec![];
    let root = repo.join("blobs");
    policy::private(&root)?;
    for d in fs::read_dir(&root)? {
        let shard = d?.path();
        if !fs::symlink_metadata(&shard)?.is_dir() {
            return Err("invalid shard".into());
        }
        for e in fs::read_dir(&shard)? {
            let path = e?.path();
            regular(&path)?;
            let key = path.file_name().unwrap().to_str().ok_or("invalid key")?;
            if path != location(&root, key)? {
                return Err("invalid shard".into());
            }
            if !marks.contains(key) && path.metadata()?.modified()?.elapsed()?.as_secs() >= 86400 {
                victims.push(path);
            }
        }
    }
    if apply {
        for p in &victims {
            fs::remove_file(p)?;
            File::open(p.parent().unwrap())?.sync_all()?;
        }
    }
    Ok(
        json!({"dryRun":!apply,"snapshots":count,"eligible":victims.len(),"removed":if apply{victims.len()}else{0}}),
    )
}
fn regular_or_dir(path: &Path) -> Checked<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() && !meta.is_file() {
        return Err("invalid repository entry".into());
    }
    Ok(())
}
