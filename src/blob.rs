use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use openagentinbox_read_service::blob as reader;
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};
type Checked<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub const LIMIT: usize = 65536;
const IO: Error = Error(503, "payload unavailable");
fn private(p: &Path) -> std::io::Result<()> {
    if p.is_symlink() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    if !p.exists()
        && let Err(e) = fs::DirBuilder::new().mode(0o700).create(p)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(e);
    }
    fs::File::open(p.parent().unwrap())?.sync_all()
}
pub(crate) fn put(root: &Path, data: &[u8]) -> Checked<()> {
    let digest = format!("{:x}", Sha256::digest(data));
    let shard = root.join(&digest[..2]);
    private(root)?;
    private(&shard)?;
    let target = shard.join(&digest);
    if !target.try_exists()? {
        let tmp = shard.join(format!(".stage-{}", id()));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        let res = (|| -> std::io::Result<()> {
            file.write_all(data)?;
            file.sync_all()?;
            match fs::hard_link(&tmp, &target) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
                other => other,
            }
        })();
        fs::remove_file(tmp)?;
        res?;
    }
    reader::read(root, &digest, data.len() as i64)?;
    fs::File::open(shard)?.sync_all()?;
    Ok(())
}
// Authenticate before expensive staging and authorize again in the commit transaction.
pub async fn stage(db: &Db, path: &str, key: &str, session: &str, v: &V) -> Result<()> {
    let mut payloads = vec![];
    let text = if path == "channel/telegram-update" {
        v["message"]["text"].as_str()
    } else {
        v["body"].as_str()
    };
    if let Some(s) = text {
        let s = if path.starts_with("channel/") {
            s
        } else {
            s.trim()
        };
        if s.len() > LIMIT {
            payloads.push(s.as_bytes().to_vec())
        }
    }
    for k in ["fileData", "raw"] {
        if let Some(s) = v[k].as_str().filter(|s| s.len() > LIMIT) {
            let bytes = STANDARD.decode(s).map_err(|_| BAD)?;
            if bytes.len() > LIMIT {
                payloads.push(bytes)
            }
        }
    }
    if payloads.is_empty() {
        return Ok(());
    }
    let k = key.to_owned();
    let cookie = session.to_owned();
    let route = path.to_owned();
    let args = v.clone();
    db.run(false, 0, move |c, _| {
        match route.as_str() {
            "agent/send" => {
                auth::actor(c, &k, "send", &args)?;
            }
            "desk/send" if auth::session(c, &cookie)? => {}
            "channel/receive" | "channel/telegram-update"
                if c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM endpoints WHERE secret=?)",
                    [&k],
                    |r| r.get::<_, bool>(0),
                )? => {}
            _ => return Err(DENY),
        }
        Ok(V::Null)
    })
    .await?;
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let slot = SLOTS.try_acquire().map_err(|_| IO)?;
    let root = db.dir.join("blobs");
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        for data in payloads {
            put(&root, &data).map_err(|_| IO)?
        }
        Ok(())
    })
    .await
    .map_err(|_| IO)?
}
pub fn attach(c: &Connection, mid: &str, kind: &str, data: &[u8]) -> Result<()> {
    let digest = format!("{:x}", Sha256::digest(data));
    let path = Path::new(c.path().ok_or(IO)?)
        .parent()
        .ok_or(IO)?
        .join("blobs")
        .join(&digest[..2])
        .join(&digest);
    if !path.is_file()
        || path.is_symlink()
        || path.metadata().map_err(|_| IO)?.len() != data.len() as u64
    {
        return Err(IO);
    }
    c.execute(
        "INSERT INTO payload_refs VALUES(?,?,?,?)",
        params![mid, kind, digest, data.len() as i64],
    )?;
    Ok(())
}
pub fn hydrate(c: &Connection, row: &mut V) -> Result<()> {
    if let Some(body) = reader::body(c, field(row, "id")?).map_err(|_| IO)? {
        row["body"] = json!(body)
    }
    Ok(())
}
pub fn bytes(c: &Connection, id: &str, kind: &str, inline: Vec<u8>) -> Result<Vec<u8>> {
    Ok(reader::load(c, id, kind).map_err(|_| IO)?.unwrap_or(inline))
}
// Pack precisely the objects referenced by the frozen SQLite copy.
pub fn pack(source: &Connection, copy: &mut Connection) -> Checked<()> {
    if !copy.table_exists(None, "payload_refs")? || copy.table_exists(None, "payload_pack")? {
        return Ok(());
    }
    let root = Path::new(source.path().ok_or("no database path")?)
        .parent()
        .unwrap()
        .join("blobs");
    let tx = copy.transaction()?;
    tx.execute_batch("CREATE TABLE payload_pack(digest TEXT PRIMARY KEY,data BLOB NOT NULL)")?;
    {
        let mut stmt = tx.prepare("SELECT DISTINCT digest,size FROM payload_refs")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let bytes = reader::read(&root, &key, row.get(1)?)?;
            tx.execute("INSERT INTO payload_pack VALUES(?,?)", params![key, bytes])?;
        }
    }
    tx.commit()?;
    Ok(())
}
pub fn restore(db: &Connection, dir: &Path) -> Checked<()> {
    if !db.table_exists(None, "payload_pack")? {
        return Ok(());
    }
    let _pin = pin(dir, true)?;
    {
        let mut stmt=db.prepare("SELECT DISTINCT r.digest,r.size,p.data FROM payload_refs r LEFT JOIN payload_pack p USING(digest)")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let bytes: Vec<u8> = r.get(2)?;
            reader::check(&bytes, &r.get::<_, String>(0)?, r.get(1)?)?;
            put(&dir.join("blobs"), &bytes)?;
        }
    }
    db.execute_batch("DROP TABLE payload_pack")?;
    Ok(())
}
pub fn pin(dir: &Path, exclusive: bool) -> Checked<fs::File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(dir.join("payload.lock"))?;
    if exclusive {
        file.try_lock()?
    } else {
        file.lock_shared()?
    }
    Ok(file)
}
// Requires both the stopped-writer directory lock and exclusive snapshot pin.
pub fn prune(c: &Connection, dir: &Path) -> Checked<usize> {
    let _pin = pin(dir, true)?;
    let root = dir.join("blobs");
    let mut removed = 0;
    let protected = backup::protected(dir)?;
    if root.is_symlink() {
        return Err("unexpected blob root".into());
    }
    if !root.exists() {
        return Ok(0);
    }
    if !c.table_exists(None, "payload_refs")?
        || c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? != "ok"
    {
        return Err("cannot verify references".into());
    }
    for d in fs::read_dir(root)? {
        let d = d?;
        if !d.file_type()?.is_dir() || d.file_name().len() != 2 {
            continue;
        }
        for f in fs::read_dir(d.path())? {
            let f = f?;
            let key = f.file_name().to_string_lossy().into_owned();
            if !f.file_type()?.is_file() || f.metadata()?.modified()?.elapsed()?.as_secs() < 86400 {
                continue;
            }
            if !(key.len() == 64
                && key.bytes().all(|b| b.is_ascii_hexdigit())
                && key.starts_with(d.file_name().to_str().ok_or("invalid shard")?)
                || key
                    .strip_prefix(".stage-")
                    .is_some_and(|v| Uuid::parse_str(v).is_ok()))
            {
                continue;
            }
            if !protected.contains(&key)
                && !c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM payload_refs WHERE digest=?)",
                    [key],
                    |r| r.get::<_, bool>(0),
                )?
            {
                fs::remove_file(f.path())?;
                removed += 1;
            }
        }
        fs::File::open(d.path())?.sync_all()?;
    }
    Ok(removed)
}
