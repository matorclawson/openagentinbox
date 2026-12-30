//! Shared immutable payload reader. Call only after mailbox authorization.
use rusqlite::{Connection, Error, OptionalExtension, Result};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
pub fn check(bytes: &[u8], hash: &str, size: i64) -> Result<()> {
    if size != bytes.len() as i64 || format!("{:x}", Sha256::digest(bytes)) != hash {
        return Err(Error::InvalidQuery);
    }
    Ok(())
}
pub fn read(dir: &Path, key: &str, size: i64) -> Result<Vec<u8>> {
    if key.len() != 64
        || !key.bytes().all(|b| b.is_ascii_hexdigit())
        || !(65537..=524288).contains(&size)
    {
        return Err(Error::InvalidQuery);
    }
    let shard = dir.join(&key[..2]);
    let p = shard.join(key);
    if dir.is_symlink()
        || shard.is_symlink()
        || p.is_symlink()
        || !p.is_file()
        || p.metadata().map_err(|_| Error::InvalidQuery)?.len() != size as u64
    {
        return Err(Error::InvalidQuery);
    }
    let bytes = fs::read(p).map_err(|_| Error::InvalidQuery)?;
    check(&bytes, key, size)?;
    Ok(bytes)
}
pub fn load(c: &Connection, id: &str, kind: &str) -> Result<Option<Vec<u8>>> {
    if !c.table_exists(None, "payload_refs")? {
        return Ok(None);
    }
    let Some((key, size)) = c
        .query_row(
            "SELECT digest,size FROM payload_refs WHERE mid=? AND kind=?",
            [id, kind],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )
        .optional()?
    else {
        return Ok(None);
    };
    if c.table_exists(None, "payload_pack")? {
        let bytes: Vec<u8> = c.query_row(
            "SELECT data FROM payload_pack WHERE digest=?",
            [&key],
            |r| r.get(0),
        )?;
        check(&bytes, &key, size)?;
        return Ok(Some(bytes));
    }
    let root = Path::new(c.path().ok_or(Error::InvalidQuery)?)
        .parent()
        .ok_or(Error::InvalidQuery)?
        .join("blobs");
    read(&root, &key, size).map(Some)
}
pub fn body(c: &Connection, id: &str) -> Result<Option<String>> {
    load(c, id, "body")?
        .map(|b| String::from_utf8(b).map_err(|_| Error::InvalidQuery))
        .transpose()
}
