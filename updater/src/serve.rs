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
    sync::Arc,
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
    let path = service.spool.join("request");
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path);
    match file.and_then(|mut f| f.write_all(version.as_bytes())) {
        Ok(()) => reply(StatusCode::ACCEPTED, json!({"requested": version})),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            refused(StatusCode::CONFLICT, "an upgrade is already requested")
        }
        Err(e) => {
            eprintln!("openagentinbox-update: {}: {e}", path.display());
            refused(StatusCode::INTERNAL_SERVER_ERROR, "could not ask")
        }
    }
}

fn status(service: &Service) -> Reply {
    let last = upgrade::last(&service.options);
    let pending = service.spool.join("request").exists();
    match upgrade::check(&service.options) {
        Ok(found) => {
            let mut body: Value = serde_json::from_str(&found).unwrap_or_default();
            body["last"] = last;
            body["pending"] = pending.into();
            reply(StatusCode::OK, body)
        }
        Err(why) => reply(
            StatusCode::BAD_GATEWAY,
            json!({"error": why, "last": last, "pending": pending}),
        ),
    }
}

async fn handle(service: Arc<Service>, request: Request<Incoming>) -> Reply {
    let get = request.method() == Method::GET;
    let post = request.method() == Method::POST;
    match request.uri().path() {
        "/health" if get => blocking(move || health(&service)).await,
        "/api/updates" if get || post => {
            let same_origin = request
                .headers()
                .get(ORIGIN)
                .is_some_and(|o| o.as_bytes() == service.origin.as_bytes());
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
        println!("listening on {}", service.listen);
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
pub fn apply(mut options: Options, spool: &std::path::Path) -> Result<String> {
    let path = spool.join("request");
    // The spool belongs to the service's user, so the file is untrusted: no link, a few bytes.
    let read = manifest::open(&path).and_then(|file| {
        let mut text = String::new();
        file.take(33)
            .read_to_string(&mut text)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(text)
    });
    let removed = fs::remove_file(&path);
    let version = read?;
    removed.map_err(|e| format!("{}: {e}", path.display()))?;
    if version.len() > 32 || !manifest::version(&version) {
        return Err("the request is not a version".into());
    }
    options.to = Some(version);
    upgrade::update(&options)
}
