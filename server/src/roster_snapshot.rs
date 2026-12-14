//! A complete local mailbox snapshot; this does not assert listener liveness.
use crate::{config::Result, json};
use rusqlite::{Connection, OpenFlags};
use std::io::Write;

const MAX_ENTRIES: usize = 10_000;
const MAX_BYTES: usize = 4 * 1024 * 1024;

pub fn write(path: &str, out: &mut impl Write) -> Result<()> {
    let mut c = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;
    c.pragma_update(None, "query_only", true)?;
    let tx = c.transaction()?;
    let generated: String =
        tx.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
            r.get(0)
        })?;
    let invalid_archive: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM archived_boxes z LEFT JOIN mailbox_ids i ON i.box=z.box LEFT JOIN agents g ON g.name=z.box WHERE i.id IS NULL OR i.id IS NOT z.mailbox_id OR g.name IS NULL)", [], |r| r.get(0))?;
    if invalid_archive {
        return Err("mailbox snapshot has inconsistent archive identity".into());
    }
    let missing_identity: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM agents g LEFT JOIN mailbox_ids i ON i.box=g.name WHERE i.id IS NULL)", [], |r| r.get(0))?;
    if missing_identity {
        return Err("mailbox snapshot has missing mailbox identity".into());
    }
    let mut stmt = tx.prepare("SELECT a.address, EXISTS(SELECT 1 FROM archived_boxes z WHERE z.box=g.name), g.key IS NOT NULL, strftime('%Y-%m-%dT%H:%M:%fZ',(SELECT MAX(m.created_at) FROM messages m WHERE m.sender=g.name)/1000.0,'unixepoch'), strftime('%Y-%m-%dT%H:%M:%fZ',(SELECT MAX(d.accepted_at) FROM deliveries d WHERE d.seat=g.name)/1000.0,'unixepoch'), (SELECT MAX(m.created_at) FROM messages m WHERE m.sender=g.name), (SELECT MAX(d.accepted_at) FROM deliveries d WHERE d.seat=g.name) FROM agents g JOIN addresses a ON a.box=g.name AND a.current=1 ORDER BY a.address COLLATE BINARY")?;
    let rows = stmt.query_map([], |r| {
        let name = r.get_ref(0)?.as_str()?;
        if name.len() > MAX_BYTES {
            return Err(rusqlite::Error::InvalidQuery);
        }
        Ok((
            name.to_owned(),
            r.get::<_, bool>(1)?,
            r.get::<_, bool>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<i64>>(5)?,
            r.get::<_, Option<i64>>(6)?,
        ))
    })?;
    let mut entries = Vec::new();
    let mut encoded_entries_bytes = 0usize;
    let mut previous_name: Option<String> = None;
    for row in rows {
        if entries.len() == MAX_ENTRIES {
            return Err("mailbox snapshot exceeds entry limit".into());
        }
        let (name, archived, enabled, sent, received, sent_raw, received_raw) = row?;
        if previous_name.as_deref() == Some(name.as_str()) {
            return Err("mailbox snapshot has duplicate current addresses".into());
        }
        previous_name = Some(name.clone());
        if (sent_raw.is_some() && sent.is_none()) || (received_raw.is_some() && received.is_none())
        {
            return Err("mailbox snapshot contains an unrepresentable event timestamp".into());
        }
        let opt = |v: Option<String>| v.map(|s| json::quote(&s)).unwrap_or_else(|| "null".into());
        let entry = json::object(&[
            ("name", json::quote(&name)),
            ("archived", archived.to_string()),
            ("credential_enabled", enabled.to_string()),
            ("last_sent_at", opt(sent)),
            ("last_received_at", opt(received)),
        ]);
        encoded_entries_bytes = encoded_entries_bytes
            .checked_add(entry.len() + 1)
            .ok_or("mailbox snapshot exceeds byte limit")?;
        if encoded_entries_bytes > MAX_BYTES {
            return Err("mailbox snapshot exceeds byte limit".into());
        }
        entries.push(entry);
    }
    drop(stmt);
    let invalid_addresses: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM agents g WHERE (SELECT COUNT(*) FROM addresses a WHERE a.box=g.name AND a.current=1) != 1)", [], |r| r.get(0))?;
    if invalid_addresses {
        return Err("mailbox snapshot has missing or duplicate current addresses".into());
    }
    tx.commit()?;
    let body = json::object(&[
        ("schema", json::quote("openagentinbox.roster/v1")),
        ("generated_at", json::quote(&generated)),
        ("entries", format!("[{}]", entries.join(","))),
    ]);
    if body.len().checked_add(1).is_none_or(|n| n > MAX_BYTES) {
        return Err("mailbox snapshot exceeds byte limit".into());
    }
    writeln!(out, "{body}")?;
    out.flush()?;
    Ok(())
}
