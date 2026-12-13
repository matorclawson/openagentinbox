//! A local snapshot of current credential-enabled addresses, not a seat liveness feed.
use crate::config::Result;
use rusqlite::{Connection, OpenFlags};
use std::io::Write;

fn addresses(c: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut q = c.prepare("SELECT a.address FROM agents g JOIN addresses a ON a.box=g.name AND a.current=1 WHERE g.key IS NOT NULL AND NOT EXISTS (SELECT 1 FROM archived_boxes z WHERE z.box=g.name) ORDER BY a.address")?;
    let rows = q.query_map([], |r| r.get(0))?;
    rows.collect()
}

pub fn write(path: &str, out: &mut impl Write) -> Result<()> {
    let c = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;
    c.pragma_update(None, "query_only", true)?;
    // Collect before writing: a missing table or a read failure cannot appear as a complete list.
    let names = addresses(&c)?;
    for name in names {
        writeln!(out, "{name}")?;
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    #[test]
    fn current_enabled_unarchived_addresses_only() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE agents(name TEXT, key TEXT); CREATE TABLE addresses(address TEXT, box TEXT, current INTEGER); CREATE TABLE archived_boxes(box TEXT); INSERT INTO agents VALUES ('one','k'),('two',NULL),('three','k'),('four','k'); INSERT INTO addresses VALUES ('old','one',0),('z-renamed','one',1),('revoked','two',1),('archived','three',1),('a-current','four',1); INSERT INTO archived_boxes VALUES ('three');").unwrap();
        assert_eq!(addresses(&c).unwrap(), vec!["a-current", "z-renamed"]);
        c.execute_batch("DROP TABLE archived_boxes").unwrap();
        assert!(addresses(&c).is_err());
    }

    #[test]
    fn reads_uncheckpointed_wal_and_reports_output_failure() {
        let dir = std::env::temp_dir().join(format!("oai-roster-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let db = dir.join("store.sqlite");
        let c = Connection::open(&db).unwrap();
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE agents(name TEXT, key TEXT); CREATE TABLE addresses(address TEXT, box TEXT, current INTEGER); CREATE TABLE archived_boxes(box TEXT); INSERT INTO agents VALUES ('box','key'); INSERT INTO addresses VALUES ('current','box',1);").unwrap();
        let mut output = Vec::new();
        write(db.to_str().unwrap(), &mut output).unwrap();
        assert_eq!(output, b"current\n");
        struct Refuse;
        impl Write for Refuse {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::other("refused"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        assert!(write(db.to_str().unwrap(), &mut Refuse).is_err());
        c.execute_batch("DROP TABLE archived_boxes").unwrap();
        let mut incomplete = Vec::new();
        assert!(write(db.to_str().unwrap(), &mut incomplete).is_err());
        assert!(
            incomplete.is_empty(),
            "schema failure must not emit a partial roster"
        );
        let missing = dir.join("missing.sqlite");
        assert!(write(missing.to_str().unwrap(), &mut Vec::new()).is_err());
        assert!(!missing.exists());
        drop(c);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
