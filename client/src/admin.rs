//! `admin archive|unarchive`: hide or restore mailboxes with an OpenPassword delegation read from standard
//! input. A first call without a preview token changes nothing and returns each name's status; `--dry-run`
//! stops there, otherwise the preview token from that answer is sent to apply the same list.

use crate::{http::Http, json, text, Result};
use std::io::{Read, Write};

const USAGE: &str = "use admin archive|unarchive ORIGIN NAME... [--dry-run], with the OpenPassword delegation on standard input";

struct Reply {
    preview: String,
    count: i64,
    conflicts: i64,
    applied: bool,
    rows: Vec<[String; 3]>,
}

fn parse(b: &[u8]) -> Result<Reply> {
    let invalid = "invalid JSON response";
    let m = json::members(b).ok_or(invalid)?;
    let raw = |field: &str| {
        m.iter()
            .rev()
            .find(|(k, _)| json::names(k, field))
            .map(|(_, v)| *v)
    };
    // Absent or null is 0, as Go decodes it; anything that is not a whole number is refused.
    let number = |field: &str| -> std::result::Result<i64, &str> {
        match raw(field) {
            None => Ok(0),
            Some(v) if v == b"null" => Ok(0),
            Some(v) => std::str::from_utf8(v)
                .ok()
                .and_then(|v| v.parse::<i64>().ok())
                .ok_or(invalid),
        }
    };
    let mut rows = Vec::new();
    if let Some(list) = raw("rows") {
        if list != b"null" {
            for element in json::elements(list).ok_or(invalid)? {
                let fields = json::members(element).ok_or(invalid)?;
                let field = |name: &str| json::string_field(&fields, name).ok_or(invalid);
                rows.push([field("name")?, field("mailbox_id")?, field("status")?]);
            }
        }
    }
    Ok(Reply {
        preview: json::string_field(&m, "preview").ok_or(invalid)?,
        count: number("count")?,
        conflicts: number("conflicts")?,
        applied: raw("applied") == Some(&b"true"[..]),
        rows,
    })
}

pub fn run(http: &Http, a: &[&str], out: &mut impl Write) -> Result<()> {
    if a.len() < 3 || a[0] != "archive" && a[0] != "unarchive" || !text::valid_origin(a[1]) {
        return Err(USAGE.into());
    }
    let (action, origin) = (a[0], a[1]);
    let mut names = &a[2..];
    let mut dry = false;
    if names[names.len() - 1] == "--dry-run" {
        dry = true;
        names = &names[..names.len() - 1];
    }
    if names.is_empty() || names.iter().any(|n| n.is_empty() || n.starts_with('-')) {
        return Err(USAGE.into());
    }
    let mut raw = Vec::new();
    std::io::stdin().lock().take(8193).read_to_end(&mut raw)?;
    let delegation = String::from_utf8(raw)
        .map_err(|_| "invalid delegation on standard input")?
        .trim()
        .to_string();
    if delegation.is_empty()
        || delegation.len() > 8192
        || delegation.contains([' ', '\t', '\r', '\n'])
    {
        return Err("invalid delegation on standard input".into());
    }
    let listed: Vec<String> = names.iter().map(|n| json::quote(n)).collect();
    let list = format!("[{}]", listed.join(","));
    let preview = parse(&http.admin(
        origin,
        action,
        &delegation,
        json::object(&[("names", list.clone())]),
    )?)?;
    if preview.preview.is_empty() {
        return Err("the daemon's answer has no preview token".into());
    }
    for row in &preview.rows {
        writeln!(out, "{}\t{}\t{}", row[0], row[1], row[2])?;
    }
    if preview.conflicts > 0 {
        return Err(format!(
            "{} names cannot be changed; nothing was changed",
            preview.conflicts
        )
        .into());
    }
    if dry {
        writeln!(out, "dry run: {} would {action}", preview.count)?;
        return Ok(());
    }
    let done = parse(&http.admin(
        origin,
        action,
        &delegation,
        json::object(&[("names", list), ("preview", json::quote(&preview.preview))]),
    )?)?;
    if !done.applied {
        return Err("the daemon did not apply the change".into());
    }
    writeln!(out, "{action}d {}", done.count)?;
    Ok(())
}
