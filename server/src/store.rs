//! The daemon's SQLite store, opened read-only. Nothing here writes, migrates or creates the file.

use crate::config::Result;
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The tables and columns a read needs. The daemon numbers no schema versions: its migrations are detected,
/// so a store this service cannot read is recognised by what it lacks. Extra tables and columns are ignored.
pub(crate) const COLUMNS: &[(&str, &[&str])] = &[
    ("owner", &[]),
    ("agents", &["name", "key"]),
    ("mailbox_ids", &["id", "box"]),
    ("addresses", &["address", "box", "current"]),
    (
        "messages",
        &[
            "seq",
            "id",
            "sender",
            "subject",
            "body",
            "created_text",
            "parent_id",
            "conversation_id",
            "record_json",
        ],
    ),
    (
        "deliveries",
        &[
            "seq",
            "seat",
            "delivered_at",
            "noticed_at",
            "answered_at",
            "record_json",
        ],
    ),
    (
        "mail_receipts",
        &["id", "seat", "opened", "replied", "state", "due"],
    ),
    ("message_readers", &["id", "seat"]),
    ("thread_members", &["seq", "root"]),
    ("email_outbox", &["id", "state"]),
];

/// Refuses a connection to a store that lacks a table or column a read needs.
fn verify(c: &Connection) -> Result<()> {
    let mut query = c.prepare("SELECT name FROM pragma_table_info(?)")?;
    for (table, columns) in COLUMNS {
        let found = query
            .query_map([table], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if found.is_empty() {
            return Err(format!("the store has no {table} table").into());
        }
        if let Some(missing) = columns
            .iter()
            .find(|column| !found.iter().any(|f| f == *column))
        {
            return Err(format!("the store's {table} table has no {missing} column").into());
        }
    }
    Ok(())
}

#[derive(Clone)]
pub struct Store {
    path: PathBuf,
}

pub fn hash(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The credential as the daemon takes it: exactly 43 characters of the URL-safe alphabet.
pub fn credential(s: &str) -> bool {
    s.len() == 43
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

impl Store {
    pub fn new(path: &Path) -> Self {
        Store { path: path.into() }
    }

    /// A new read-only connection, verified. One per request: opening is cheap and keeps a read from outliving it.
    pub fn open(&self) -> Result<Connection> {
        let c = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        c.pragma_update(None, "query_only", true)?;
        verify(&c)?;
        Ok(c)
    }

    /// Refuses to start on a file that is not a store this service can read.
    pub fn check(&self) -> Result<()> {
        self.open()
            .map_err(|e| format!("cannot use the store: {e}"))?;
        Ok(())
    }

    /// The name of the agent a credential belongs to, if it is one.
    pub fn agent(&self, c: &Connection, bearer: &str) -> rusqlite::Result<Option<String>> {
        if !credential(bearer) {
            return Ok(None);
        }
        // Older read-service databases predate managed leases.
        let sql = if c.table_exists(None, "seat_instances")? {
            "SELECT name FROM agents a WHERE a.key=?1
                AND NOT EXISTS (SELECT 1 FROM seat_instances WHERE seat=a.name)
                AND NOT EXISTS (SELECT 1 FROM archived_boxes WHERE box=a.name)
             UNION ALL
             SELECT i.seat FROM seat_instances i JOIN agents a ON a.name=i.seat
             WHERE i.secret=?1 AND a.key IS NOT NULL AND (i.scopes & 1)=1
                AND i.expires > (julianday('now')-2440587.5)*86400000
                AND i.epoch=(SELECT max(epoch) FROM seat_instances WHERE seat=i.seat)
                AND NOT EXISTS (SELECT 1 FROM archived_boxes WHERE box=i.seat)"
        } else {
            "SELECT name FROM agents WHERE key=?1"
        };
        match c.query_row(sql, [hash(bearer)], |r| r.get(0)) {
            Ok(name) => Ok(Some(name)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_and_credentials() {
        assert_eq!(
            hash("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(credential(&"a".repeat(43)));
        for bad in [
            String::new(),
            "a".repeat(42),
            "a".repeat(44),
            format!("{}!", "a".repeat(42)),
        ] {
            assert!(!credential(&bad));
        }
    }

    #[test]
    fn a_store_without_the_tables_is_refused() {
        let dir = std::env::temp_dir().join(format!("oai-read-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("console.sqlite");
        {
            let c = Connection::open(&path).unwrap();
            c.execute("CREATE TABLE owner(id INTEGER)", []).unwrap();
        }
        assert!(Store::new(&path).check().is_err());
        {
            // Every table, but one column a read needs is missing.
            let c = Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE mail_receipts(id TEXT, seat TEXT, opened INTEGER, replied INTEGER, state TEXT, due INTEGER);
                 CREATE TABLE message_readers(id TEXT, seat TEXT);
                 CREATE TABLE thread_members(seq INTEGER, root TEXT);
                 CREATE TABLE email_outbox(id TEXT, state TEXT);
                 CREATE TABLE agents(name TEXT);
                 CREATE TABLE mailbox_ids(id TEXT, box TEXT);
                 CREATE TABLE addresses(address TEXT, box TEXT, current INTEGER);
                 CREATE TABLE messages(seq INTEGER, id TEXT, sender TEXT, subject TEXT, body BLOB, created_text TEXT, parent_id TEXT, conversation_id TEXT, record_json TEXT);
                 CREATE TABLE deliveries(seq INTEGER, seat TEXT, delivered_at INTEGER, noticed_at INTEGER, answered_at INTEGER, record_json TEXT);",
            )
            .unwrap();
        }
        let refused = Store::new(&path).check().unwrap_err().to_string();
        assert!(refused.contains("no key column"), "{refused}");
        Connection::open(&path)
            .unwrap()
            .execute("ALTER TABLE agents ADD COLUMN key TEXT", [])
            .unwrap();
        assert!(Store::new(&path).check().is_ok());
        assert!(Store::new(&dir.join("missing.sqlite")).check().is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn read_service_honors_leases_and_legacy_databases() {
    let c = Connection::open_in_memory().unwrap();
    let store = Store::new(Path::new("unused"));
    let key = "a".repeat(43);
    let lease = "b".repeat(43);
    c.execute_batch("CREATE TABLE agents(name,key); INSERT INTO agents VALUES('seat',NULL);")
        .unwrap();
    c.execute("UPDATE agents SET key=?", [hash(&key)]).unwrap();
    let allowed = |k: &str| store.agent(&c, k).unwrap().is_some();
    assert!(allowed(&key));
    c.execute_batch("CREATE TABLE archived_boxes(box); CREATE TABLE seat_instances(seat,secret,epoch,scopes,expires);").unwrap();
    c.execute(
        "INSERT INTO seat_instances VALUES('seat',?,1,1,9000000000000)",
        [hash(&lease)],
    )
    .unwrap();
    assert!(!allowed(&key) && allowed(&lease));
    c.execute_batch("UPDATE seat_instances SET scopes=2")
        .unwrap();
    assert!(!allowed(&lease));
    c.execute_batch("UPDATE seat_instances SET scopes=1, expires=1")
        .unwrap();
    assert!(!allowed(&lease) && !allowed(&key));
    c.execute_batch("UPDATE seat_instances SET expires=9000000000000; INSERT INTO seat_instances VALUES('seat',NULL,2,1,0)").unwrap();
    assert!(!allowed(&lease));
}
