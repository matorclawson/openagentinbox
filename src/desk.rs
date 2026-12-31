use super::*;
fn tuples(c: &Connection, sql: &str, p: impl rusqlite::Params) -> Result<Vec<V>> {
    let mut stmt = c.prepare(sql)?;
    let count = stmt.column_count();
    let mut rs = stmt.query(p)?;
    let mut out = Vec::new();
    while let Some(r) = rs.next()? {
        let mut a = vec![];
        for i in 0..count {
            use rusqlite::types::ValueRef::*;
            a.push(match r.get_ref(i)? {
                Integer(n) => json!(n),
                Text(b) => json!(String::from_utf8_lossy(b)),
                Null => V::Null,
                _ => return Err(BAD),
            })
        }
        out.push(V::Array(a))
    }
    Ok(out)
}
fn canonical(c: &Connection, address: &str) -> Result<String> {
    Ok(
        c.query_row("SELECT seat FROM aliases WHERE address=?", [address], |r| {
            r.get(0)
        })?,
    )
}
fn live(c: &Connection, q: &Args) -> Result<V> {
    let cursor = if let Some(seat) = q.get("seat") {
        if !name(seat) {
            return Err(BAD);
        }
        let seq: i64 = c.query_row(
            "SELECT coalesce((SELECT seq FROM desk_versions WHERE seat=?),0)",
            [seat],
            |r| r.get(0),
        )?;
        format!("{seat}:{seq}")
    } else {
        c.query_row("SELECT revision FROM center_state", [], |r| {
            r.get::<_, i64>(0)
        })?
        .to_string()
    };
    if q.get("after") == Some(&cursor) {
        return Ok(json!({"cursor":cursor,"unchanged":true}));
    }
    let mut v = json!({"cursor":cursor,"now":now(),"peerLimit":8,"watching":{},"clients":[],"onboarding":[],"roster":[],"probes":[],"staleBatch":5000});
    for (key, sql) in [
        (
            "agents",
            "SELECT address,key IS NOT NULL,box FROM agents JOIN addresses ON name=box AND current=1 WHERE box NOT IN (SELECT name FROM archived) ORDER BY address",
        ),
        (
            "inboxes",
            "SELECT address,CASE WHEN box IN(SELECT name FROM archived) THEN 'archived' WHEN key IS NULL THEN 'inactive' ELSE 'active' END,(SELECT count(*) FROM deliveries d LEFT JOIN mail_receipts r ON r.seat=d.seat AND r.id=(SELECT id FROM messages WHERE seq=d.seq) WHERE d.seat=box AND r.opened IS NULL AND r.replied IS NULL),coalesce((SELECT max(created_at) FROM deliveries WHERE seat=box),0) FROM agents JOIN addresses ON name=box AND current=1 ORDER BY address",
        ),
        (
            "requests",
            "SELECT state,count(*) FROM mail_receipts WHERE state IN ('pending','accepted','deferred') GROUP BY state",
        ),
        (
            "listeners",
            "SELECT name,coalesce(l.at,0),coalesce(l.mode,'unknown') FROM agents LEFT JOIN listener_checks l ON name=l.seat WHERE key IS NOT NULL",
        ),
        (
            "activity",
            "SELECT action,object,at*1000 FROM audit ORDER BY seq DESC LIMIT 12",
        ),
        (
            "mail",
            "SELECT subject,sender,seat,messages.created_text,messages.id FROM messages JOIN deliveries USING(seq) ORDER BY seq DESC LIMIT 8",
        ),
        (
            "counters",
            "SELECT address FROM count_readers JOIN addresses USING(box) WHERE current=1",
        ),
        (
            "agent_mail_times",
            "SELECT name,coalesce((SELECT max(created_at) FROM messages WHERE sender=name),0),coalesce((SELECT max(created_at) FROM deliveries WHERE seat=name),0) FROM agents",
        ),
    ] {
        v[key] = V::Array(tuples(c, sql, [])?)
    }
    v["roster"] = json!(tuples(
        c,
        "SELECT g.host,count(*),g.expires,g.id,g.ip FROM roster r JOIN local_grants g ON r.host=g.id WHERE g.expires>? GROUP BY g.id",
        [now()]
    )?);
    v["probes"] = json!(tuples(
        c,
        "SELECT c.label,p.confirmed,CASE WHEN max(p.started,p.confirmed)<? THEN max(p.started,p.confirmed)+180000 ELSE 0 END,(SELECT count(*) FROM onboarding WHERE host=c.id AND verified>0),c.id FROM host_probes p JOIN paired_cli c ON c.id=p.host",
        [now() - 180000]
    )?);
    v["clients"] = json!(tuples(
        c,
        "SELECT id,label,deadline,coalesce(paired_at,0),(SELECT count(*) FROM roster WHERE host=paired_cli.id AND expires>?1) FROM paired_cli WHERE paired_at IS NOT NULL OR deadline>?1 ORDER BY rowid DESC",
        [now()]
    )?);
    v["onboarding"] = json!(tuples(
        c,
        "SELECT o.name,p.label,o.owner,o.verified,o.expires,o.problem,o.host,EXISTS(SELECT 1 FROM agents g JOIN addresses a ON a.box=g.name WHERE a.address=o.name AND g.key IS NOT NULL),coalesce((SELECT joined FROM ticket_joins JOIN mailbox_ids m ON m.id=mailbox JOIN addresses USING(box) WHERE address=o.name),0) FROM onboarding o JOIN paired_cli p ON p.id=o.host WHERE NOT EXISTS(SELECT 1 FROM archived_boxes b JOIN addresses USING(box) WHERE address=o.name) ORDER BY issued DESC LIMIT 512",
        []
    )?);
    v["pending"] = json!(tuples(
        c,
        "SELECT e.name,e.code,e.expires,e.peer,coalesce(r.machine,''),coalesce(c.label,'') FROM enrollments e LEFT JOIN enrollment_requesters r ON r.code=e.code LEFT JOIN paired_cli c ON c.id=r.paired AND c.paired_at IS NOT NULL WHERE e.expires>? ORDER BY e.expires,e.code",
        [now()]
    )?);
    v["stale"]=json!(c.query_row("SELECT count(*) FROM mail_receipts JOIN messages USING(id) WHERE state IN ('pending','accepted','deferred') AND created_at<=?",[now()-259200000],|r|r.get::<_,i64>(0))?);
    Ok(v)
}
// The machine name is only the client's own statement. It is shown to the owner, so it stays short
// and loses control, direction and other invisible characters.
fn claimed_machine(name: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c as u32,
                0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x890..=0x891 | 0x8E2 | 0x180E
                | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F
                | 0xE000..=0xF8FF | 0xFEFF | 0xFFF9..=0xFFFB | 0x110BD | 0x110CD
                | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A
                | 0xE0000..=0xE007F | 0xF0000..=0x10FFFF)
    };
    let shown: String = name.chars().filter(|c| !hidden(*c)).collect();
    shown.trim().chars().take(64).collect()
}
/// `paired` is the hash of the paired client's credential, or empty.
pub fn enroll(
    c: &Connection,
    origin: &str,
    key: &str,
    paired: &str,
    v: &V,
) -> Result<V> {
    let a = field(v, "name")?;
    if !name(a) || a == "operator" {
        return Err(BAD);
    }
    c.query_row("SELECT 1 FROM owner", [], |_| Ok(()))?;
    if let Some((existing,secret))=c.query_row("SELECT name,key FROM agents WHERE key=? OR name=(SELECT box FROM addresses WHERE address=?)",[key,a],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?))).optional()?{
 if secret.as_deref()==Some(key)&&canonical(c,a)?==existing{return Ok(json!({"status":"active","name":existing}))}
 return Err(CONFLICT)
}
    c.execute("DELETE FROM enrollments WHERE expires<=?", [now()])?;
    if let Some(t) = v["ticket"].as_str().filter(|s| !s.is_empty()) {
        if c.execute("DELETE FROM roster WHERE name=? AND ticket=? AND expires>? AND host IN(SELECT id FROM paired_cli WHERE paired_at IS NOT NULL UNION ALL SELECT id FROM local_grants WHERE host=? AND ip='127.0.0.1')",params![a,hash(t),now(),v["host"].as_str()])?!=1{return Err(DENY)}
        c.execute("INSERT INTO agents VALUES(?,?)", [a, key])?;
        c.execute(
            "INSERT INTO ticket_joins SELECT id,? FROM mailbox_ids WHERE box=?",
            params![now(), a],
        )?;
        c.execute("DELETE FROM enrollments WHERE name=?", [a])?;
        return Ok(json!({"status":"active","name":a}));
    }
    if c.query_row(
        "SELECT EXISTS(SELECT 1 FROM roster WHERE name=? AND expires>?)",
        params![a, now()],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(CONFLICT);
    }
    if c.query_row(
        "SELECT count(*) FROM enrollments WHERE key!=?",
        [key],
        |r| r.get::<_, i64>(0),
    )? >= 8
    {
        return Err(Error(429, "too many requests"));
    }
    let code = Uuid::new_v4().simple().to_string()[..12].to_uppercase();
    if c.execute("INSERT INTO enrollments(code,key,name,expires,peer) VALUES(?,?,?,?,'local') ON CONFLICT(key) DO NOTHING",params![code,key,a,now()+600000])? == 1 {
        c.execute(
            "INSERT OR REPLACE INTO enrollment_requesters VALUES(?,?,coalesce((SELECT id FROM paired_cli WHERE credential_hash=? AND paired_at IS NOT NULL),''))",
            params![code, claimed_machine(v["host"].as_str().unwrap_or("")), paired],
        )?;
    }
    let (code, expires): (String, i64) = c.query_row(
        "SELECT code,expires FROM enrollments WHERE key=? AND name=?",
        [key, a],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    audit(c, a, "enrollment", &a)?;
    Ok(
        json!({"status":"pending","name":a,"code":code,"expires":expires,"approval_url":format!("{origin}/?enroll={code}")}),
    )
}
const TAKEN: Error = Error(
    409,
    "Inbox already assigned, or held for a paired client. Dismiss this request.",
);
const EXPIRED: Error = Error(
    404,
    "This enrollment request has expired or was already handled",
);
fn approve(c: &Connection, v: &V, yes: bool) -> Result<()> {
    let a = field(v, "name")?;
    let code = field(v, "code")?.to_uppercase();
    if c.query_row(
        "SELECT EXISTS(SELECT 1 FROM roster WHERE name=? AND expires>?)",
        params![a, now()],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(CONFLICT);
    }
    let k: String = c
        .query_row(
            "DELETE FROM enrollments WHERE code=? AND name=? AND expires>? RETURNING key",
            params![code, a, now()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(EXPIRED)?;
    if yes {
        if c.execute("INSERT OR IGNORE INTO agents(name,key) VALUES(?,?)", [a, &k])? == 0 {
            return Err(TAKEN);
        }
    }
    audit(c, "operator", if yes { "approved" } else { "dismissed" }, a)
}
fn overdue(c: &Connection, q: &Args) -> Result<V> {
    let seat = q.get("seat").map(String::as_str).unwrap_or("");
    let batch = q
        .get("batch")
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0)
        .clamp(0, 1000000);
    let mut data = json!({"batch":batch,"batchSize":200});
    let sql = " FROM mail_receipts r JOIN messages USING(id) WHERE state IN ('pending','accepted','deferred') AND due>0 AND due<=?1";
    for (key, b) in [("total", ""), ("filtered", seat)] {
        data[key] = json!(c.query_row(
            &format!("SELECT count(*){sql} AND (?2='' OR seat=?2)"),
            params![now(), b],
            |r| r.get::<_, i64>(0)
        )?)
    }
    data["seats"] = json!(
        tuples(
            c,
            &format!("SELECT DISTINCT seat{sql} ORDER BY seat"),
            [now()]
        )?
        .iter()
        .map(|a| a[0].clone())
        .collect::<Vec<_>>()
    );
    data["rows"] = json!(tuples(
        c,
        &format!(
            "SELECT id,seat,due,state,subject,created_at{sql} AND (?2='' OR seat=?2) ORDER BY due,id LIMIT 200 OFFSET ?3"
        ),
        params![now(), seat, batch * 200]
    )?);
    Ok(data)
}
pub fn dispatch(c: &Connection, op: &str, q: &Args, v: &V, write: bool) -> Result<V> {
    if matches!(
        op,
        "email/setup" | "email/domains" | "email/addresses" | "email/aliases"
    ) {
        if op == "email/addresses" && !write {
            let a = canonical(c, q.get("box").ok_or(BAD)?)?;
            return Ok(
                json!({"box":a,"domain":"","may_send":false,"names":tuples(c,"SELECT address FROM aliases WHERE seat=?",[&a])?.iter().map(|x|x[0].clone()).collect::<Vec<_>>()}),
            );
        }
        if op == "email/aliases" && write {
            let a = canonical(c, field(v, "box")?)?;
            return channels::admin(
                c,
                "alias",
                &json!({"name":a,"address":field(v,"alias")?}),
                true,
            );
        }
        if op == "email/domains" && write {
            let domain = field(v, "domain")?
                .trim_end_matches('.')
                .to_ascii_lowercase();
            let ip = field(v, "ip")?
                .parse::<std::net::IpAddr>()
                .map_err(|_| BAD)?;
            let mx = v["mx"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or_else(|| format!("mx.{domain}"));
            let selector = v["selector"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("mail");
            if !channels::valid("email", &format!("a@{domain}"), true)
                || !channels::valid("email", &format!("a@{mx}"), true)
                || !name(selector)
            {
                return Err(BAD);
            }
            c.execute("INSERT INTO mail_domains(domain,mx,ip,selector,proof) VALUES(?,?,?,?,?) ON CONFLICT(domain) DO UPDATE SET mx=excluded.mx,ip=excluded.ip,selector=excluded.selector WHERE active=0",params![domain,mx,ip.to_string(),selector,token()])?;
        } else if op != "email/setup" || write {
            return Err(BAD);
        }
        let mut plans = rows(c, "SELECT * FROM mail_domains", [])?;
        for p in &mut plans {
            p["active"] = json!(p["active"] == 1)
        }
        return Ok(
            json!({"domains":plans,"primary":"","edge":false,"relay":false,"host_domain":"","capabilities":{"managedDns":false,"senderPolicy":false}}),
        );
    }
    if write {
        return match op {
            "addresses" | "revoke-batch" => bulk(c, op, v),
            "roster" | "roster/cancel" => host::grant(c, op, v),
            "pair" | "onboarding" | "pair/roster" | "pair/revoke" => host::owner(c, op, v),
            "agents" | "rotate" | "revoke" | "mail-counts-access" => {
                let mut body = v.clone();
                if op != "agents" {
                    body["name"] = json!(canonical(c, field(v, "name")?)?)
                }
                let result =
                    channels::admin(c, if op == "agents" { "create" } else { op }, &body, true)?;
                Ok(json!({"name":v["name"],"credential":result["token"]}))
            }
            "send" | "request" => mail::handle(c, "operator", op, q, v, true),
            "enrollment" | "batch" => {
                let yes = v["approve"].as_bool().ok_or(BAD)?;
                if op == "batch" {
                    for request in v["requests"].as_array().ok_or(BAD)? {
                        approve(c, request, yes).map_err(|_| CONFLICT)?
                    }
                } else {
                    approve(c, v, yes)?
                }
                Ok(json!({"approved":yes,"updated":v["requests"].as_array().map_or(1,Vec::len)}))
            }
            "close-request" => {
                let seat = field(v, "seat")?;
                let state = match field(v, "action")? {
                    "expire" => "expired",
                    "resolve" => "resolved",
                    "decline" => "declined",
                    _ => return Err(BAD),
                };
                let mut n = 0;
                for id in v["ids"].as_array().ok_or(BAD)? {
                    n+=c.execute("UPDATE mail_receipts SET state=?,due=NULL WHERE id=? AND seat=? AND state IN ('pending','accepted','deferred')",[state,id.as_str().ok_or(BAD)?,seat])?;
                }
                Ok(json!({"closed":n}))
            }
            "expire-requests" if v["apply"] == true => {
                let n=c.execute("UPDATE mail_receipts SET state='expired',due=NULL WHERE (id,seat) IN(SELECT id,seat FROM mail_receipts JOIN messages USING(id) WHERE created_at<=? AND state IN ('pending','accepted','deferred') LIMIT 5000)",[now()-259200000])?;
                Ok(json!({"expired":n}))
            }
            _ if op.starts_with("message/") && op.ends_with("/share") => {
                let id = op.split('/').nth(1).ok_or(BAD)?;
                let seat = canonical(c, field(v, "seat")?)?;
                c.query_row("SELECT 1 FROM messages WHERE id=?", [id], |_| Ok(()))?;
                c.execute(
                    "INSERT OR IGNORE INTO message_readers VALUES(?,?)",
                    [id, &seat],
                )?;
                audit(c, "operator", "share", id)?;
                Ok(json!({"ok":true}))
            }
            _ => Err(Error(501, "operation not yet ported")),
        };
    }
    match op {
        "accounts" => {
            let agents=tuples(c,"SELECT address FROM addresses WHERE current=1 AND box NOT IN(SELECT name FROM archived) ORDER BY address",[])?.into_iter().map(|v|v[0].clone()).collect::<Vec<_>>();
            let (email, sender):(Option<String>,Option<String>)=c.query_row("SELECT CASE WHEN count(*)=1 THEN min(address) END, CASE WHEN count(*)=1 THEN min(id) END FROM endpoints WHERE seat='operator' AND kind='email' AND enabled=1 AND secret IS NOT NULL",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
            Ok(
                json!({"operator":"operator","agents":agents,"operator_email_send":email.is_some(),"operator_address":email,"operator_endpoint":sender}),
            )
        }
        "live" => live(c, q),
        "performance" => Ok(metrics::snapshot()),
        "overdue-requests" => overdue(c, q),
        "email/uncertain" => Ok(channels::admin(c, "overview", v, false)?["review"].clone()),
        _ if op.starts_with("enrollment/") => rows(
            c,
            "SELECT name,code,expires FROM enrollments WHERE code=? AND expires>?",
            params![&op[11..], now()],
        )?
        .pop()
        .ok_or(EXPIRED),
        _ if op.starts_with("message/")
            || op.starts_with("receipt/")
            || op.starts_with("email-original/") =>
        {
            let (r, id) = op.split_once('/').ok_or(BAD)?;
            let actor:String=c.query_row("SELECT CASE WHEN sender='operator' OR seat='operator' THEN 'operator' ELSE seat END FROM messages JOIN deliveries USING(seq) WHERE id=?",[id],|r|r.get(0))?;
            let path = if r == "message" && actor != "operator" {
                format!("peek/{id}")
            } else {
                op.to_owned()
            };
            let mut data = mail::handle(c, &actor, &path, q, v, false)?;
            if r == "message" {
                // Only after the authenticated desk read. Archived local
                // senders retain their address even when the key is gone.
                let sender = data["src"].as_str().ok_or(BAD)?;
                let address: Option<String> = c
                    .query_row(
                        "SELECT address FROM addresses WHERE box=?1 AND current=1
                     UNION ALL SELECT 'operator' WHERE ?1='operator' LIMIT 1",
                        [sender],
                        |row| row.get(0),
                    )
                    .optional()?;
                data["sentMailbox"] = json!(address);
            }
            Ok(data)
        }
        "threads" | "list" | "alerts" | _
            if op.starts_with("threads") || matches!(op, "list" | "alerts") =>
        {
            let a = canonical(c, q.get("box").map(String::as_str).unwrap_or("operator"))?;
            let mut data =
                mail::handle(c, &a, if op == "list" { "inbox" } else { op }, q, v, false)?;
            if let Some(root) = op.strip_prefix("threads/").filter(|s| !s.is_empty()) {
                // Independent of the current window, roster status and count.
                let visible: bool = c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM thread_heads
                     WHERE box=? AND folder='sent' AND root=?)",
                    params![a, root],
                    |row| row.get(0),
                )?;
                data["sentVisible"] = json!(visible);
            }
            if let Some(list) = data["rows"].as_array_mut() {
                let mut preview = c.prepare(
                    "SELECT substr(display_body,1,512),created_at FROM messages WHERE id=?",
                )?;
                for row in list {
                    let (display, ts): (String, i64) =
                        preview.query_row([row["id"].as_str()], |r| Ok((r.get(0)?, r.get(1)?)))?;
                    row["display"] = json!(display);
                    row["sent_ms"] = json!(ts)
                }
            }
            Ok(data)
        }
        _ => Err(Error(501, "operation not yet ported")),
    }
}
fn bulk(c: &Connection, op: &str, v: &V) -> Result<V> {
    let rename = op == "addresses";
    let inputs = v[if rename { "moves" } else { "names" }]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 512)
        .ok_or(BAD)?;
    let mut plan = vec![];
    let mut changes = vec![];
    let mut seen = std::collections::HashSet::new();
    let mut conflicts = 0;
    for item in inputs {
        let from = if rename {
            field(item, "from")?
        } else {
            item.as_str().ok_or(BAD)?
        };
        let to = if rename { field(item, "to")? } else { "" };
        if !rename && (from == "operator" || seen.contains(from)) {
            return Err(BAD);
        }
        if rename && from != to {
            if let Some(id)=c.query_row("SELECT id FROM addresses a JOIN mailbox_ids USING(box) WHERE address=? AND EXISTS(SELECT 1 FROM addresses b WHERE b.box=a.box AND b.address=? AND b.current=1)",[from,to],|r|r.get::<_,String>(0)).optional()?{
       plan.push(json!({"from":from,"to":to,"mailbox_id":id,"status":"already current"}));continue
    }
        }
        let found=c.query_row("SELECT box,id,coalesce(key,'') FROM addresses JOIN mailbox_ids USING(box) JOIN agents ON name=box WHERE address=? AND current=1 AND box NOT IN(SELECT box FROM archived_boxes)",[from],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))).optional()?;
        let (seat, mailbox, secret) = found.unwrap_or_default();
        let ok = !seat.is_empty()
            && seat != "operator"
            && seen.insert(from)
            && if rename {
                name(to)&&to!="operator"&&seen.insert(to)&&!c.query_row("SELECT EXISTS(SELECT 1 FROM addresses WHERE address=? UNION ALL SELECT 1 FROM enrollments WHERE name=? UNION ALL SELECT 1 FROM roster WHERE name=?)",[to,to,to],|r|r.get::<_,bool>(0))?
            } else {
                !secret.is_empty()
            };
        if ok {
            changes.push((seat, to, secret))
        } else {
            conflicts += 1
        }
        plan.push(json!({"from":from,"to":to,"current":from,"name":from,"mailbox_id":mailbox,"status":if ok{"ready"}else{"conflict"}}));
    }
    let preview = hash(&json!([plan, changes]).to_string());
    let submitted = v["preview"].as_str().unwrap_or("");
    if !rename && !submitted.is_empty() && (submitted != preview || conflicts > 0) {
        return Err(CONFLICT);
    }
    let apply = conflicts == 0
        && if rename {
            v["apply"] == true
        } else {
            !submitted.is_empty()
        };
    if apply {
        for (seat, to, _) in &changes {
            if rename {
                c.execute("UPDATE addresses SET current=0 WHERE box=?", [seat])?;
                c.execute("INSERT INTO addresses VALUES(?,?,1)", params![to, seat])?;
                audit(c, "operator", "rename", seat)?;
            } else {
                channels::admin(c, "revoke", &json!({"name":seat}), true)?;
            }
        }
    }
    Ok(
        json!({"rows":plan,"applied":apply,"preview":preview,"conflicts":conflicts,"count":changes.len()}),
    )
}
