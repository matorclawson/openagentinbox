use super::*;
use std::{
    fs::{File, OpenOptions},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
type Checked<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub fn snapshot(db: &Connection, path: &Path) -> Checked<()> {
    let dir = Path::new(db.path().ok_or("no database")?).parent().unwrap();
    let _pin = blob::pin(dir, false)?;
    let parent = path
        .parent()
        .filter(|x| !x.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temp = parent.join(format!(".snapshot-{}", id()));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let result = (|| -> Checked<()> {
        db.backup("main", &temp, None::<fn(rusqlite::backup::Progress)>)?;
        let mut copy = Connection::open(&temp)?;
        copy.pragma_update(None, "journal_mode", "DELETE")?;
        blob::pack(db, &mut copy)?;
        if copy.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? != "ok" {
            return Err("invalid snapshot".into());
        }
        drop(copy);
        file.sync_all()?;
        std::fs::hard_link(&temp, path)?;
        File::open(parent)?.sync_all()?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&temp);
    result
}
pub fn prepare(db: &Connection, dir: &Path) -> Checked<bool> {
    let old: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='letters' AND type='table')",
        [],
        |r| r.get(0),
    )?;
    if old {
        let columns: String = db.query_row(
            "SELECT group_concat(name,',') FROM pragma_table_info('letters')",
            [],
            |r| r.get(0),
        )?;
        if columns != "seq,id,src,dst,subject,body,at,operation"
            || db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='messages')",
                [],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err("unrecognized or mixed legacy store".into());
        }
        db.prepare("SELECT key FROM agents")?;
        db.prepare("SELECT username,password FROM owner")?;
        snapshot(db, &dir.join(format!("pre-native-{}.sqlite", id())))?;
    }
    Ok(old)
}
// The old daemon must be stopped. The caller owns the schema transaction.
pub fn letters(c: &Connection) -> Checked<()> {
    {
        let mut source=c.prepare("SELECT seq,id,src,dst,subject,body,at,operation,CAST(round(unixepoch(at,'subsec')*1000) AS INTEGER) FROM letters ORDER BY seq")?;
        let mut items = source.query([])?;
        while let Some(r) = items.next()? {
            let seq: i64 = r.get(0)?;
            let id: String = r.get(1)?;
            let src: String = r.get(2)?;
            let dst: String = r.get(3)?;
            let subject: String = r.get(4)?;
            let body: String = r.get(5)?;
            let stamp: String = r.get(6)?;
            let key: String = r.get(7)?;
            let ts: i64 = r.get(8)?;
            if seq <= 0 {
                return Err("invalid legacy sequence".into());
            }
            let digest = fingerprint::digest(
                &src,
                "",
                "",
                &subject,
                1,
                std::slice::from_ref(&dst),
                body.as_bytes(),
                false,
                "",
                0,
                &[],
            );
            c.execute("INSERT INTO messages(seq,id,sender,subject,created_at,created_text,bytes,body,preview,display_body) VALUES(?,?,?,?,?,?,?,?,?,?)",params![seq,id,src,subject,ts,stamp,body.len() as i64,body.as_bytes(),body.chars().take(160).collect::<String>(),body])?;
            c.execute(
                "INSERT INTO operations(op_key,digest,message_id,created_at) VALUES(?,?,?,?)",
                params![format!("console/{src}/{key}"), digest, id, ts],
            )?;
            persist::deliver(c, seq, &id, &dst, "fyi", 0).map_err(|_| "legacy delivery failed")?;
        }
    }
    if c.query_row("SELECT EXISTS(SELECT 1 FROM letters l WHERE NOT EXISTS(SELECT 1 FROM messages m JOIN deliveries d USING(seq) WHERE m.seq=l.seq AND m.id=l.id AND m.sender=l.src AND d.seat=l.dst AND m.subject=l.subject AND m.body=CAST(l.body AS BLOB)))",[],|r|r.get::<_,bool>(0))?{return Err("unmatched legacy records".into())}
    c.execute_batch("DROP TABLE letters")?;
    Ok(())
}
