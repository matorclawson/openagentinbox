//! The unprivileged half of upgrading from Settings. It answers `/health` and `/api/updates` on
//! loopback, behind the same proxy as the daemon. It can only ask for a version: the request is a
//! file that a root unit reads with `apply`, which verifies the release itself.
use crate::{
    manifest::{self, Result},
    upgrade::{self, Options},
};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    body::{Bytes, Incoming},
    header::{CACHE_CONTROL, CONTENT_TYPE, COOKIE, ORIGIN},
    server::conn::http1,
    service::service_fn,
    Method, Request, Response, StatusCode,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    fs,
    io::{Read, Write},
    net::SocketAddr,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

pub struct Service {
    pub options: Options,
    pub listen: SocketAddr,
    /// The console's public origin: a change is accepted only from its pages.
    pub origin: String,
    pub spool: PathBuf,
}

type Reply = Response<Full<Bytes>>;

fn reply(status: StatusCode, body: Value) -> Reply {
    let mut response = Response::new(Full::new(Bytes::from(body.to_string())));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, "application/json".parse().unwrap());
    headers.insert(CACHE_CONTROL, "no-store".parse().unwrap());
    response
}

fn refused(status: StatusCode, why: &str) -> Reply {
    reply(status, json!({ "error": why }))
}

/// The session cookie, in the alphabet the daemon issues.
fn session<T>(request: &Request<T>) -> Option<String> {
    request
        .headers()
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| pair.trim().strip_prefix("oai_session="))
        .filter(|v| {
            (1..=256).contains(&v.len())
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .map(str::to_string)
}

fn health(service: &Service) -> Reply {
    let Ok(version) = upgrade::running(&service.options) else {
        return reply(StatusCode::SERVICE_UNAVAILABLE, json!({"status": "down"}));
    };
    let installed = upgrade::installed(&service.options).filter(|i| i["version"] == version);
    let of = |name: &str| installed.as_ref().map_or(Value::Null, |i| i[name].clone());
    reply(
        StatusCode::OK,
        json!({"status": "ok", "version": version, "commit": of("commit"), "released_at": of("released_at")}),
    )
}

/// Ask for `version`: one request at a time, taken by the root unit.
fn ask(service: &Service, body: &[u8]) -> Reply {
    let asked: Option<String> = serde_json::from_slice::<Value>(body)
        .ok()
        .filter(|v| v.as_object().is_some_and(|m| m.len() == 1))
        .and_then(|v| v["version"].as_str().map(str::to_string))
        .filter(|v| manifest::version(v) && v.len() <= 32);
    let Some(version) = asked else {
        return refused(StatusCode::BAD_REQUEST, "send {\"version\": \"X.Y.Z\"}");
    };
    match publish(&service.spool, &version) {
        Ok(()) => reply(StatusCode::ACCEPTED, json!({"requested": version})),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            refused(StatusCode::CONFLICT, "an upgrade is already requested")
        }
        Err(e) => {
            eprintln!(
                "openagentinbox-update: {}: {e}",
                service.spool.join("request").display()
            );
            refused(StatusCode::INTERNAL_SERVER_ERROR, "could not ask")
        }
    }
}

/// The request appears whole or not at all, and never replaces one already there.
fn publish(spool: &std::path::Path, version: &str) -> std::io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let draft = spool.join(format!(
        "draft.{}.{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    if fs::symlink_metadata(spool.join("claim")).is_ok() {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    let linked = fs::File::create(&draft)
        .and_then(|mut file| {
            file.write_all(version.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| fs::hard_link(&draft, spool.join("request")));
    let _ = fs::remove_file(&draft);
    linked
}

fn status(service: &Service) -> Reply {
    let last = upgrade::last(&service.options);
    let attempt = upgrade::attempt(&service.options);
    let history = upgrade::history(&service.options);
    let pending = ["request", "claim"]
        .iter()
        .any(|name| service.spool.join(name).exists());
    match upgrade::check(&service.options) {
        Ok(found) => {
            let mut body: Value = serde_json::from_str(&found).unwrap_or_default();
            body["last"] = last;
            body["attempt"] = attempt;
            body["history"] = history;
            body["pending"] = pending.into();
            reply(StatusCode::OK, body)
        }
        Err(why) => reply(
            StatusCode::BAD_GATEWAY,
            json!({"error": why, "last": last, "attempt": attempt, "history": history, "pending": pending}),
        ),
    }
}

async fn handle(service: Arc<Service>, request: Request<Incoming>) -> Reply {
    let get = request.method() == Method::GET;
    let post = request.method() == Method::POST;
    match request.uri().path() {
        "/health" if get => blocking(move || health(&service)).await,
        "/api/updates" if get || post => {
            let mut origins = request.headers().get_all(ORIGIN).iter();
            let same_origin = origins
                .next()
                .is_some_and(|o| o.as_bytes() == service.origin.as_bytes())
                && origins.next().is_none();
            if post && !same_origin {
                return refused(StatusCode::FORBIDDEN, "Invalid origin");
            }
            let Some(cookie) = session(&request) else {
                return refused(StatusCode::UNAUTHORIZED, "Sign in to continue");
            };
            let body = match Limited::new(request.into_body(), 256).collect().await {
                Ok(body) => body.to_bytes(),
                Err(_) => return refused(StatusCode::PAYLOAD_TOO_LARGE, "too large"),
            };
            blocking(
                move || match upgrade::signed_in(&service.options, &cookie) {
                    Ok(true) if post => ask(&service, &body),
                    Ok(true) => status(&service),
                    Ok(false) => refused(StatusCode::UNAUTHORIZED, "Sign in to continue"),
                    Err(_) => refused(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "the inbox is not answering",
                    ),
                },
            )
            .await
        }
        "/health" | "/api/updates" => refused(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed"),
        _ => refused(StatusCode::NOT_FOUND, "Not found"),
    }
}

async fn blocking(work: impl FnOnce() -> Reply + Send + 'static) -> Reply {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|_| refused(StatusCode::INTERNAL_SERVER_ERROR, "failed"))
}

pub fn serve(service: Service) -> Result<()> {
    if !service.listen.ip().is_loopback() {
        return Err("serve listens on loopback only".into());
    }
    if service.origin.is_empty() {
        return Err("serve needs --origin, the console's public origin".into());
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(4)
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind(service.listen)
            .await
            .map_err(|e| format!("{}: {e}", service.listen))?;
        // The address that was bound: with port 0 the system chose it.
        let bound = listener.local_addr().map_err(|e| e.to_string())?;
        println!("listening on {bound}");
        let service = Arc::new(service);
        loop {
            let (stream, _) = listener.accept().await.map_err(|e| e.to_string())?;
            let service = service.clone();
            tokio::spawn(async move {
                let answer = service_fn(move |request| {
                    let service = service.clone();
                    async move { Ok::<_, Infallible>(handle(service, request).await) }
                });
                let connection = http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(Duration::from_secs(5))
                    .serve_connection(TokioIo::new(stream), answer);
                let _ = tokio::time::timeout(Duration::from_secs(120), connection).await;
            });
        }
    })
}

/// The root unit's half: take the request and upgrade to exactly that version.
///
/// Who may cause this: whoever can write the spool, which is the service's account. It is trusted to
/// ask for any newer release signed with the release key, and for nothing else: not an older one, an
/// unsigned one, another address or another path. The owner's sign-in is checked by the service.
///
/// The request is claimed by renaming it, once no other update or installer is running, and the
/// claim stays until how it ended is recorded: another installer or an interruption does not lose
/// it, and the next `apply` takes it up again.
pub fn apply(mut options: Options, spool: &std::path::Path) -> Result<String> {
    let claim = spool.join("claim");
    let _lock = upgrade::wait_until_free(&options)?;
    if fs::symlink_metadata(&claim).is_err() {
        let request = spool.join("request");
        fs::rename(&request, &claim).map_err(|e| format!("{}: {e}", request.display()))?;
    }
    // The spool belongs to the service's user, so the file is untrusted: no link, a few bytes.
    let version = manifest::open(&claim)
        .and_then(|file| {
            let mut text = String::new();
            file.take(33)
                .read_to_string(&mut text)
                .map_err(|e| format!("{}: {e}", claim.display()))?;
            Ok(text)
        })
        .and_then(|text| {
            if text.len() <= 32 && manifest::version(&text) {
                Ok(text)
            } else {
                Err("the request is not a version".into())
            }
        });
    let release = || fs::remove_file(&claim).map_err(|e| format!("{}: {e}", claim.display()));
    let version = match version {
        Ok(version) => version,
        Err(why) => {
            release()?;
            return Err(why);
        }
    };
    upgrade::attempted(&options, &version, "running", None)?;
    options.to = Some(version.clone());
    let done = loop {
        let done = upgrade::update_locked(&options);
        match &done {
            // Another installer got in first: wait it out and try again, the claim kept.
            Err(why) if why == upgrade::INSTALLER_BUSY => upgrade::wait_for_installer(&options)?,
            _ => break done,
        }
    };
    let outcome = if done.is_ok() { "done" } else { "failed" };
    upgrade::attempted(&options, &version, outcome, done.as_ref().err())?;
    release()?;
    done
}
