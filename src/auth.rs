use super::*;
use subtle::ConstantTimeEq;
pub fn session(c: &Connection, session: &str) -> Result<bool> {
    Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE key=? AND expires>? AND coalesce(delegation,'')='')",params![session,now()],|r|r.get(0))?)
}
pub fn actor(c: &Connection, key: &str, op: &str, v: &V) -> Result<String> {
    if let Some(a) = c
        .query_row(
            "SELECT name FROM mail_seats WHERE secret=? AND name NOT IN(SELECT box FROM archived_boxes)",
            [key],
            |r| r.get(0),
        )
        .optional()?
    {
        if c.query_row(
            "SELECT EXISTS(SELECT 1 FROM seat_instances WHERE seat=?)",
            [&a],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(Error(403, "SeatLeaseRequired"));
        }
        return Ok(a);
    }
    let (a,scopes):(String,i64)=c.query_row("SELECT seat,scopes FROM seat_instances i JOIN agents g ON g.name=i.seat WHERE i.secret=? AND g.key IS NOT NULL AND NOT EXISTS(SELECT 1 FROM archived_boxes WHERE box=i.seat) AND expires>? AND epoch=(SELECT max(epoch) FROM seat_instances WHERE seat=i.seat)",params![key,now()],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or(Error(401,"invalid or superseded credential"))?;
    let required = match op {
        "send" => {
            let reply = v["replyTo"].as_str().unwrap_or("");
            let external = v["to"].as_str().is_some_and(|s| s.contains('@'))
                || v["endpoint"].as_str().is_some_and(|s| !s.is_empty())
                || c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM route_meta WHERE id=? AND endpoint IS NOT NULL)",
                    [reply],
                    |r| r.get::<_, bool>(0),
                )?;
            let mut scope = if external { 4 } else { 2 };
            if !reply.is_empty()&&c.query_row("SELECT EXISTS(SELECT 1 FROM mail_receipts WHERE seat=? AND id=? AND state!='fyi')",[a.as_str(),reply],|r|r.get::<_,bool>(0))?{scope|=8}
            scope
        }
        "request" => 8,
        _ => 1,
    };
    if scopes & required != required {
        return Err(DENY);
    }
    Ok(a)
}
pub fn manage(c: &Connection, op: &str, v: &V) -> Result<V> {
    let seat = field(v, "seat")?;
    if seat == "operator" {
        return Err(DENY);
    }
    if op == "lease" {
        let runtime = field(v, "runtime")?;
        let scope = v["scopes"]
            .as_i64()
            .filter(|s| (1..=15).contains(s))
            .ok_or(BAD)?;
        let ttl = v["ttl"].as_i64().unwrap_or(900);
        if !(1..=86400).contains(&ttl) {
            return Err(BAD);
        }
        c.query_row(
            "SELECT 1 FROM agents WHERE name=? AND key IS NOT NULL",
            [seat],
            |_| Ok(()),
        )?;
        let epoch: i64 = c.query_row(
            "SELECT coalesce(max(epoch),-1)+1 FROM seat_instances WHERE seat=?",
            [seat],
            |r| r.get(0),
        )?;
        if epoch == 0 && v["authMode"] != "lease_only" {
            return Err(Error(
                409,
                "first lease requires authMode=lease_only and permanently disables static access",
            ));
        }
        if v.get("authMode").is_some() && v["authMode"] != "lease_only" {
            return Err(BAD);
        }
        if epoch == 0 {
            audit(c, "operator", "lease_only", seat)?;
        }
        // Replace a legacy digest before issuing the lease. Key-change triggers
        // invalidate prior grants and leases. Ordinary renewals skip the update.
        if c.execute(
            "UPDATE agents SET key=? WHERE name=? AND key IS NOT NULL AND key NOT GLOB 'managed:*'",
            params![format!("managed:{}", id()), seat],
        )? != 0
        {
            audit(c, "operator", "retire_static_key", seat)?;
        }
        let epoch = epoch.max(1);
        let credential = token();
        let iid = id();
        c.execute(
            "INSERT INTO seat_instances VALUES(?,?,?,?,?,?,?)",
            params![
                iid,
                seat,
                hash(&credential),
                runtime,
                epoch,
                scope,
                now() + 1000 * ttl
            ],
        )?;
        audit(c, "operator", "lease", &iid)?;
        return Ok(json!({"token":credential,"id":iid,"epoch":epoch,"authMode":"lease_only"}));
    }
    let id = field(v, "id")?;
    let rev = v["revision"].as_i64().ok_or(BAD)?;
    if c.execute("UPDATE ownership SET assignee='operator',revision=revision+1 WHERE seat=? AND id=? AND revision=? AND assignee=seat AND EXISTS(SELECT 1 FROM mail_receipts r WHERE r.id=ownership.id AND r.seat=ownership.seat AND state IN ('pending','accepted','deferred'))",params![seat,id,rev])?!=1{return Err(CONFLICT)}
    audit(c, "operator", "takeover", id)?;
    Ok(json!({"revision":rev+1}))
}
pub async fn login(db: Db, setup: bool, v: V) -> Result<Response> {
    static LIMIT: std::sync::Mutex<(i64, i64)> = std::sync::Mutex::new((0, 0));
    static GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let user = field(&v, "username")?.trim().to_string();
    let pass = v["password"].as_str().ok_or(BAD)?.to_owned();
    if user.len() > 64 || !(12..=256).contains(&pass.len()) {
        return Err(BAD);
    }
    if setup {
        let code = std::fs::read_to_string(db.dir.join("setup-code")).map_err(|_| CONFLICT)?;
        if !bool::from(
            hash(code.trim())
                .as_bytes()
                .ct_eq(hash(v["code"].as_str().ok_or(DENY)?.trim()).as_bytes()),
        ) {
            return Err(DENY);
        }
    }
    let permit = GATE.try_acquire().map_err(|_| Error(429, "try again"))?;
    {
        let mut count = LIMIT.lock().unwrap();
        if now() - count.0 > 60000 {
            *count = (now(), 0)
        }
        if count.1 >= 12 {
            return Err(Error(429, "try again later"));
        }
    }
    let saved = db
        .run(false, 0, move |c, _| {
            Ok(rows(c, "SELECT username,salt,password FROM owner", [])?
                .pop()
                .unwrap_or(V::Null))
        })
        .await?;
    if setup && !saved.is_null() {
        return Err(CONFLICT);
    }
    let salt = if setup {
        token()
    } else {
        saved["salt"].as_str().unwrap_or_default().to_string()
    };
    let (salt, encoded) = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut key = [0; 64];
        scrypt::scrypt(
            pass.as_bytes(),
            salt.as_bytes(),
            &scrypt::Params::new(14, 8, 1, 64).unwrap(),
            &mut key,
        )
        .unwrap();
        (salt, fingerprint::hex(&key))
    })
    .await
    .map_err(|_| BAD)?;
    if !setup
        && (!bool::from(
            encoded
                .as_bytes()
                .ct_eq(saved["password"].as_str().unwrap_or_default().as_bytes()),
        ) || saved["username"] != user)
    {
        LIMIT.lock().unwrap().1 += 1;
        return Err(Error(401, "invalid account or password"));
    }
    let raw = token();
    let key = hash(&raw);
    db.run(true, 0, move |c, _| {
        if setup {
            c.execute(
                "INSERT INTO owner VALUES(1,?,?,?,NULL)",
                params![user, salt, encoded],
            )?;
        } else {
            c.query_row(
                "SELECT 1 FROM owner WHERE username=? AND password=?",
                [user, encoded],
                |_| Ok(()),
            )?;
        }
        c.execute(
            "INSERT INTO sessions(key,expires) VALUES(?,?)",
            params![key, now() + 28800000],
        )?;
        Ok(V::Null)
    })
    .await?;
    if setup {
        let _ = std::fs::remove_file(db.dir.join("setup-code"));
    }
    Ok(cookie(&db, &raw, 28800))
}
pub fn cookie(db: &Db, raw: &str, age: i64) -> Response {
    let secure = if db.origin.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    (
        [(
            "set-cookie",
            format!("oai_session={raw}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{secure}"),
        )],
        Json(json!({"ok":true})),
    )
        .into_response()
}
