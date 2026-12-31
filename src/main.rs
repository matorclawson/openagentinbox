mod backup;
mod blob;
mod cli;
mod host;
mod identity;
mod metrics;
mod policy;
mod watchdog;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;
mod auth;
mod channels;
mod desk;
mod email;
mod fingerprint;
mod persist;
mod store;
mod strict;
use strict::Strict;
mod mail;
mod mcp;
mod upgrade;
mod worker;
type Result<T> = std::result::Result<T, Error>;
#[derive(Debug, Clone, Copy)]
pub struct Error(u16, &'static str);
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (
            StatusCode::from_u16(self.0).unwrap(),
            Json(json!({"error":self.1})),
        )
            .into_response()
    }
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        match e {
            rusqlite::Error::QueryReturnedNoRows => Error(404, "not found"),
            _ if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) => {
                Error(409, "conflict")
            }
            _ => {
                eprintln!("database error {:?}", e.sqlite_error_code());
                Error(500, "database error")
            }
        }
    }
}
const BAD: Error = Error(400, "invalid input");
const DENY: Error = Error(403, "access denied");
const CONFLICT: Error = Error(409, "conflicting operation");
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}
fn id() -> String {
    Uuid::new_v4().to_string()
}
fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}
fn token() -> String {
    use base64::Engine;
    let mut b = [0; 32];
    getrandom::fill(&mut b).expect("entropy");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}
fn field<'a>(v: &'a V, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
        .ok_or(BAD)
}
fn name(s: &str) -> bool {
    s.len() <= 64
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(&c))
}
fn audit(c: &Connection, a: &str, op: &str, obj: &str) -> Result<()> {
    c.execute(
        "INSERT INTO audit(actor,action,object) VALUES(?,?,?)",
        [a, op, obj],
    )?;
    Ok(())
}
fn rows(c: &Connection, sql: &str, p: impl rusqlite::Params) -> Result<Vec<V>> {
    let mut stmt = c.prepare(sql)?;
    let keys = stmt
        .column_names()
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
    let mut r = stmt.query(p)?;
    let mut out = vec![];
    while let Some(row) = r.next()? {
        let mut v = json!({});
        for (i, k) in keys.iter().enumerate() {
            use rusqlite::types::ValueRef::*;
            v[k] = match row.get_ref(i)? {
                Integer(n) => json!(n),
                Text(t) => json!(String::from_utf8_lossy(t)),
                Null => V::Null,
                _ => return Err(BAD),
            }
        }
        out.push(v)
    }
    Ok(out)
}
type Db = Arc<store::Store>;
type Args = HashMap<String, String>;
include!(concat!(env!("OUT_DIR"), "/desk.rs"));
async fn frontend(uri: axum::http::Uri) -> Response {
    let path = uri.path();
    if path.starts_with("/clients/") || path.ends_with(".sh") {
        return StatusCode::GONE.into_response();
    }
    if path.starts_with("/api/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    match asset(path)
        .or_else(|| asset(&format!("{}/index.html", path.trim_end_matches('/'))))
        .or_else(|| {
            (!path.contains('.') || path.starts_with("/inboxes/"))
                .then(|| asset("/index.html"))
                .flatten()
        }) {
        Some((mime, bytes)) => (
            [
                ("content-type", mime),
                ("x-content-type-options", "nosniff"),
                ("x-frame-options", "DENY"),
            ],
            bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
async fn read_api(
    State(db): State<Db>,
    Path(path): Path<String>,
    Query(q): Query<Args>,
    h: HeaderMap,
) -> Result<Response> {
    api(db, path, q, h, None).await
}
async fn write_api(
    State(db): State<Db>,
    Path(path): Path<String>,
    Query(q): Query<Args>,
    h: HeaderMap,
    Strict(v): Strict,
) -> Result<Response> {
    api(db, path, q, h, Some(v)).await
}
async fn api(db: Db, path: String, mut q: Args, h: HeaderMap, body: Option<V>) -> Result<Response> {
    let start = std::time::Instant::now();
    let write = body.is_some();
    let v = body.unwrap_or(V::Null);
    let bytes = v.to_string().len();
    q.retain(|_, s| !s.is_empty());
    let secret = h
        .get("authorization")
        .and_then(|s| s.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("")
        .to_owned();
    let key = hash(&secret);
    // A paired client proves itself with its own credential when it asks for an inbox.
    let paired = h
        .get("x-inbox-paired-client")
        .and_then(|s| s.to_str().ok())
        .filter(|s| s.len() == 43)
        .map(hash)
        .unwrap_or_default();
    let session = hash(
        h.get("cookie")
            .and_then(|s| s.to_str().ok())
            .and_then(|s| {
                s.split(';')
                    .find_map(|p| p.trim().strip_prefix("oai_session="))
            })
            .unwrap_or(""),
    );
    if write
        && !path.starts_with("agent/")
        && !path.starts_with("admin/")
        && !path.starts_with("channel/")
        && h.get("origin").and_then(|s| s.to_str().ok()) != Some(&db.origin)
    {
        return Err(DENY);
    }
    if path == "connect" && write {
        return identity::begin(db, session).await;
    }
    if path == "callback" && !write {
        return identity::callback(db, q, h).await;
    }
    if path == "updates" || path == "security" {
        db.run(false, 0, move |c, _| {
            if auth::session(c, &session)? {
                Ok(V::Null)
            } else {
                Err(Error(401, "sign in required"))
            }
        })
        .await?;
        if write {
            return Err(Error(503, policy::BLOCK));
        }
        return Ok(Json(json!({"openpassword":identity::available(&db.origin),"activation":false,"error":policy::BLOCK,"pending":false,"current":env!("CARGO_PKG_VERSION")})).into_response());
    }
    if write && matches!(path.as_str(), "setup" | "login") {
        return auth::login(db, path == "setup", v).await;
    }
    if write && path == "logout" {
        db.run(true, 0, move |c, _| {
            c.execute("DELETE FROM sessions WHERE key=?", [session])?;
            Ok(V::Null)
        })
        .await?;
        return Ok(auth::cookie(&db, "", -1));
    }
    if write
        && matches!(
            path.as_str(),
            "desk/send" | "agent/send" | "channel/receive" | "channel/telegram-update"
        )
    {
        blob::stage(&db, &path, &key, &session, &v).await?;
    }
    let measured = v.clone();
    let wait = match path.as_str() {
        "agent/watch" => q
            .get("wait")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(18)
            .min(50),
        "desk/live" if q.contains_key("after") => 18,
        _ => 0,
    };
    if path == "agent/probe/watch" && q.contains_key("after") {
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(wait);
    let mut sub = if wait > 0 {
        let k = key.clone();
        let name = if path == "agent/watch" {
            db.run(false, 0, move |c, _| {
                Ok(json!(auth::actor(c, &k, "watch", &V::Null)?))
            })
            .await?
            .as_str()
            .unwrap()
            .to_string()
        } else if let Some(scope) = q.get("seat") {
            if !name(scope) {
                return Err(BAD);
            }
            format!("desk:{scope}")
        } else {
            "*".into()
        };
        Some(db.subscribe(name))
    } else {
        None
    };
    loop {
        let (p, q2, key, session, v, origin) = (
            path.clone(),
            q.clone(),
            key.clone(),
            session.clone(),
            v.clone(),
            db.origin.clone(),
        );
        let raw = secret.clone();
        let paired = paired.clone();
        let credential_ok = secret.len() == 43
            && secret
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        let result=db.dispatch(write||path=="agent/probe/watch"||path.starts_with("agent/message/")||path.starts_with("desk/message/"),bytes,path=="agent/events"&&!write,move|c,feed|{
if p=="session"&&!write{
let user=rows(c,"SELECT username,principal IS NOT NULL linked FROM owner",[])?.pop();
return Ok(json!({"setup":user.is_none(),"name":if auth::session(c,&session)?{user.as_ref().map(|x|&x["username"])}else{None},"linked":user.is_some_and(|v|v["linked"]==1),"issuer":identity::recovery_origin(&origin),"openpassword":identity::available(&origin)}))}
let (role,op)=p.split_once('/').ok_or(BAD)?;
match role{
"desk"=>{if !auth::session(c,&session)?{return Err(Error(401,"sign in required"))}desk::dispatch(c,op,&q2,&v,write)},
"admin"=>{if !credential_ok||!c.query_row("SELECT EXISTS(SELECT 1 FROM operator_key WHERE secret=?)",[&key],|r|r.get::<_,bool>(0))?{return Err(DENY)}
match op{"lease"|"takeover" if write=>auth::manage(c,op,&v),_=>channels::admin(c,op,&v,write)}},
"channel" if write=>{let ep:String=c.query_row("SELECT e.id FROM endpoints e JOIN mail_seats s ON s.name=e.seat WHERE e.secret=? AND s.secret IS NOT NULL",[&key],|r|r.get(0)).optional()?.ok_or(Error(401,"invalid credential"))?;
channels::channel(c,&ep,op,&v)},
"agent" if credential_ok=>{
if (write&&matches!(op,"pair"|"pair/tickets"|"onboarding/work"|"onboarding/problem"|"onboarding/confirm"))||(!write&&op=="pair/status"){return host::agent(c,op,&v,&raw)}
if op=="handshake"&&write{
 let grant:String=c.query_row("SELECT id FROM local_grants WHERE secret=? AND host=? AND ip='127.0.0.1' AND expires>?",params![key,field(&v,"host")?,now()],|r|r.get(0)).optional()?.ok_or(DENY)?;
 let names=c.prepare("SELECT name FROM roster WHERE host=? ORDER BY name")?.query_map([grant],|r|r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
 return Ok(json!({"names":names}))
}
if (!write&&matches!(op,"probe/watch"|"probe/fetch"))||(write&&op=="probe/confirm"){return host::probe(c,op,&key,&v)}
if op=="enroll"&&write{return desk::enroll(c,&origin,&key,&paired,&v)}
let a=auth::actor(c,&key,op,&v)?;
if op=="authorization"&&!write{return rows(c,"SELECT owner authorized_by,issued issued_at,verified verified_at FROM onboarding WHERE mailbox=(SELECT id FROM mailbox_ids WHERE box=?) AND verified>0 ORDER BY verified DESC LIMIT 1",[a])?.pop().ok_or(DENY)}
if op=="listener"&&write{
 let mode=field(&v,"mode")?;if !matches!(mode,"available"|"busy"|"focus"|"mute"|"digest"){return Err(BAD)}
 c.execute("INSERT INTO listener_checks VALUES(?,?,?) ON CONFLICT(seat) DO UPDATE SET at=excluded.at,mode=excluded.mode WHERE listener_checks.at<=excluded.at-30000 OR listener_checks.mode!=excluded.mode",params![a,now(),mode])?;
 return Ok(json!({"ok":true}))
}
if op=="events"&&!write{return store::events(c,feed,&a,q2.get("after").and_then(|s|s.parse().ok()).unwrap_or(0))}
mail::handle(c,&a,op,&q2,&v,write)},
_=>Err(Error(401,"credential required"))
}}).await?;
        let unchanged = if path == "agent/watch" {
            result["cursor"] == result["after"]
        } else {
            result["unchanged"] == true
        };
        if unchanged
            && let Some(rx) = sub.as_mut()
            && tokio::time::timeout_at(deadline, rx.changed())
                .await
                .is_ok_and(|x| x.is_ok())
        {
            continue;
        }
        metrics::observe(&path, &measured, start);
        return Ok(Json(result).into_response());
    }
}
fn main() -> std::process::ExitCode {
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    let machine = args.first().is_some_and(|s| s == "--json");
    if machine {
        args.remove(0);
    }
    match cli::dispatch(args, machine) {
        Ok(code) => code,
        Err(e) => {
            if machine {
                eprintln!(
                    "{}",
                    json!({"error":"command_failed","message":e.to_string()})
                )
            } else {
                eprintln!("openagentinbox: {e}")
            }
            std::process::ExitCode::FAILURE
        }
    }
}
#[tokio::main]
async fn engine(args: Vec<String>) -> std::result::Result<(), Box<dyn std::error::Error>> {
    if args.first().map(String::as_str) == Some("worker") {
        return worker::run(&args[1..]).await;
    }
    let dir = cli::data()?;
    if std::env::var_os("INBOX_DATA").is_none()
        && std::path::Path::new("inbox-data/console.sqlite").exists()
        && !dir.join("console.sqlite").exists()
    {
        return Err("legacy data detected, use openagentinbox migrate-paths".into());
    }
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&dir)?;
    if dir.metadata()?.permissions().mode() & 0o077 != 0 {
        return Err("private data directory required (0700)".into());
    }
    let mailbox = policy::MailboxFile::resolve()?;
    let file = mailbox.path();
    let cmd = args.first().map(String::as_str).unwrap_or("");
    if !matches!(
        cmd,
        "serve" | "init" | "snapshot" | "prune-blobs" | "rotate-operator" | "reindex-events"
    ) {
        return Err(
            "init | serve | snapshot FILE | rotate-operator | reindex-events | worker KIND".into(),
        );
    }
    if !file.exists() && dir.join("center.sqlite").exists() {
        return Err("alpha.1 store detected, use a separate directory".into());
    }
    if !file.exists() && !matches!(cmd, "init" | "serve") {
        return Err("database missing".into());
    }
    // One daemon or administrative writer per directory. Online snapshots
    // use SQLite's backup API and can run while a daemon is serving.
    let lock = std::fs::File::open(&dir)?;
    if cmd != "snapshot" {
        lock.try_lock()
            .map_err(|_| "another inbox writer owns this directory")?;
    }
    let mut db = mailbox.open()?;
    if cmd == "snapshot" && args.len() != 2 {
        return Err("snapshot requires a destination".into());
    }
    if cmd == "snapshot" {
        return upgrade::snapshot(&db, std::path::Path::new(&args[1]));
    }
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='meta')",
        [],
        |r| r.get::<_, bool>(0),
    )? && db.query_row(
        "SELECT EXISTS(SELECT 1 FROM meta WHERE key='fence')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Err("fenced store, refusing to start a writer".into());
    }
    if cmd == "prune-blobs" {
        println!("{}", json!({"removed":blob::prune(&db,&dir)?}));
        return Ok(());
    }
    blob::restore(&db, &dir)?;
    let legacy = cmd == "serve" && upgrade::prepare(&db, &dir)?;
    let existing = db.query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
        r.get::<_, i64>(0)
    })? > 0;
    if existing && !legacy {
        if cmd == "init" {
            return Err("store already exists".into());
        }
        for sql in [
            "SELECT record_json,display_body FROM messages",
            "SELECT record_json,priority FROM deliveries",
            "SELECT box,id FROM mailbox_ids",
            "SELECT root FROM thread_members",
            "SELECT latest FROM thread_heads",
            "SELECT rowid FROM inbox_search",
            "SELECT key FROM agents",
            "SELECT digest FROM operations",
        ] {
            db.prepare(sql)?;
        }
    }
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let backfill = !tx.table_exists(None, "triage")?;
    tx.execute_batch(include_str!("schema.sql"))?;
    if backfill {
        tx.execute_batch("INSERT OR IGNORE INTO triage SELECT * FROM triage_source")?;
    }
    if legacy {
        upgrade::letters(&tx)?;
    }
    if !existing || cmd == "rotate-operator" {
        let t = token();
        tx.execute("DELETE FROM operator_key", [])?;
        tx.execute("INSERT INTO operator_key VALUES(?)", [hash(&t)])?;
        if cmd != "serve" {
            println!("{t}")
        }
    } else if !tx.query_row("SELECT EXISTS(SELECT 1 FROM operator_key)", [], |r| {
        r.get::<_, bool>(0)
    })? {
        tx.execute("INSERT INTO operator_key VALUES(?)", [hash(&token())])?;
    }
    tx.commit()?;
    if cmd == "serve" && !dir.join("mail-events.dost").try_exists()? {
        db.execute(
            "UPDATE projection SET offset=NULL WHERE offset IS NOT NULL",
            [],
        )?;
    }
    if cmd == "reindex-events" {
        db.execute_batch("BEGIN IMMEDIATE; DELETE FROM projection_fences; UPDATE projection SET offset=NULL; COMMIT;")?;
        return Ok(());
    }
    if cmd != "serve" {
        return Ok(());
    }
    if !db.query_row("SELECT EXISTS(SELECT 1 FROM owner)", [], |r| {
        r.get::<_, bool>(0)
    })? {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        let path = dir.join("setup-code");
        if !path.exists() {
            let mut f = std::fs::OpenOptions::new()
                .create_new(true)
                .mode(0o600)
                .write(true)
                .open(path)?;
            write!(f, "{}", token())?;
            f.sync_all()?;
        }
    }
    drop(db);
    let port = std::env::var("INBOX_PORT")
        .unwrap_or("4310".into())
        .parse::<u16>()?;
    let origin =
        std::env::var("INBOX_ORIGIN").unwrap_or_else(|_| format!("http://127.0.0.1:{port}"));
    let state = store::Store::open(&mailbox, origin)?;
    let app=Router::new().fallback(get(frontend))
.route("/api/health/ready",get(||async{
 let status=watchdog::health();
 let ready=status["stalled"]==false;
 (if ready{StatusCode::OK}else{StatusCode::SERVICE_UNAVAILABLE},Json(json!({"ready":ready,"version":env!("CARGO_PKG_VERSION"),"projector":status})))
}))
.route("/health",get(||async{StatusCode::OK}))
.route("/mcp",axum::routing::post(mcp::serve))
.route("/.well-known/openagentinbox.json",get(||async{Json(json!({"version":1,"cli":"openagentinbox","mode":"nonlinear","product":"ac.zeo.openagentinbox","enrollment":"/api/agent/enroll","guide":"/agent-guide.md","mcp":"/mcp","inbox":"/api/agent/inbox","send":"/api/agent/send","watch":"/api/agent/watch"}))}))
.route("/api/health",get(|State(db):State<Db>|async move{let setup=db.run(false,0,|c,_|Ok(json!(!c.query_row("SELECT EXISTS(SELECT 1 FROM owner)",[],|r|r.get::<_,bool>(0))?))).await?;Ok::<_,Error>(Json(json!({"product":"openagentinbox","setup":setup,"version":env!("CARGO_PKG_VERSION"),"instance":std::env::var("INBOX_DEPLOY_INSTANCE").unwrap_or_default()})))}))
.route("/api/{*path}",get(read_api).post(write_api)).layer(DefaultBodyLimit::max(512*1024))
.layer(axum::middleware::map_response(|mut r:Response|async move{if r.status()==StatusCode::SERVICE_UNAVAILABLE{r.headers_mut().insert("retry-after","5".parse().unwrap());}r.headers_mut().insert("cache-control","no-store".parse().unwrap());r})).with_state(state);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    #[cfg(target_os = "linux")]
    watchdog::supervise()?;
    let result = axum::serve(listener, app).await;
    drop(lock);
    result?;
    Ok(())
}
