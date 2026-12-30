//! A mailbox's own mail, a page at a time, as designed in docs/design/export-own-mail.md. Nothing is written.

use crate::json;
use rusqlite::{Connection, Row};

/// What a page may weigh, as a page of the inbox listing does in the daemon.
const PAGE_BYTES: usize = 128 << 10;
const MAX_LIMIT: usize = 200;

/// A request this service refuses, with its closed code.
pub enum Refused {
    Cursor,
    Fields,
}

pub struct Query {
    after: i64,
    bodies: bool,
    limit: usize,
}

fn whole(s: &str) -> Option<u64> {
    (!s.is_empty() && s.len() < 19 && s.bytes().all(|c| c.is_ascii_digit()))
        .then(|| s.parse().ok())?
}

impl Query {
    /// The parameters of the query string, each at most once. `newest` is the highest position the store holds.
    pub fn parse(pairs: &[(String, String)], newest: i64) -> Result<Query, Refused> {
        let mut q = Query {
            after: 0,
            bodies: true,
            limit: MAX_LIMIT,
        };
        let mut seen: Vec<&str> = Vec::new();
        for (name, value) in pairs {
            if seen.contains(&name.as_str()) {
                return Err(Refused::Fields);
            }
            seen.push(name.as_str());
            match name.as_str() {
                "after" => {
                    let position = whole(value).filter(|&p| p >= 1 && !value.starts_with('0'));
                    match position {
                        Some(p) if (p as i64) <= newest => q.after = p as i64,
                        _ => return Err(Refused::Cursor),
                    }
                }
                "bodies" => match value.as_str() {
                    "0" => q.bodies = false,
                    "1" => q.bodies = true,
                    _ => return Err(Refused::Fields),
                },
                "limit" => match whole(value) {
                    Some(n) if (1..=MAX_LIMIT as u64).contains(&n) && !value.starts_with('0') => {
                        q.limit = n as usize
                    }
                    _ => return Err(Refused::Fields),
                },
                _ => return Err(Refused::Fields),
            }
        }
        Ok(q)
    }
}

fn text(r: &Row, i: usize) -> rusqlite::Result<String> {
    use rusqlite::types::ValueRef;
    Ok(match r.get_ref(i)? {
        ValueRef::Text(b) | ValueRef::Blob(b) => String::from_utf8_lossy(b).into_owned(),
        ValueRef::Integer(n) => n.to_string(),
        ValueRef::Real(f) => f.to_string(),
        ValueRef::Null => String::new(),
    })
}

/// JSON for a string that is null when empty.
fn optional(s: &str) -> String {
    if s.is_empty() {
        "null".into()
    } else {
        json::quote(s)
    }
}

/// Days since 1970-01-01 to a calendar date.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// Unix milliseconds as Go writes them in RFC 3339 with the shortest fraction, in UTC.
fn stamp(millis: i64) -> String {
    let (seconds, ms) = (millis.div_euclid(1000), millis.rem_euclid(1000));
    let (year, month, day) = civil(seconds.div_euclid(86_400));
    let rest = seconds.rem_euclid(86_400);
    let mut out = format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    );
    if ms != 0 {
        out.push_str(format!(".{ms:03}").trim_end_matches('0'));
    }
    out.push('Z');
    out
}

/// A time of a delivery: the exact text the record kept, else the milliseconds; null when there is neither.
fn moment(record: &str, key: &str, millis: i64) -> String {
    let kept = record
        .find(&format!("\"{key}\":\""))
        .map(|at| &record[at + key.len() + 4..])
        .and_then(|rest| rest.split('"').next())
        .filter(|s| !s.is_empty() && !s.contains('\\'));
    match kept {
        Some(s) => json::quote(s),
        None if millis != 0 => json::quote(&stamp(millis)),
        None => "null".into(),
    }
}

/// The names in a message's recipient list, in the order it was sent to them.
fn ordered(record: &str) -> Vec<String> {
    let Some(at) = record.find("\"recipients\":[") else {
        return Vec::new();
    };
    let list = &record[at + 14..];
    let end = list.find(']').unwrap_or(list.len());
    list[..end]
        .split(',')
        .filter_map(|s| {
            s.trim()
                .strip_prefix('"')?
                .strip_suffix('"')
                .map(str::to_string)
        })
        .collect()
}

fn item(c: &Connection, seat: &str, seq: i64, bodies: bool) -> rusqlite::Result<String> {
    let (id, from, created, subject, conversation, parent, body, record) = c.query_row(
        "SELECT id,sender,created_text,subject,coalesce(conversation_id,''),coalesce(parent_id,''),body,record_json FROM messages WHERE seq=?",
        [seq],
        |r| {
            Ok((
                text(r, 0)?,
                text(r, 1)?,
                text(r, 2)?,
                text(r, 3)?,
                text(r, 4)?,
                text(r, 5)?,
                text(r, 6)?,
                text(r, 7)?,
            ))
        },
    )?;
    let body = if bodies {
        crate::blob::body(c, &id)?.unwrap_or(body)
    } else {
        body
    };
    let rank = ordered(&record);
    let mut query = c.prepare(
        "SELECT d.seat,coalesce(d.delivered_at,0),coalesce(d.noticed_at,0),coalesce(d.answered_at,0),d.record_json,coalesce(r.opened,0),coalesce(r.replied,0),coalesce(r.state,'fyi'),coalesce(r.due,0) FROM deliveries d LEFT JOIN mail_receipts r ON r.id=?1 AND r.seat=d.seat WHERE d.seq=?2 AND (?3=?4 OR d.seat=?4) ORDER BY d.seat",
    )?;
    let mut copies: Vec<(String, String)> = Vec::new();
    let rows = query.query_map(rusqlite::params![id, seq, from, seat], |r| {
        let seat_name = text(r, 0)?;
        let record = text(r, 4)?;
        let body = json::object(&[
            ("recipient", json::quote(&seat_name)),
            (
                "delivered_at",
                moment(&record, "log_delivered_at", r.get(1)?),
            ),
            ("acked_at", moment(&record, "log_acked_at", r.get(2)?)),
            ("answered_at", moment(&record, "log_answered_at", r.get(3)?)),
            ("opened", r.get::<_, i64>(5)?.to_string()),
            ("replied", r.get::<_, i64>(6)?.to_string()),
            ("state", json::quote(&text(r, 7)?)),
            ("due", r.get::<_, i64>(8)?.to_string()),
        ]);
        Ok((seat_name, body))
    })?;
    for row in rows {
        copies.push(row?);
    }
    // Stable: the order of the list the sender gave, then the rest by name.
    copies.sort_by_key(|(name, _)| rank.iter().position(|n| n == name).unwrap_or(usize::MAX));
    let mut fields = vec![
        ("post_id", json::quote(&id)),
        ("from", json::quote(&from)),
        ("created_at", json::quote(&created)),
        ("position", json::quote(&seq.to_string())),
        ("subject", optional(&subject)),
        ("conversation_id", optional(&conversation)),
        ("in_reply_to", optional(&parent)),
    ];
    if bodies {
        fields.push(("body", json::quote(&body)));
    }
    fields.push(("body_bytes", body.len().to_string()));
    fields.push(("attachment_digest", "null".into()));
    fields.push((
        "recipients",
        format!(
            "[{}]",
            copies
                .into_iter()
                .map(|(_, b)| b)
                .collect::<Vec<_>>()
                .join(",")
        ),
    ));
    Ok(json::in_order(&fields))
}

/// The highest position this store holds.
pub fn newest(c: &Connection) -> rusqlite::Result<i64> {
    c.query_row("SELECT coalesce(max(seq),0) FROM messages", [], |r| {
        r.get(0)
    })
}

/// One page: the items after the cursor, and `next` when one more item follows.
pub fn page(c: &Connection, seat: &str, q: &Query) -> rusqlite::Result<String> {
    // One read transaction, so that the lookahead and the items see the same store.
    let tx = c.unchecked_transaction()?;
    let mut query = tx.prepare(
        "SELECT m.seq FROM messages m WHERE (m.sender=?1 OR EXISTS(SELECT 1 FROM deliveries d WHERE d.seq=m.seq AND d.seat=?1)) AND m.seq>?2 ORDER BY m.seq LIMIT ?3",
    )?;
    let seqs: Vec<i64> = query
        .query_map(rusqlite::params![seat, q.after, q.limit as i64 + 1], |r| {
            r.get(0)
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut items: Vec<String> = Vec::new();
    let mut weight = 0;
    let mut last = None;
    let mut more = seqs.len() > q.limit;
    for &seq in seqs.iter().take(q.limit) {
        let next = item(&tx, seat, seq, q.bodies)?;
        // The first item always goes in, so that a page is never empty while mail remains.
        if !items.is_empty() && weight + next.len() > PAGE_BYTES {
            more = true;
            break;
        }
        weight += next.len();
        items.push(next);
        last = Some(seq);
    }
    let next = match (more, last) {
        (true, Some(position)) => json::quote(&position.to_string()),
        _ => "null".into(),
    };
    Ok(json::in_order(&[
        ("items", format!("[{}]", items.join(","))),
        ("next", next),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(s: &[(&str, &str)]) -> Vec<(String, String)> {
        s.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn queries() {
        let q = Query::parse(
            &pairs(&[("after", "12"), ("bodies", "0"), ("limit", "5")]),
            40,
        )
        .ok()
        .unwrap();
        assert_eq!((q.after, q.bodies, q.limit), (12, false, 5));
        let q = Query::parse(&[], 40).ok().unwrap();
        assert_eq!((q.after, q.bodies, q.limit), (0, true, 200));
        for (bad, cursor) in [
            (pairs(&[("after", "x y")]), true),
            (pairs(&[("after", "0")]), true),
            (pairs(&[("after", "012")]), true),
            (pairs(&[("after", "41")]), true),
            (pairs(&[("limit", "0")]), false),
            (pairs(&[("limit", "201")]), false),
            (pairs(&[("limit", "1.5")]), false),
            (pairs(&[("bodies", "2")]), false),
            (pairs(&[("what", "1")]), false),
            (pairs(&[("limit", "1"), ("limit", "2")]), false),
        ] {
            match Query::parse(&bad, 40) {
                Err(Refused::Cursor) => assert!(cursor, "{bad:?}"),
                Err(Refused::Fields) => assert!(!cursor, "{bad:?}"),
                Ok(_) => panic!("accepted {bad:?}"),
            }
        }
    }

    #[test]
    fn times() {
        assert_eq!(stamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(stamp(1_796_520_845_678), "2026-12-06T01:34:05.678Z");
        assert_eq!(stamp(1_796_520_845_670), "2026-12-06T01:34:05.67Z");
        assert_eq!(
            moment(
                "{\"log_acked_at\":\"2026-01-01T00:00:00.123456789Z\"}",
                "log_acked_at",
                5
            ),
            "\"2026-01-01T00:00:00.123456789Z\""
        );
        assert_eq!(moment("{}", "log_acked_at", 0), "null");
    }
}
