use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
fn ticket(secret: &str, name: &str) -> String {
    let mut m = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    m.update(name.as_bytes());
    URL_SAFE_NO_PAD.encode(m.finalize().into_bytes())
}
pub fn owner(c: &Connection, op: &str, v: &V) -> Result<V> {
    if op == "pair/revoke" {
        let host = field(v, "id")?;
        if c.execute("DELETE FROM paired_cli WHERE id=?", [host])? != 1 {
            return Err(BAD);
        }
        audit(c, "operator", "unpaired", host)?;
        return Ok(json!({"ok":true}));
    }
    let code = token();
    let mut expires = now() + 86400000;
    let host = if op == "pair" {
        expires = now() + 600000;
        let h = id();
        c.execute(
            "INSERT INTO paired_cli(id,label,code_hash,deadline) VALUES(?,'',?,?)",
            params![h, hash(&code), expires],
        )?;
        h
    } else {
        let h = field(v, "id")?;
        c.query_row(
            "SELECT 1 FROM paired_cli WHERE id=? AND paired_at IS NOT NULL",
            [h],
            |_| Ok(()),
        )?;
        h.into()
    };
    let names = v["names"].as_array().ok_or(BAD)?;
    if names.len() > 512 || names.is_empty() && op != "pair" {
        return Err(BAD);
    }
    let mut seen = std::collections::HashSet::new();
    c.execute("DELETE FROM roster WHERE expires<=?", [now()])?;
    for n in names {
        let a = n.as_str().ok_or(BAD)?;
        if a == "operator" || !name(a) || !seen.insert(a) {
            return Err(BAD);
        }
        let mailbox:String=c.query_row("SELECT id FROM mailbox_ids JOIN addresses USING(box) WHERE address=? AND current=1",[a],|r|r.get(0)).optional()?.unwrap_or_default();
        if mailbox.is_empty() {
            if c.execute("INSERT INTO roster SELECT ?1,?2,?3,?4 WHERE NOT EXISTS(SELECT 1 FROM addresses WHERE address=?1) ON CONFLICT(name) DO UPDATE SET expires=excluded.expires WHERE roster.host=excluded.host",params![a,hash(&token()),host,expires])?!=1{return Err(CONFLICT)}
        } else if op == "pair/roster" {
            return Err(CONFLICT);
        }
        if op != "pair/roster" {
            c.execute("INSERT OR REPLACE INTO onboarding(id,host,name,mailbox,owner,issued,expires) SELECT ?,?,?,?,username,?,? FROM owner",params![id(),host,a,mailbox,now(),expires])?;
        }
    }
    audit(c, "operator", op, &host)?;
    Ok(if op == "pair" {
        json!({"id":host,"code":code,"expires":expires})
    } else {
        json!({"reserved":names.len(),"authorized":names.len(),"expires":expires})
    })
}
pub fn agent(c: &Connection, op: &str, v: &V, raw: &str) -> Result<V> {
    let k = hash(raw);
    if op == "pair" {
        let code = field(v, "code")?;
        let label = field(v, "label")?;
        if code == raw || code.len() != 43 || label.len() > 253 {
            return Err(BAD);
        }
        let h:String=c.query_row("UPDATE paired_cli SET label=?,code_hash=NULL,credential_hash=?,paired_at=? WHERE code_hash=? AND deadline>? AND paired_at IS NULL RETURNING id",params![label,k,now(),hash(code),now()],|r|r.get(0)).optional()?.ok_or(DENY)?;
        for t in ["roster", "onboarding"] {
            c.execute(
                &format!("UPDATE {t} SET expires=? WHERE host=?"),
                params![now() + 86400000, h],
            )?;
        }
        audit(c, "operator", "paired", label)?;
        return Ok(json!({"id":h,"label":label,"status":"paired"}));
    }
    if op == "onboarding/confirm" {
        let grant = field(v, "id")?;
        let mailbox = field(v, "mailboxID")?;
        if c.execute("UPDATE onboarding SET verified=?1,problem='',mailbox=?2 WHERE id=?3 AND expires>?1 AND host=(SELECT id FROM paired_cli WHERE credential_hash=?4) AND (mailbox='' OR mailbox=?2) AND EXISTS(SELECT 1 FROM agents g JOIN mailbox_ids m ON g.name=m.box JOIN addresses a USING(box) WHERE m.id=?2 AND g.key=?5 AND a.address=onboarding.name AND a.current=1)",params![now(),mailbox,grant,hash(field(v,"hostCredential")?),k])?!=1{return Err(DENY)}
        audit(c, "host", "verified", grant)?;
        return Ok(json!({"verified":true}));
    }
    let (host, label): (String, String) = c
        .query_row(
            "SELECT id,label FROM paired_cli WHERE credential_hash=? AND paired_at IS NOT NULL",
            [k],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(Error(401, "CLI login required"))?;
    match op {
        "pair/status" => Ok(json!({"id":host,"label":label,"status":"paired","paired":true})),
        "onboarding/problem" => {
            let reason = field(v, "reason")?;
            if reason.len() > 80 {
                return Err(BAD);
            }
            c.execute(
                "UPDATE onboarding SET problem=? WHERE host=? AND id=? AND verified=0",
                [reason, &host, field(v, "id")?],
            )?;
            audit(c, &host, "problem", reason)?;
            Ok(json!({"ok":true}))
        }
        "onboarding/work" | "pair/tickets" => {
            let sql = if op == "pair/tickets" {
                "SELECT name,'' mailbox_id FROM roster WHERE host=? AND expires>? ORDER BY name"
            } else {
                "SELECT id,name,mailbox mailbox_id FROM onboarding WHERE host=? AND expires>? AND verified=0 ORDER BY name"
            };
            let mut work = rows(c, sql, params![host, now()])?;
            for item in &mut work {
                if item["mailbox_id"] == "" {
                    let a = field(item, "name")?;
                    let t = ticket(raw, a);
                    if c.execute(
                        "UPDATE roster SET ticket=? WHERE host=? AND name=? AND expires>?",
                        params![hash(&t), host, a, now()],
                    )? == 1
                    {
                        item["ticket"] = json!(t)
                    }
                }
            }
            Ok(if op == "pair/tickets" {
                json!({"names":work.iter().map(|w|&w["name"]).collect::<Vec<_>>()})
            } else {
                json!({"seats":work})
            })
        }
        _ => Err(BAD),
    }
}
pub fn grant(c: &Connection, op: &str, v: &V) -> Result<V> {
    if op == "roster/cancel" {
        if c.execute("DELETE FROM local_grants WHERE id=?", [field(v, "id")?])? != 1 {
            return Err(CONFLICT);
        }
        return Ok(json!({"ok":true}));
    }
    let host = field(v, "host")?;
    let ip = field(v, "ip")?
        .parse::<std::net::IpAddr>()
        .map_err(|_| BAD)?
        .to_string();
    let names = v["names"]
        .as_array()
        .filter(|l| !l.is_empty() && l.len() <= 512)
        .ok_or(BAD)?;
    let grant = id();
    let raw = token();
    let expiry = now() + 600000;
    c.execute("DELETE FROM local_grants WHERE expires<=?", [now()])?;
    c.execute("DELETE FROM roster WHERE expires<=?", [now()])?;
    c.execute(
        "INSERT INTO local_grants VALUES(?,?,?,?,?)",
        params![grant, host, ip, hash(&raw), expiry],
    )?;
    for n in names {
        let a = n
            .as_str()
            .filter(|s| name(s) && *s != "operator")
            .ok_or(BAD)?;
        if c.execute("INSERT INTO roster SELECT ?1,?2,?3,?4 WHERE NOT EXISTS(SELECT 1 FROM addresses WHERE address=?1)",params![a,hash(&ticket(&raw,a)),grant,expiry])?!=1{return Err(CONFLICT)}
        c.execute("DELETE FROM enrollments WHERE name=?", [a])?;
    }
    audit(c, "operator", "roster", host)?;
    Ok(json!({"secret":raw,"id":grant,"expires":expiry}))
}
pub fn probe(c: &Connection, op: &str, secret: &str, v: &V) -> Result<V> {
    let h: String = c
        .query_row(
            "SELECT id FROM paired_cli WHERE credential_hash=? AND paired_at IS NOT NULL",
            [secret],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(DENY)?;
    let ts = now();
    match op {
        "probe/watch" => {
            c.execute(
                "INSERT OR IGNORE INTO host_probes(host,marker,issued,started) VALUES(?,?,?,?)",
                params![h, id(), ts, ts],
            )?;
            c.execute(
                "UPDATE host_probes SET issued=?,marker=? WHERE host=? AND issued<=?",
                params![ts, id(), h, ts - 60000],
            )?;
        }
        "probe/fetch" => {}
        "probe/confirm" => {
            if c.execute("UPDATE host_probes SET confirmed=?,incident=0 WHERE host=? AND marker=? AND confirmed<issued",params![ts,h,field(v,"marker")?])?!=1{return Err(CONFLICT)}
            c.execute("UPDATE center_state SET revision=revision+1", [])?;
        }
        _ => return Err(BAD),
    }
    let marker: String = c.query_row("SELECT marker FROM host_probes WHERE host=?", [h], |r| {
        r.get(0)
    })?;
    Ok(json!({"marker":marker}))
}
