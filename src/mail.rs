use super::*;
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Send {
    #[serde(default)]
    revision: Option<i64>,
    #[serde(default, rename = "consultAbout")]
    consult: Option<String>,
    #[serde(default)]
    to: String,
    #[serde(default)]
    recipients: Vec<String>,
    subject: String,
    body: String,
    key: String,
    #[serde(default)]
    reply_to: String,
    #[serde(default)]
    intent: String,
    #[serde(default)]
    due: i64,
    #[serde(default)]
    endpoint: String,
    #[serde(default)]
    file_name: String,
    #[serde(default)]
    file_data: Option<String>,
}
pub fn replay(c: &Connection, scope: &str, k: &str, v: &V) -> Result<Option<V>> {
    let saved: Option<(String, String)> = c
        .query_row(
            "SELECT id,digest FROM mail_rows WHERE scope=? AND k=?",
            [scope, k],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((id, d)) = saved {
        if d != hash(&v.to_string()) {
            return Err(CONFLICT);
        }
        return Ok(Some(json!({"id":id})));
    }
    Ok(None)
}
pub fn content(subject: &str, body: &str) -> Result<()> {
    if subject.trim().is_empty()
        || subject.chars().count() > 240
        || subject.chars().any(char::is_control)
        || body.trim().is_empty()
        || body.chars().count() > 48000
        || body.contains('\0')
    {
        return Err(BAD);
    }
    Ok(())
}
fn send(c: &Connection, a: &str, v: &V) -> Result<V> {
    let mut s: Send = serde_json::from_value(v.clone()).map_err(|_| BAD)?;
    s.subject = s.subject.trim().into();
    s.body = s.body.trim().into();
    content(&s.subject, &s.body)?;
    if s.key.is_empty() || s.key.len() > 128 {
        return Err(BAD);
    }
    let mut targets = if s.recipients.is_empty() {
        vec![s.to.clone()]
    } else {
        s.recipients.clone()
    };
    for t in &mut targets {
        if let Some(real) = c
            .query_row("SELECT box FROM addresses WHERE address=?", [&*t], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
        {
            *t = real
        }
    }
    if targets
        .iter()
        .collect::<std::collections::HashSet<_>>()
        .len()
        != targets.len()
    {
        return Err(BAD);
    }
    let mut transport = if let Some(raw) = &s.file_data {
        fingerprint::file(&s.file_name, raw)?
    } else {
        vec![]
    };
    if !s.endpoint.is_empty() || s.consult.is_some() || s.revision.is_some() {
        transport
            .extend(serde_json::to_vec(&(&s.endpoint, &s.consult, s.revision)).map_err(|_| BAD)?);
    }
    let dg = fingerprint::digest(
        a,
        "",
        &s.reply_to,
        &s.subject,
        if s.intent == "urgent" { 0 } else { 1 },
        &targets,
        s.body.as_bytes(),
        false,
        if s.intent == "fyi" { "" } else { &s.intent },
        s.due,
        &transport,
    );
    let key = format!("console/{a}/{}", s.key);
    if let Some((mid, prev)) = c
        .query_row(
            "SELECT message_id,digest FROM operations WHERE op_key=?",
            [&key],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)),
        )
        .optional()?
    {
        if prev != dg {
            return Err(CONFLICT);
        }
        return Ok(json!({"id":mid}));
    }
    if let Some(about) = &s.consult {
        c.query_row("SELECT 1 FROM mail_rows JOIN recipients USING(seq) WHERE id=? AND dst=? AND endpoint IS NOT NULL",[about,a],|_|Ok(()))?;
    }
    if s.intent.is_empty() {
        s.intent = "fyi".into()
    }
    if !matches!(s.intent.as_str(), "fyi" | "urgent" | "request")
        || s.due < 0
        || s.due > 253402300799999
        || (s.intent == "fyi" && s.due != 0)
    {
        return Err(BAD);
    }
    if s.intent != "fyi" {
        if s.due == 0 {
            s.due = now() + if s.intent == "urgent" { 120000 } else { 900000 }
        } else if s.due <= now() {
            return Err(BAD);
        }
    }
    let id = id();
    let mut root = id.clone();
    let mut dst = s.to;
    let mut ep = s.endpoint;
    if !s.reply_to.is_empty() {
        let (sender,thread,binding,peer):(String,String,Option<String>,Option<String>)=c.query_row("SELECT src,root,endpoint,peer FROM mail_rows JOIN recipients USING(seq) WHERE id=? AND dst=?",[&s.reply_to,a],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
        if !ep.is_empty() || (!dst.is_empty() && dst != sender && Some(&dst) != peer.as_ref()) {
            return Err(if binding.is_some() { DENY } else { BAD });
        }
        persist::guard(c, a, &s.reply_to, v)?;
        dst = peer.unwrap_or(sender);
        root = thread;
        ep = binding.unwrap_or_default();
        c.execute("UPDATE recipients SET replied=coalesce(nullif(replied,0),?),state=CASE WHEN state='fyi' THEN 'fyi' ELSE 'resolved' END,due=0 WHERE seq=(SELECT seq FROM mail_rows WHERE id=?) AND dst=?",params![now(),s.reply_to,a])?;
    }
    if ep.is_empty() && s.reply_to.is_empty() && dst.contains('@') {
        ep=c.query_row("SELECT min(id) FROM endpoints WHERE kind='email' AND seat=? AND enabled=1 AND secret IS NOT NULL HAVING count(*)=1",[a],|r|r.get(0)).optional()?.ok_or(Error(409,"select exactly one enabled email address"))?;
    }
    let external = !ep.is_empty();
    if !s.recipients.is_empty() {
        if !dst.is_empty() || external || !s.reply_to.is_empty() || s.recipients.len() > 64 {
            return Err(BAD);
        }
    } else if external {
        let kind: String = c.query_row(
            "SELECT kind FROM endpoints WHERE id=? AND seat=? AND enabled=1 AND secret IS NOT NULL",
            [&ep, a],
            |r| r.get(0),
        )?;
        if s.intent != "fyi" || !channels::valid(&kind, &dst, false) {
            return Err(BAD);
        }
        s.recipients.push(format!("external:{dst}"))
    } else {
        s.recipients.push(dst.clone())
    }
    if (external
        && (s.consult.is_some()
            || c.query_row(
                "SELECT EXISTS(SELECT 1 FROM thread_consultations WHERE internal_root=?)",
                [&root],
                |r| r.get::<_, bool>(0),
            )?))
        || (s.consult.is_some() && !s.reply_to.is_empty())
    {
        return Err(DENY);
    }
    let binding = external.then_some(&ep);
    let file = if let Some(encoded) = s.file_data {
        if !external || !email::safe_name(&s.file_name) {
            return Err(BAD);
        }
        c.query_row(
            "SELECT 1 FROM endpoints WHERE id=? AND kind='email'",
            [&ep],
            |_| Ok(()),
        )?;
        use base64::{Engine, engine::general_purpose::STANDARD};
        let bytes = STANDARD.decode(encoded).map_err(|_| BAD)?;
        if bytes.len() > 96 * 1024 {
            return Err(BAD);
        }
        Some(bytes)
    } else {
        if !s.file_name.is_empty() {
            return Err(BAD);
        }
        None
    };
    let seq = persist::letter(c, &id, a, &s.reply_to, &s.subject, &s.body, &s.intent)?;
    c.execute(
        "INSERT INTO operations VALUES(?,?,?,?)",
        params![key, dg, id, now()],
    )?;
    c.execute(
        "INSERT INTO route_meta(id,intent,endpoint,peer) VALUES(?,?,?,?)",
        params![id, s.intent, binding, external.then_some(&dst)],
    )?;
    if let Some(about) = s.consult {
        c.execute(
            "INSERT INTO thread_consultations VALUES(?,?,?)",
            [&id, &about, a],
        )?;
    }
    for mut to in s.recipients {
        if !external {
            to = c.query_row("SELECT seat FROM aliases WHERE address=?", [&to], |r| {
                r.get(0)
            })?;
            if !c.query_row(
                "SELECT EXISTS(SELECT 1 FROM mail_seats WHERE name=? AND secret IS NOT NULL)",
                [&to],
                |r| r.get::<_, bool>(0),
            )? {
                return Err(Error(410, "recipient inactive"));
            }
        }
        persist::deliver(c, seq, &id, &to, &s.intent, s.due)?;
    }
    if external {
        c.execute("INSERT INTO queue(id,endpoint) VALUES(?,?)", [&id, &ep])?;
    }
    if let Some(mut data) = file {
        if data.len() > blob::LIMIT {
            blob::attach(c, &id, "attachment", &data)?;
            data.clear()
        }
        c.execute(
            "INSERT INTO email_files VALUES(?,?,?)",
            params![id, s.file_name, data],
        )?;
    }
    Ok(json!({"id":id}))
}
fn action(c: &Connection, a: &str, v: &V) -> Result<V> {
    let id = field(v, "id")?;
    persist::guard(c, a, id, v)?;
    let next = match field(v, "action")? {
        "accept" => "accepted",
        "defer" => "deferred",
        "resolve" => "resolved",
        "decline" => "declined",
        _ => return Err(BAD),
    };
    let mut until = v["until"].as_i64().unwrap_or(0);
    let (prev, due): (String, i64) = c.query_row(
        "SELECT state,due FROM recipients JOIN mail_rows USING(seq) WHERE id=? AND dst=?",
        [id, a],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if prev == next && (due == until || next == "accepted" && until == 0) {
        return Ok(json!({"state":next,"due":due}));
    }
    if !matches!(prev.as_str(), "pending" | "accepted" | "deferred") {
        return Err(CONFLICT);
    }
    if next == "accepted" && until == 0 {
        until = now() + 3600000
    }
    if if matches!(next, "accepted" | "deferred") {
        until <= now()
    } else {
        until != 0
    } {
        return Err(BAD);
    }
    c.execute("UPDATE recipients SET state=?,due=? WHERE dst=? AND seq=(SELECT seq FROM mail_rows WHERE id=?)",params![next,until,a,id])?;
    audit(c, a, next, id)?;
    Ok(json!({"state":next,"due":until}))
}
fn hit_sql(visible: &str, limit: usize) -> String {
    format!(
        include_str!("search_hits.sql"),
        visible = visible,
        limit = limit
    )
}

// Numeric cursors remain reusable after restart. Probe the indexed newer
// members of a candidate root once per slice to suppress earlier pages.
fn search_heads(
    c: &Connection,
    seat: &str,
    sent: bool,
    term: &str,
    before: i64,
    after: i64,
) -> Result<(Vec<i64>, Option<i64>)> {
    const CAP: usize = 8192;
    const MAX: usize = CAP * 5;

    let mut latest =
        c.prepare("SELECT latest FROM thread_heads WHERE box=? AND folder=? AND root=?")?;
    let visible = if sent {
        "EXISTS(SELECT 1 FROM messages WHERE seq=h.seq AND sender=?2)"
    } else {
        "EXISTS(SELECT 1 FROM deliveries WHERE seq=h.seq AND seat=?2)"
    };
    // Seek to the seat's actual endpoints using the (seat,seq) or (sender,seq)
    // index. Expand each prefix once per FTS arm even for a sparse mailbox.
    let scope = if sent {
        "messages WHERE sender=?1"
    } else {
        "deliveries WHERE seat=?1"
    };
    let edge = |order: &str| -> Result<Option<i64>> {
        Ok(c.query_row(
            &format!("SELECT seq FROM {scope} AND seq>?2 AND seq<?3 ORDER BY seq {order} LIMIT 1"),
            params![seat, after, before],
            |r| r.get(0),
        )
        .optional()?)
    };
    let Some(high) = edge("DESC")? else {
        return Ok((Vec::new(), None));
    };
    let Some(low) = edge("ASC")? else {
        return Ok((Vec::new(), None));
    };
    // Limit the ordered merge before testing authorization. Gaps without
    // matches consume no candidates, even across millions of sequence IDs.
    let sql = hit_sql(visible, MAX);
    let mut stmt = c.prepare(&sql)?;
    let mut hits = stmt.query(params![term, seat, low, high])?;
    let mut newer=c.prepare(&format!("SELECT EXISTS(SELECT 1 FROM thread_members h WHERE root=?3 AND h.seq>=?4 AND {visible} AND (EXISTS(SELECT 1 FROM inbox_search WHERE rowid=h.seq AND inbox_search MATCH ?1) OR EXISTS(SELECT 1 FROM overflow_search WHERE rowid=h.seq AND overflow_search MATCH ?1)))"))?;
    let mut seen = std::collections::HashSet::new();
    let mut selected = Vec::new();
    let mut examined = 0;
    let mut last_raw = high;
    let mut last_visible = None;
    let mut accepted = 0;
    while let Some(hit) = hits.next()? {
        examined += 1;
        let seq: i64 = hit.get(0)?;
        // The pinned SQLite plan streams the ordered co-routine. An outer
        // ORDER BY forces a blocking sort on older builds. Fail closed on
        // observed reordering rather than issuing an unsafe continuation.
        if seq > last_raw || seq < low {
            return Err(Error(500, "unexpected search index order"));
        }
        last_raw = seq;
        // Both indexes can match one message. Charge both candidates but
        // count that sequence only once toward the visible slice.
        if last_visible == Some(seq) {
            continue;
        }
        let Some(root) = hit.get::<_, Option<String>>(1)? else {
            continue;
        };
        if accepted == CAP {
            if !selected.is_empty() {
                return Ok((selected, last_visible));
            }
            // A whole slice may consist of threads emitted on prior pages.
            accepted = 0;
        }
        accepted += 1;
        last_visible = Some(seq);
        if !seen.insert(root.clone()) {
            continue;
        }
        let needs_probe = before != i64::MAX
            && latest
                .query_row(
                    params![seat, if sent { "sent" } else { "inbox" }, root],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?
                .is_none_or(|head| head >= before);
        if !needs_probe
            || !newer.query_row(params![term, seat, root, before], |r| r.get::<_, bool>(0))?
        {
            selected.push(seq);
            if selected.len() == 41 {
                // The normal page cursor must retain the unreturned 41st head.
                return Ok((selected, None));
            }
        }
    }
    if examined == MAX && last_raw > low {
        // Publish only complete 4,096-ID blocks relative to this seat's high
        // endpoint. Replay the unfinished tail. Do not expose the raw stopping point.
        // With two arms, MAX rows cover at least 20,480 distinct positions.
        const BLOCK: i128 = 4096;
        let tail = (i128::from(high) - i128::from(last_raw) + 1) % BLOCK;
        let floor = last_raw + tail as i64;
        selected.retain(|&seq| seq >= floor);
        return Ok((selected, Some(floor)));
    }
    Ok((selected, None))
}
pub fn handle(c: &Connection, a: &str, op: &str, q: &Args, v: &V, write: bool) -> Result<V> {
    if write {
        return match op {
            "send" => send(c, a, v),
            "request" => action(c, a, v),
            _ => Err(BAD),
        };
    }
    let num = |key: &str, d: i64| -> Result<i64> {
        q.get(key)
            .filter(|x| !x.is_empty())
            .map(|s| s.parse().map_err(|_| BAD))
            .unwrap_or(Ok(d))
    };
    let (route, arg) = op.split_once('/').unwrap_or((op, ""));
    match route {
        "whoami" => {
            let mut r = rows(
                c,
                "SELECT coalesce((SELECT address FROM addresses WHERE box=s.name AND current=1),s.name) name,id mailbox_id,s.name original_address FROM mail_seats s WHERE s.name=?",
                [a],
            )?
            .remove(0);
            r["endpoints"] = json!(rows(
                c,
                "SELECT id,kind,address,enabled FROM endpoints WHERE seat=? AND secret IS NOT NULL",
                [a]
            )?);
            let emails: Vec<_> = r["endpoints"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|ep| ep["kind"] == "email")
                .cloned()
                .collect();
            if emails.len() == 1 {
                r["email_address"] = emails[0]["address"].clone();
                r["external_send_enabled"] = json!(emails[0]["enabled"] == 1)
            }
            if r["endpoints"].as_array().is_some_and(Vec::is_empty) {
                r.as_object_mut().unwrap().remove("endpoints");
            }
            return Ok(r);
        }
        "email-original" => {
            use base64::{Engine, engine::general_purpose::STANDARD};
            let raw:Vec<u8>=c.query_row("SELECT raw FROM email_original JOIN mail_rows USING(id) JOIN recipients USING(seq) WHERE id=? AND dst=?",[arg,a],|r|r.get(0))?;
            return Ok(
                json!({"content_type":"message/rfc822","base64":STANDARD.encode(blob::bytes(c,arg,"wire",raw)?)}),
            );
        }
        "notice" => {
            let after = num("after", 0)?;
            if after < 0 {
                return Err(BAD);
            }
            return Ok(rows(c,"SELECT coalesce((SELECT max(seq) FROM recipients WHERE dst=?1),0) cursor,(SELECT count(*) FROM (SELECT seq FROM recipients WHERE dst=?1 AND seq>?2 LIMIT 101)) count",params![a,after])?.remove(0));
        }
        "watch" => {
            let after = num("after", 0)?;
            if after < 0 {
                return Err(BAD);
            }
            let cursor: i64 = c.query_row(
                "SELECT coalesce(max(seq),0) FROM recipients WHERE dst=?",
                [a],
                |r| r.get(0),
            )?;
            return Ok(json!({"cursor":cursor,"after":after,"name":a}));
        }
        "mail-counts" => {
            if !c.query_row(
                "SELECT EXISTS(SELECT 1 FROM count_readers WHERE box=?)",
                [a],
                |r| r.get::<_, bool>(0),
            )? {
                return Err(DENY);
            }
            let mailboxes=rows(c,"SELECT s.name,count(CASE WHEN r.opened=0 AND r.replied=0 THEN 1 END) unread,
            count(CASE WHEN r.state IN ('pending','accepted','deferred') THEN 1 END) pending,
            min(CASE WHEN r.state IN ('pending','accepted','deferred') THEN l.at END) oldest_pending_at
            FROM mail_seats s LEFT JOIN recipients r ON r.dst=s.name LEFT JOIN mail_rows l ON l.seq=r.seq
            WHERE s.secret IS NOT NULL AND s.name!='operator' GROUP BY s.name ORDER BY s.name",[])?;
            let at: String =
                c.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ','now')", [], |r| {
                    r.get(0)
                })?;
            return Ok(json!({"at":at,"mailboxes":mailboxes}));
        }
        "directory" => {
            return Ok(json!(rows(
                c,
                "SELECT name,id FROM mail_seats WHERE secret IS NOT NULL ORDER BY name",
                []
            )?));
        }
        "message" => {
            c.execute("UPDATE recipients SET opened=? WHERE seq=(SELECT seq FROM mail_rows WHERE id=?) AND dst=? AND opened=0",params![now(),arg,a])?;
        }
        "receipt" | "peek" | "inbox" | "threads" | "alerts" | "export" => {}
        _ => return Err(Error(404, "unknown operation")),
    }
    let sent = match q.get("folder").map(String::as_str) {
        Some("sent") => true,
        None | Some("inbox") => false,
        _ => return Err(BAD),
    };
    let single = matches!(route, "message" | "peek" | "receipt");
    let filter = match route {
        "alerts" => "r.dst=?1 AND r.state IN ('pending','accepted','deferred')",
        "export" => "1",
        "threads" if !arg.is_empty() => "m.root=?3",
        _ if single => "m.id=?3",
        _ if sent => "m.src=?1",
        _ => "r.dst=?1",
    };
    let full = route == "message"
        || route == "peek"
        || (route == "export" && q.get("bodies").is_some_and(|s| s == "1"));
    let term = q.get("q").map(String::as_str).unwrap_or("").trim();
    if term.len() > 512 {
        return Err(BAD);
    }
    let search = term
        .split_whitespace()
        .map(|w| format!("\"{}\"*", w.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" AND ");
    let shared = if matches!(route, "peek" | "message") {
        " OR EXISTS(SELECT 1 FROM message_readers WHERE seat=?1 AND id=m.id)"
    } else {
        ""
    };
    // Desk queues surface each matching message, even if a later reply heads the thread.
    let view = if route == "threads" && arg.is_empty() {
        q.get("view").map(String::as_str).unwrap_or("")
    } else {
        ""
    };
    let scope = match view {
        "" => "",
        "requests" if !sent => " AND r.state IN ('pending','accepted','deferred')",
        "external" => {
            " AND (m.endpoint IS NOT NULL OR m.src LIKE 'external:%' OR r.dst LIKE 'external:%')"
        }
        "system" if !sent => " AND EXISTS(SELECT 1 FROM system_notices sn WHERE sn.id=m.id)",
        _ => return Err(BAD),
    };
    let by_id = route == "threads" && Uuid::parse_str(term).is_ok();
    let heads = route == "threads" && arg.is_empty() && search.is_empty() && view.is_empty();
    let grouped_search =
        !heads && route == "threads" && arg.is_empty() && view.is_empty() && !by_id;
    let mut resume = None;
    let indexed = if by_id {
        "m.id=lower(?5)".into()
    } else if grouped_search {
        let (seqs, partial) = search_heads(
            c,
            a,
            sent,
            &search,
            num("before", i64::MAX)?,
            num("after", 0)?,
        )?;
        resume = partial;
        let ids = seqs
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        format!("m.seq IN ({ids}) AND length(?5)>0")
    } else if !view.is_empty() {
        let folder = if sent { "sent" } else { "inbox" };
        // view has been exhaustively matched above. Only constants enter SQL.
        let matches = if search.is_empty() {
            "length(?5)=0"
        } else {
            "(EXISTS(SELECT 1 FROM inbox_search WHERE rowid=f.seq AND inbox_search MATCH ?5) OR EXISTS(SELECT 1 FROM overflow_search WHERE rowid=f.seq AND overflow_search MATCH ?5))"
        };
        format!(
            "m.seq IN (SELECT f.seq FROM triage f WHERE f.seat=?1 AND f.folder='{folder}' AND f.kind='{view}' AND f.seq<?2 AND f.seq>?4 AND {matches} ORDER BY f.seq DESC LIMIT 41)"
        )
    } else if heads {
        let folder = if sent { "sent" } else { "inbox" };
        format!(
            "m.seq IN (SELECT latest FROM thread_heads WHERE box=?1 AND folder='{folder}' AND latest<?2 AND latest>?4 ORDER BY latest DESC LIMIT 41) AND length(?5)=0"
        )
    } else if !search.is_empty() {
        "m.seq IN(SELECT rowid FROM inbox_search WHERE inbox_search MATCH ?5 UNION ALL SELECT rowid FROM overflow_search WHERE overflow_search MATCH ?5)".into()
    } else {
        "length(?5)=0".into()
    };
    let window = if let Some(scale) = q.get("zoom") {
        if arg.is_empty() || route != "threads" || !search.is_empty() {
            return Err(BAD);
        }
        let start = num("start", -1)?;
        if !(0..253399000000000).contains(&start) {
            return Err(BAD);
        }
        let end = match scale.as_str() {
            "hour" => start + 3600000,
            "band" => start + 21600000,
            "day" => start + 86400000,
            "month" => start + 2592000000,
            "week" | "calendar-month" => {
                let next: i64 = c.query_row(
                    "SELECT unixepoch(?/1000,'unixepoch','start of month','+1 month')*1000",
                    [start],
                    |r| r.get(0),
                )?;
                if scale == "week" {
                    next.min(start + (7 - (start / 86400000 + 3) % 7) * 86400000)
                } else {
                    next
                }
            }
            _ => return Err(BAD),
        };
        format!(
            " AND m.seq IN (SELECT seq FROM messages WHERE created_at>={start} AND created_at<{end})"
        )
    } else {
        String::new()
    };
    let sql = format!(
        "WITH visible AS (SELECT m.seq,CAST(m.seq AS TEXT) position,m.id,m.src,group_concat(r.dst,', ') dst,m.root thread,m.parent replyTo,m.subject,m.at,m.intent,m.endpoint,e.address,coalesce(e.kind,CASE WHEN m.src LIKE 'external:%' OR r.dst LIKE '%@%' THEN 'email' ELSE 'internal' END) channel,CASE WHEN m.src LIKE 'external:%' THEN 'external' ELSE 'internal' END trust,r.opened,r.replied,r.state,r.due,o.status delivery,{} body FROM mail_rows m JOIN recipients r USING(seq) LEFT JOIN endpoints e ON e.id=m.endpoint LEFT JOIN queue o ON o.id=m.id WHERE (m.src=?1 OR r.dst=?1{shared}) AND m.seq<?2 AND ({filter}) AND (?3 IS NOT NULL) AND m.seq>?4 AND ({indexed}){scope}{window} GROUP BY m.seq) SELECT * FROM visible ORDER BY seq {} LIMIT 41",
        if full { "m.body" } else { "NULL" },
        if route == "export" { "ASC" } else { "DESC" }
    );
    let mut list = rows(
        c,
        &sql,
        params![
            a,
            num("before", i64::MAX)?,
            arg,
            num("after", 0)?,
            if by_id { term } else { &search }
        ],
    )?;
    if full {
        for row in &mut list {
            blob::hydrate(c, row)?
        }
    }
    if single {
        let mut row = list.pop().ok_or(Error(404, "not found"))?;
        if route == "receipt" {
            row["recipient"] = row["dst"].clone();
            row["recipients"] = json!(rows(
                c,
                "SELECT dst recipient,opened,replied,state,due FROM recipients JOIN mail_rows USING(seq) WHERE id=?1 AND (src=?2 OR dst=?2)",
                [arg, a]
            )?)
        }
        if row["src"] == a {
            let receipts = rows(
                c,
                "SELECT dst recipient,opened,replied,state,due FROM recipients JOIN mail_rows USING(seq) WHERE id=? ORDER BY dst",
                [arg],
            )?;
            if receipts.len() > 1 {
                row["audience"] =
                    json!(receipts.iter().map(|r| &r["recipient"]).collect::<Vec<_>>());
                row["receipts"] = json!(receipts);
            }
        }
        return Ok(row);
    }
    let next = if list.len() > 40 {
        list.pop();
        json!(list[39]["seq"].to_string())
    } else {
        V::Null
    };
    if route == "threads" {
        if arg.is_empty() {
            for row in &mut list {
                let n: i64 = c.query_row(
                    "SELECT coalesce(sum(n),0) FROM thread_heads WHERE box=? AND root=?",
                    params![a, row["thread"].as_str()],
                    |r| r.get(0),
                )?;
                row["conversation"] = json!(n > 1 && view.is_empty() && !by_id);
                row["count"] = json!(n);
            }
        } else {
            let mut meta=rows(c,"SELECT (SELECT subject FROM thread_members t JOIN messages m USING(seq) WHERE t.root=?1 AND (sender=?2 OR EXISTS(SELECT 1 FROM deliveries d WHERE d.seq=t.seq AND d.seat=?2)) ORDER BY t.seq LIMIT 1) title,coalesce(max(CASE WHEN folder='inbox' THEN n END),0) inbox_count,coalesce(max(CASE WHEN folder='sent' THEN n END),0) sent_count FROM thread_heads WHERE root=?1 AND box=?2",[arg,a])?.pop().ok_or(BAD)?;
            meta["rows"] = json!(list);
            meta["next"] = next;
            return Ok(meta);
        }
    }
    if let Some(seq) = resume {
        return Ok(
            json!({"rows":list,"next":seq.to_string(),"scanIncomplete":true,"resumeScanBeforeSeq":seq.to_string()}),
        );
    }
    if grouped_search {
        return Ok(
            json!({"rows":list,"next":next,"scanIncomplete":false,"resumeScanBeforeSeq":null}),
        );
    }
    Ok(json!({"rows":list,"next":next}))
}

#[test]
fn grouped_search_resumes_without_duplicate_threads() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch(
        "CREATE TABLE messages(seq INTEGER PRIMARY KEY,sender TEXT); CREATE TABLE thread_heads(box TEXT,folder TEXT,root TEXT,latest INTEGER);
 CREATE TABLE thread_members(seq INTEGER PRIMARY KEY,root TEXT); CREATE INDEX thread_order ON thread_members(root,seq);
 CREATE VIRTUAL TABLE inbox_search USING fts5(body);
 CREATE VIRTUAL TABLE overflow_search USING fts5(body);
 WITH RECURSIVE n(i) AS(VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<8200)
 INSERT INTO messages SELECT i,'alpha' FROM n;
 INSERT INTO thread_members SELECT seq,CASE WHEN seq=2 THEN 'other' ELSE 'one' END FROM messages;
 INSERT INTO inbox_search(rowid,body) SELECT seq,'commonhit' FROM messages WHERE seq<=5000;",
    )
    .unwrap();
    c.execute_batch(
        "CREATE TABLE deliveries(seat TEXT,seq INTEGER,PRIMARY KEY(seat,seq));
        INSERT INTO deliveries SELECT 'beta',seq FROM messages WHERE seq<=512;
        INSERT INTO deliveries VALUES('other',5000);",
    )
    .unwrap();
    let query = hit_sql(
        "EXISTS(SELECT 1 FROM deliveries WHERE seq=h.seq AND seat=?2)",
        40960,
    );
    let plan = c
        .prepare(&format!("EXPLAIN QUERY PLAN {query}"))
        .unwrap()
        .query_map(params!["comm*", "beta", 1, 513], |r| r.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
        .join("\n");
    assert!(
        plan.contains("MERGE (UNION ALL)") && !plan.contains("TEMP B-TREE"),
        "{plan}"
    );
    for n in [512, 513] {
        if n == 513 {
            c.execute_batch("INSERT INTO deliveries VALUES('beta',513)")
                .unwrap();
        }
        assert_eq!(
            search_heads(&c, "beta", false, "comm*", i64::MAX, 0).unwrap(),
            (vec![n, 2], None)
        );
        assert_eq!(
            search_heads(&c, "beta", false, "comm*", n, 2).unwrap(),
            (vec![], None)
        );
    }
    let heads = |seat, before| search_heads(&c, seat, true, "commonhit", before, 0);
    assert_eq!(heads("alpha", 5001).unwrap().0, vec![5000, 2]);
    assert_eq!(heads("alpha", 5000).unwrap().0, vec![2]);
    assert!(heads("beta", 5001).unwrap().0.is_empty());
    c.execute_batch("INSERT INTO overflow_search(rowid,body) SELECT seq,'commonhit' FROM messages WHERE seq>5000;").unwrap();
    assert_eq!(heads("alpha", i64::MAX).unwrap(), (vec![8200], Some(9)));
    assert_eq!(heads("alpha", 9).unwrap(), (vec![2], None));
    c.execute_batch("WITH RECURSIVE n(i) AS(VALUES(8201) UNION ALL SELECT i+1 FROM n WHERE i<17001)
 INSERT INTO messages SELECT i,'alpha' FROM n;
 INSERT INTO thread_members SELECT seq,CASE WHEN seq=17001 THEN 'other' ELSE 'one' END FROM messages WHERE seq>8200;
 INSERT INTO overflow_search(rowid,body) SELECT seq,'commonhit' FROM messages WHERE seq BETWEEN 8201 AND 17000;
 INSERT INTO thread_heads VALUES('alpha','sent','one',17000),('alpha','sent','other',17001);").unwrap();
    assert_eq!(heads("alpha", 9000).unwrap(), (vec![2], None));
    // Both indexes may match the same rejected message. The newest
    // visible row bounds the scan but does not itself match.
    c.execute_batch(
        "UPDATE inbox_search SET body='sparsehit' WHERE rowid=2;
        INSERT INTO deliveries VALUES('sparse',2),('sparse',50000);
        INSERT INTO messages VALUES(50000,'unrelated');
        INSERT INTO thread_members VALUES(50000,'anchor');
        WITH RECURSIVE n(i) AS (SELECT 29521 UNION ALL SELECT i+1 FROM n WHERE i<49999)
        INSERT INTO inbox_search(rowid,body) SELECT i,'sparsehit' FROM n;
        INSERT INTO overflow_search(rowid,body)
        SELECT rowid,body FROM inbox_search WHERE rowid>=29521;",
    )
    .unwrap();
    let sparse = |before| search_heads(&c, "sparse", false, "sparsehit", before, 0).unwrap();
    // 40,958 rejected candidates still leave space for the oldest hit.
    assert_eq!(sparse(i64::MAX), (vec![2], None));
    c.execute_batch(
        "INSERT INTO inbox_search(rowid,body) VALUES(29520,'sparsehit');
        INSERT INTO overflow_search(rowid,body) VALUES(29520,'sparsehit');",
    )
    .unwrap();
    assert_eq!(sparse(i64::MAX), (vec![], Some(29521)));
    assert_eq!(sparse(29521), (vec![2], None));
    c.execute_batch(
        "INSERT INTO deliveries VALUES('sparse',29521);
        INSERT INTO thread_members VALUES(29521,'boundary');",
    )
    .unwrap();
    assert_eq!(sparse(i64::MAX), (vec![29521], Some(29521)));
}

#[test]
fn duplicate_on_slice_edge_keeps_the_next_thread() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE messages(seq INTEGER PRIMARY KEY,sender TEXT);
        CREATE TABLE thread_members(seq INTEGER PRIMARY KEY,root TEXT);
        CREATE INDEX thread_order ON thread_members(root,seq);
        CREATE TABLE thread_heads(box TEXT,folder TEXT,root TEXT,latest INTEGER);
        CREATE VIRTUAL TABLE inbox_search USING fts5(body);
        CREATE VIRTUAL TABLE overflow_search USING fts5(body);
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<8193)
        INSERT INTO messages SELECT i,'alpha' FROM n;
        INSERT INTO thread_members SELECT seq,CASE WHEN seq=1 THEN 'old' ELSE 'recent' END FROM messages;
        INSERT INTO inbox_search(rowid,body) SELECT seq,'test' FROM messages;
        INSERT INTO overflow_search(rowid,body) VALUES(2,'test');").unwrap();
    let page = |before| search_heads(&c, "alpha", true, "test", before, 0).unwrap();
    assert_eq!(page(i64::MAX), (vec![8193], Some(2)));
    assert_eq!(page(2), (vec![1], None));
    c.execute_batch("DELETE FROM overflow_search; INSERT INTO overflow_search(rowid,body) SELECT seq,'test' FROM messages;").unwrap();
    assert_eq!(page(i64::MAX), (vec![8193], Some(2)));
}

#[test]
fn rare_search_crosses_sparse_mailbox_and_keeps_page_lookahead() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch(
        "CREATE TABLE messages(seq INTEGER PRIMARY KEY,sender TEXT);
        CREATE TABLE thread_members(seq INTEGER PRIMARY KEY,root TEXT);
        CREATE INDEX thread_order ON thread_members(root,seq);
        CREATE TABLE thread_heads(box TEXT,folder TEXT,root TEXT,latest INTEGER);
        CREATE VIRTUAL TABLE inbox_search USING fts5(body);
        CREATE VIRTUAL TABLE overflow_search USING fts5(body);
        WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<500)
        INSERT INTO messages SELECT CASE WHEN i=1 THEN 5 ELSE i*4096 END,'legal' FROM n;
        INSERT INTO thread_members SELECT seq,CAST(seq AS TEXT) FROM messages;
        INSERT INTO inbox_search(rowid,body)
            SELECT seq,CASE WHEN seq=5 THEN 'indemnity' ELSE 'heartbeat' END FROM messages;",
    )
    .unwrap();
    let search = |term, before| search_heads(&c, "legal", true, term, before, 0).unwrap();
    assert_eq!(search("indemnity", i64::MAX), (vec![5], None));
    assert_eq!(search("absent", i64::MAX), (vec![], None));
    let (first, partial) = search("heartbeat", i64::MAX);
    assert_eq!((first.len(), partial), (41, None));
    let (second, _) = search("heartbeat", first[39]);
    assert_eq!(second[0], first[40]);
}

#[test]
fn search_streams_first_page_across_density_boundary() {
    use rusqlite::StatementStatus;
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch(
        "CREATE TABLE deliveries(seat TEXT,seq INTEGER,PRIMARY KEY(seat,seq));
         CREATE TABLE thread_members(seq INTEGER PRIMARY KEY,root TEXT);
         CREATE VIRTUAL TABLE inbox_search USING fts5(body);
         CREATE VIRTUAL TABLE overflow_search USING fts5(body);
         WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<12000)
         INSERT INTO thread_members SELECT i,i FROM n;
         INSERT INTO inbox_search(rowid,body) SELECT seq,'status' FROM thread_members WHERE seq%3!=0;
         INSERT INTO overflow_search(rowid,body) SELECT seq,'status' FROM thread_members WHERE seq%3=0;",
    )
    .unwrap();
    let query = hit_sql(
        "EXISTS(SELECT 1 FROM deliveries WHERE seq=h.seq AND seat=?2)",
        40960,
    );
    for spacing in [1, 23] {
        c.execute("DELETE FROM deliveries", []).unwrap();
        c.execute(
            "INSERT INTO deliveries SELECT 'a',seq FROM thread_members WHERE seq%?1=0",
            [spacing],
        )
        .unwrap();
        for count in [511, 512, 513] {
            let high = spacing * count;
            let mut stmt = c.prepare(&query).unwrap();
            let mut rows = stmt.query(params!["sta*", "a", spacing, high]).unwrap();
            let mut examined = 0;
            let mut found = 0;
            while found < 41 {
                let row = rows.next().unwrap().unwrap();
                let seq = row.get::<_, i32>(0).unwrap();
                assert_eq!(seq, high - examined);
                examined += 1;
                if let Some(root) = row.get::<_, Option<String>>(1).unwrap() {
                    assert_eq!(seq, high - spacing * found);
                    assert_eq!(root, seq.to_string());
                    found += 1;
                }
            }
            drop(rows);
            assert_eq!(examined, 40 * spacing + 1);
            assert_eq!(stmt.get_status(StatementStatus::Sort), 0);
            eprintln!(
                "SQLite {} spacing={spacing} count={count} candidates={examined} sorts=0 vm_steps={}",
                rusqlite::version(),
                stmt.get_status(StatementStatus::VmStep)
            );
        }
    }
}
