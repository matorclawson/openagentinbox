use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
pub fn valid(kind: &str, s: &str, local: bool) -> bool {
    if s.is_empty() || s.len() > 254 || !s.is_ascii() {
        return false;
    }
    match kind {
        "email" => s.split_once('@').is_some_and(|(l, d)| {
            !l.is_empty()
                && l.len() <= 64
                && l.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
                && !l.starts_with('.')
                && !l.ends_with('.')
                && !l.contains("..")
                && d.contains('.')
                && d.split('.').all(|p| {
                    !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
        }),
        "telegram" if local => {
            s.starts_with('@')
                && s.len() > 1
                && s[1..]
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        }
        "telegram" => s.parse::<i64>().is_ok_and(|n| n > 0 && n.to_string() == s),
        "sms" | "whatsapp" | "voice" => {
            s.starts_with('+')
                && (8..=16).contains(&s.len())
                && s[1..].bytes().all(|b| b.is_ascii_digit())
        }
        _ => false,
    }
}
pub fn admin(c: &Connection, op: &str, v: &V, write: bool) -> Result<V> {
    if !write {
        return match op {
            "overview" => Ok(
                json!({"projector":watchdog::health(),"pendingSample":rows(c,"SELECT seq,seat FROM projection WHERE offset IS NULL ORDER BY seq LIMIT 32",[])?,
"projectionFences":rows(c,"SELECT seat,seq,reason,since FROM projection_fences ORDER BY since LIMIT 100",[])?,"seats":rows(c,"SELECT name,id,CASE WHEN EXISTS(SELECT 1 FROM seat_instances WHERE seat=mail_seats.name) THEN 'lease_only' ELSE 'static_key' END authMode,EXISTS(SELECT 1 FROM archived WHERE name=mail_seats.name) archived,secret IS NOT NULL active,(SELECT count(*) FROM recipients WHERE dst=name AND opened=0) unread FROM mail_seats ORDER BY name",[])?,"endpoints":rows(c,"SELECT e.id,kind,address,seat,enabled,e.secret IS NOT NULL active,(SELECT count(*) FROM queue WHERE endpoint=e.id AND status='queued') queued FROM endpoints e",[])?,"review":rows(c,"SELECT id,endpoint,status,started FROM queue WHERE status='uncertain' OR (status='sending' AND started<unixepoch()*1000-120000)",[])?}),
            ),
            "audit" => Ok(json!(rows(
                c,
                "SELECT * FROM audit ORDER BY seq DESC LIMIT 200",
                []
            )?)),
            _ => Err(BAD),
        };
    }
    let t = token();
    let new = Uuid::new_v4().simple().to_string();
    let obj = match op {
        "create" | "rotate" | "revoke" => {
            let a = field(v, "name")?;
            if !name(a) || a == "operator" {
                return Err(BAD);
            }
            if op == "create" {
                if v.get("authMode").is_some()
                    && v["authMode"] != "static_key"
                    && v["authMode"] != "lease_only"
                {
                    return Err(BAD);
                }

                c.execute(
                    "INSERT INTO agents(name,key) VALUES(?,?)",
                    params![
                        a,
                        if v["authMode"] == "lease_only" {
                            format!("managed:{new}")
                        } else {
                            hash(&t)
                        }
                    ],
                )?;
                if v["authMode"] == "lease_only" {
                    // Epoch zero is a non-authenticating policy marker. Older readers
                    // already deny static bearer tokens in the presence of any epoch.
                    c.execute(
                        "INSERT INTO seat_instances VALUES(?,?,NULL,'lease_only',0,0,0)",
                        params![id(), a],
                    )?;
                }
            } else {
                let managed: bool = c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM seat_instances WHERE seat=?)",
                    [a],
                    |r| r.get(0),
                )?;
                let secret = (op == "rotate").then(|| {
                    if managed {
                        format!("managed:{new}")
                    } else {
                        hash(&t)
                    }
                });
                if c.execute("UPDATE agents SET key=? WHERE name=?", params![secret, a])? != 1 {
                    return Err(BAD);
                }
                if op == "revoke" {
                    c.execute(
                        "UPDATE endpoints SET enabled=0,secret=NULL WHERE seat=?",
                        [a],
                    )?;
                }
            }
            a
        }
        "mail-counts-access" => {
            let a = field(v, "name")?;
            if v["allow"].as_bool().ok_or(BAD)? {
                c.execute(
                    "INSERT OR IGNORE INTO count_readers VALUES(?,unixepoch()*1000)",
                    [a],
                )?;
            } else {
                c.execute("DELETE FROM count_readers WHERE box=?", [a])?;
            }
            a
        }
        "archive" | "unarchive" => {
            let a = field(v, "name")?;
            if a == "operator" {
                return Err(DENY);
            }
            if op == "archive" {
                if c.execute("INSERT INTO archived_boxes SELECT box,id,unixepoch()*1000 FROM mailbox_ids WHERE box=?", [a])?!=1{return Err(BAD)}
                c.execute("UPDATE agents SET key=NULL WHERE name=?", [a])?;
                c.execute(
                    "UPDATE endpoints SET enabled=0,secret=NULL WHERE seat=?",
                    [a],
                )?;
            } else if c.execute("DELETE FROM archived_boxes WHERE box=?", [a])? != 1 {
                return Err(BAD);
            }
            a
        }
        "alias" => {
            let seat = field(v, "name")?;
            let alias = field(v, "address")?;
            if !name(alias) {
                return Err(BAD);
            }
            c.execute("INSERT INTO addresses VALUES(?,?,0)", [alias, seat])?;
            alias
        }
        "bind" => {
            let a = field(v, "seat")?;
            let kind = field(v, "kind")?;
            let addr = field(v, "address")?;
            if !valid(kind, addr, true) || addr.to_ascii_lowercase() != addr {
                return Err(BAD);
            }
            if c.execute("INSERT INTO endpoints(id,seat,kind,address,secret) SELECT ?,name,?,?,? FROM mail_seats WHERE name=? AND secret IS NOT NULL",params![new,kind,addr,hash(&t),a])?!=1{return Err(BAD)}
            &new
        }
        "enable" | "disable" | "disconnect" | "rekey" => {
            let ep = field(v, "id")?;
            if c.execute("UPDATE endpoints SET enabled=(?1='enable'),secret=CASE ?1 WHEN 'disconnect' THEN NULL WHEN 'rekey' THEN ?2 ELSE secret END WHERE id=?3",params![op,hash(&t),ep])?!=1{return Err(BAD)}
            ep
        }
        "reconcile" => {
            let mid = field(v, "id")?;
            let evidence = field(v, "evidence")?;
            let state = match field(v, "status")? {
                "sent" => "sent",
                "retry" => "queued",
                "failed" => "failed",
                _ => return Err(BAD),
            };
            if c.execute("UPDATE queue SET status=?,attempt=NULL,evidence=? WHERE id=? AND (status='uncertain' OR (status='sending' AND started<?))",params![state,evidence,mid,now()-120000])?!=1{return Err(CONFLICT)}
            audit(c, "operator", state, mid)?;
            mid
        }
        _ => return Err(BAD),
    };
    audit(c, "operator", op, obj)?;
    let mut out = json!({"id":obj});
    if matches!(op, "create" | "rotate" | "revoke") {
        out["name"] = json!(obj);
        out["id"] = json!(
            c.query_row("SELECT id FROM mail_seats WHERE name=?", [obj], |r| r
                .get::<_, String>(0))?
        )
    }
    if matches!(op, "create" | "rotate") {
        let managed: bool = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM seat_instances WHERE seat=?)",
            [obj],
            |r| r.get(0),
        )?;
        out["authMode"] = json!(if managed { "lease_only" } else { "static_key" });
        if managed {
            return Ok(out);
        }
    }
    if matches!(op, "create" | "rotate" | "bind" | "rekey") {
        out["token"] = json!(t)
    }
    Ok(out)
}
pub fn channel(c: &Connection, ep: &str, op: &str, v: &V) -> Result<V> {
    let (seat, kind, address, enabled): (String, String, String, bool) = c.query_row(
        "SELECT seat,kind,address,enabled FROM endpoints WHERE id=?",
        [ep],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    match op {
        "info" => {
            let cursor: i64 = c.query_row(
                "SELECT coalesce((SELECT cursor FROM offsets WHERE endpoint=?),0)",
                [ep],
                |r| r.get(0),
            )?;
            Ok(json!({"kind":kind,"address":address,"cursor":cursor}))
        }
        "telegram-update" if kind == "telegram" => {
            let event = v["update_id"]
                .as_i64()
                .filter(|i| *i >= 0 && *i < i64::MAX)
                .ok_or(BAD)?;
            let cursor: i64 = c.query_row(
                "SELECT coalesce((SELECT cursor FROM offsets WHERE endpoint=?),0)",
                [ep],
                |r| r.get(0),
            )?;
            if event < cursor {
                return Ok(json!({"cursor":cursor,"duplicate":true}));
            }
            let m = &v["message"];
            let chat = &m["chat"];
            let body = m["text"].as_str().unwrap_or("");
            let reason = if chat["type"] != "private"
                || m["from"]["is_bot"] != false
                || m["from"]["id"] != chat["id"]
                || !chat["id"].as_i64().is_some_and(|n| n > 0)
                || !m["message_id"].is_i64()
            {
                "unsupported sender or update"
            } else if mail::content("Telegram DM", body).is_err() {
                "unsupported content"
            } else {
                ""
            };
            if reason.is_empty() {
                channel(
                    c,
                    ep,
                    "receive",
                    &json!({"event":format!("{}:{}",chat["id"],m["message_id"]),"from":chat["id"].to_string(),"to":address,"subject":"Telegram DM","body":body}),
                )?;
            } else {
                c.execute(
                    "INSERT INTO channel_quarantine VALUES(?,?,?,?)",
                    params![ep, event, reason, v.to_string()],
                )?;
                audit(c, ep, "quarantine", &event.to_string())?;
            }
            c.execute("INSERT INTO offsets VALUES(?,?) ON CONFLICT(endpoint) DO UPDATE SET cursor=excluded.cursor",params![ep,event+1])?;
            Ok(json!({"cursor":event+1,"quarantined":!reason.is_empty()}))
        }
        "receive" => {
            let k = field(v, "event")?;
            let peer = field(v, "from")?;
            let subject = field(v, "subject")?;
            let body = v["body"].as_str().ok_or(BAD)?;
            if !valid(&kind, peer, false) || v["to"] != address || v["intent"] != V::Null {
                return Err(BAD);
            }
            mail::content(subject, body)?;
            let scope = format!("edge:{ep}");
            if let Some(old) = mail::replay(c, &scope, k, v)? {
                return Ok(old);
            }
            let mid = id();
            let (parent, _root) = if let Some(p) = v["replyTo"].as_str() {
                let root: String = c.query_row(
                    "SELECT root FROM mail_rows WHERE id=? AND endpoint=? AND peer=?",
                    [p, ep, peer],
                    |r| r.get(0),
                )?;
                (Some(p), root)
            } else {
                (None, mid.clone())
            };
            let seq = persist::letter(
                c,
                &mid,
                &format!("external:{peer}"),
                parent.unwrap_or(""),
                subject,
                body,
                "fyi",
            )?;
            c.execute(
                "INSERT INTO route_meta VALUES(?,?,?,?,?,?,?)",
                params![mid, "fyi", ep, peer, scope, k, hash(&v.to_string())],
            )?;
            persist::deliver(c, seq, &mid, &seat, "fyi", 0)?;
            if let Some(raw) = v["raw"].as_str() {
                if kind != "email" {
                    return Err(BAD);
                }
                let mut bytes = STANDARD.decode(raw).map_err(|_| BAD)?;
                if bytes.len() > blob::LIMIT {
                    blob::attach(c, &mid, "wire", &bytes)?;
                    bytes.clear()
                }
                c.execute(
                    "INSERT INTO email_original VALUES(?,'','',?)",
                    params![mid, bytes],
                )?;
            }
            Ok(json!({"id":mid}))
        }
        "claim" => {
            if !enabled {
                return Ok(V::Null);
            }
            let Some(mut m)=rows(c,"SELECT l.id,l.peer AS 'to',l.subject,l.body,l.parent FROM queue q JOIN mail_rows l USING(id) WHERE q.endpoint=? AND q.status='queued' AND q.due<=? ORDER BY q.due,q.rowid LIMIT 1",params![ep,now()])?.pop()else{return Ok(V::Null)};
            let attempt = id();
            blob::hydrate(c, &mut m)?;
            let mid = field(&m, "id")?;
            c.execute(
                "UPDATE queue SET attempt=?,started=?,tries=tries+1,status='sending' WHERE id=?",
                params![attempt, now(), mid],
            )?;
            audit(c, ep, "claim", mid)?;
            let file: Option<(String, Vec<u8>)> = c
                .query_row("SELECT name,data FROM email_files WHERE id=?", [mid], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?;
            if let Some((name, data)) = file {
                let data = blob::bytes(c, mid, "attachment", data)?;
                m["fileName"] = json!(name);
                m["fileData"] = json!(STANDARD.encode(data))
            }
            m["attempt"] = json!(attempt);
            m["from"] = json!(address);
            m["kind"] = json!(kind);
            Ok(m)
        }
        "finish" => {
            let s = field(v, "status")?;
            let mid = field(v, "id")?;
            let attempt = field(v, "attempt")?;
            let tries:i64=c.query_row("SELECT tries FROM queue WHERE id=? AND endpoint=? AND attempt=? AND status='sending'",[mid,ep,attempt],|r|r.get(0)).optional()?.ok_or(CONFLICT)?;
            let (s, due) = match s {
                "retryable" if tries < 8 => {
                    let base = 1000i64 << tries;
                    let jitter = (Uuid::new_v4().as_u128() % base as u128) as i64;
                    let delay = v["retryAfter"].as_i64().unwrap_or(0).clamp(0, 86400) * 1000;
                    ("queued", now() + delay.max(base + jitter))
                }
                "retryable" => ("failed", 0),
                "sent" | "failed" | "uncertain" => (s, 0),
                _ => return Err(BAD),
            };
            c.execute(
                "UPDATE queue SET status=?,due=?,evidence=? WHERE id=?",
                params![s, due, field(v, "evidence")?, mid],
            )?;
            audit(c, ep, s, mid)?;
            Ok(json!({"status":s}))
        }
        _ => Err(BAD),
    }
}
