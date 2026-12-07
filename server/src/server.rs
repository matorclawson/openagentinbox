//! The HTTP side: routes, the daemon's headers and its answers for what is missing, refused or not served.

use crate::config::{Config, Result, VERSION};
use crate::{json, store::Store};
use http_body_util::Full;
use hyper::body::{Bytes, Incoming};
use hyper::header::{HeaderValue, ALLOW, AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;

struct State {
    store: Store,
    instance: String,
}

type Reply = Response<Full<Bytes>>;

/// What the daemon sends on every answer.
fn finish(mut r: Reply) -> Reply {
    let h = r.headers_mut();
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert("x-frame-options", HeaderValue::from_static("DENY"));
    r
}

fn text(status: StatusCode, body: &str) -> Reply {
    let mut r = Response::new(Full::new(Bytes::from(format!("{body}\n"))));
    *r.status_mut() = status;
    r.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    finish(r)
}

/// An agent API answer: JSON ended by a newline, never cached.
fn api(status: StatusCode, body: String) -> Reply {
    let mut r = Response::new(Full::new(Bytes::from(body + "\n")));
    *r.status_mut() = status;
    let h = r.headers_mut();
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    finish(r)
}

fn failure(status: StatusCode, message: &str) -> Reply {
    api(status, json::object(&[("error", json::quote(message))]))
}

/// A refusal with a closed code, which a caller can act on without reading the text.
fn refusal(status: StatusCode, code: &str, message: &str) -> Reply {
    api(
        status,
        json::object(&[("code", json::quote(code)), ("error", json::quote(message))]),
    )
}

fn unavailable() -> Reply {
    failure(StatusCode::SERVICE_UNAVAILABLE, "Service unavailable")
}

fn health(state: &State) -> Reply {
    let owners = state.store.open().ok().and_then(|c| {
        c.query_row("SELECT count(*) FROM owner", [], |r| r.get::<_, i64>(0))
            .ok()
    });
    let Some(owners) = owners else {
        return text(StatusCode::SERVICE_UNAVAILABLE, "store unavailable");
    };
    let mut reply = api(
        StatusCode::OK,
        json::object(&[
            ("product", json::quote("openagentinbox")),
            ("version", json::quote(VERSION.trim())),
            ("instance", json::quote(&state.instance)),
            ("setup", (owners == 0).to_string()),
        ]),
    );
    // The daemon's health answer is not marked as an agent API answer, but it is never cached either.
    reply
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    reply
}

/// The agent whose credential the request carries, and a connection to read for it.
fn actor(
    state: &State,
    request: &Request<Incoming>,
) -> std::result::Result<(rusqlite::Connection, String), Box<Reply>> {
    let bearer = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    let Ok(c) = state.store.open() else {
        return Err(Box::new(unavailable()));
    };
    match state.store.agent(&c, bearer) {
        Ok(Some(name)) => Ok((c, name)),
        Ok(None) => Err(Box::new(failure(
            StatusCode::UNAUTHORIZED,
            "Invalid agent credential",
        ))),
        Err(_) => Err(Box::new(unavailable())),
    }
}

fn whoami(state: &State, request: &Request<Incoming>) -> Reply {
    let (c, name) = match actor(state, request) {
        Ok(found) => found,
        Err(reply) => return *reply,
    };
    // A store with a mail domain adds an address to this answer; that is not carried over yet.
    match c.query_row(
        "SELECT count(*) FROM mail_defaults WHERE domain<>''",
        [],
        |r| r.get::<_, i64>(0),
    ) {
        Ok(0) => {}
        Ok(_) => return unavailable(),
        // No such table: no domain was ever set.
        Err(rusqlite::Error::SqliteFailure(_, Some(m))) if m.contains("no such table") => {}
        Err(_) => return unavailable(),
    }
    let identity = c.query_row(
        "SELECT id,address FROM mailbox_ids JOIN addresses USING(box) WHERE box=? AND current=1",
        [&name],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    );
    match identity {
        Ok((id, address)) => api(
            StatusCode::OK,
            json::object(&[
                ("mailbox_id", json::quote(&id)),
                ("name", json::quote(&address)),
                ("original_address", json::quote(&name)),
            ]),
        ),
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            failure(StatusCode::NOT_FOUND, "Unknown record")
        }
        Err(_) => unavailable(),
    }
}

/// A path segment with its %XX escapes undone, or None if one is not valid.
fn unescape(segment: &str) -> Option<String> {
    let b = segment.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn peek(state: &State, request: &Request<Incoming>, raw: &str) -> Reply {
    let Some(id) = unescape(raw) else {
        return text(StatusCode::BAD_REQUEST, "400 Bad Request");
    };
    let (c, name) = match actor(state, request) {
        Ok(found) => found,
        Err(reply) => return *reply,
    };
    if id.len() > 256 {
        return failure(StatusCode::BAD_REQUEST, "Invalid ID");
    }
    match crate::peek::peek(&c, &name, &id) {
        Ok(Some(message)) => api(StatusCode::OK, message),
        Ok(None) => refusal(StatusCode::NOT_FOUND, "not_found", "Unknown record"),
        Err(_) => unavailable(),
    }
}

/// The query string as names and values, with %XX and `+` undone.
fn pairs(query: &str) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    for part in query.split('&').filter(|p| !p.is_empty()) {
        let (name, value) = part.split_once('=').unwrap_or((part, ""));
        out.push((
            unescape(&name.replace('+', " "))?,
            unescape(&value.replace('+', " "))?,
        ));
    }
    Some(out)
}

fn export(state: &State, request: &Request<Incoming>) -> Reply {
    let (c, name) = match actor(state, request) {
        Ok(found) => found,
        Err(reply) => return *reply,
    };
    let Some(given) = pairs(request.uri().query().unwrap_or("")) else {
        return refusal(StatusCode::BAD_REQUEST, "invalid_fields", "Invalid query");
    };
    let Ok(newest) = crate::export::newest(&c) else {
        return unavailable();
    };
    let query = match crate::export::Query::parse(&given, newest) {
        Ok(query) => query,
        Err(crate::export::Refused::Cursor) => {
            return refusal(StatusCode::BAD_REQUEST, "invalid_cursor", "Invalid cursor")
        }
        Err(crate::export::Refused::Fields) => {
            return refusal(StatusCode::BAD_REQUEST, "invalid_fields", "Invalid fields")
        }
    };
    match crate::export::page(&c, &name, &query) {
        Ok(page) => api(StatusCode::OK, page),
        Err(_) => unavailable(),
    }
}

fn handle(state: &State, request: Request<Incoming>) -> Reply {
    let path = request.uri().path().to_string();
    let message = path
        .strip_prefix("/api/agent/peek/")
        .filter(|id| !id.is_empty() && !id.contains('/'));
    let known = matches!(
        path.as_str(),
        "/api/health" | "/api/agent/whoami" | "/api/agent/export"
    ) || message.is_some();
    if !known {
        return text(StatusCode::NOT_FOUND, "404 page not found");
    }
    if request.method() != Method::GET && request.method() != Method::HEAD {
        let mut r = text(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed");
        r.headers_mut()
            .insert(ALLOW, HeaderValue::from_static("GET, HEAD"));
        return r;
    }
    match (path.as_str(), message) {
        (_, Some(raw)) => peek(state, &request, raw),
        ("/api/health", _) => health(state),
        ("/api/agent/export", _) => export(state, &request),
        _ => whoami(state, &request),
    }
}

pub fn serve(config: Config, store: Store) -> Result<()> {
    let state = Arc::new(State {
        store,
        instance: config.instance,
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let listener = TcpListener::bind((config.listen.as_str(), config.port)).await?;
        loop {
            let (stream, _) = listener.accept().await?;
            let state = state.clone();
            tokio::spawn(async move {
                let service = service_fn(move |request| {
                    let state = state.clone();
                    async move { Ok::<_, Infallible>(handle(&state, request)) }
                });
                let _ = http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(Duration::from_secs(5))
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    })
}
