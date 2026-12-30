//! One message as its reader sees it, without opening it: the answer the daemon gives to a read, with
//! the receipt fields as they are, and no write.

use crate::json;
use rusqlite::{Connection, Row};

/// A column that holds text, or bytes that are text, as Go reads it into a string.
fn text(r: &Row, i: usize) -> rusqlite::Result<String> {
    use rusqlite::types::ValueRef;
    Ok(match r.get_ref(i)? {
        ValueRef::Text(b) | ValueRef::Blob(b) => String::from_utf8_lossy(b).into_owned(),
        ValueRef::Integer(n) => n.to_string(),
        ValueRef::Real(f) => f.to_string(),
        ValueRef::Null => String::new(),
    })
}

/// The message `id` for `actor` as JSON, or None when the actor may not read it or there is no such
/// message. The caller is its sender, one of its recipients, or a reader it was shared with.
pub fn peek(c: &Connection, actor: &str, id: &str) -> rusqlite::Result<Option<String>> {
    // The text of the daemon's own query for an agent, so that the same row is the first.
    let found = c.query_row(
        "SELECT '',m.seq,coalesce((SELECT root FROM thread_members WHERE seq=m.seq),m.id),m.sender,d.seat,m.subject,m.body,m.created_text,coalesce(r.opened,0),coalesce(r.replied,0),coalesce(r.state,'fyi'),coalesce(r.due,0) FROM messages m JOIN deliveries d USING(seq) LEFT JOIN mail_receipts r ON r.id=m.id AND r.seat=d.seat WHERE m.id=? AND (m.sender=? OR d.seat=? OR EXISTS(SELECT 1 FROM message_readers WHERE id=m.id AND seat=?))",
        [id, actor, actor, actor],
        |r| {
            Ok((
                text(r, 2)?,
                text(r, 3)?,
                text(r, 4)?,
                text(r, 5)?,
                text(r, 6)?,
                text(r, 7)?,
                r.get::<_, i64>(8)?,
                r.get::<_, i64>(9)?,
                text(r, 10)?,
                r.get::<_, i64>(11)?,
            ))
        },
    );
    let (thread, src, dst, subject, body, at, opened, replied, state, due) = match found {
        Ok(row) => row,
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
        Err(e) => return Err(e),
    };
    let body = crate::blob::body(c, id)?.unwrap_or(body);
    let mut fields = vec![
        ("id", json::quote(id)),
        ("thread", json::quote(&thread)),
        ("src", json::quote(&src)),
        ("dst", json::quote(&dst)),
        ("subject", json::quote(&subject)),
        ("body", json::quote(&body)),
        ("at", json::quote(&at)),
        ("opened", opened.to_string()),
        ("replied", replied.to_string()),
        ("state", json::quote(&state)),
        ("due", due.to_string()),
    ];
    // What the letter adapter adds: mail from outside, and the state of mail sent outside.
    if src.starts_with("external:") {
        fields.push(("channel", json::quote("email")));
        fields.push(("trust", json::quote("external")));
        fields.push(("original_available", (actor == dst).to_string()));
    }
    if dst.contains('@') {
        let status: String =
            c.query_row("SELECT state FROM email_outbox WHERE id=?", [id], |r| {
                r.get(0)
            })?;
        fields.push(("email_status", json::quote(&status)));
    }
    Ok(Some(json::object(&fields)))
}
