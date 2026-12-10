//! Requests to the one server a profile names. Redirects are never followed and no proxy is used.

use crate::{files::Profile, json, Error, Result};
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::header::{
    HeaderValue, ACCEPT, ACCEPT_ENCODING, AUTHORIZATION, CONTENT_ENCODING, CONTENT_TYPE, USER_AGENT,
};
use hyper::{Method, Request};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::client::legacy::{connect::HttpConnector, Client as Pool};
use hyper_util::rt::TokioExecutor;
use std::cell::Cell;
use std::io::Read;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(60);

/// The server answered, but not with success.
#[derive(Debug)]
pub struct Remote {
    pub status: u16,
    pub body: String,
}

impl std::fmt::Display for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "HTTP {}: {}", self.status, self.body)
    }
}

impl std::error::Error for Remote {}

pub fn status_of(e: &Error) -> Option<u16> {
    e.downcast_ref::<Remote>().map(|r| r.status)
}

pub struct Http {
    timeout: Cell<Duration>,
    runtime: tokio::runtime::Runtime,
    pool: Pool<HttpsConnector<HttpConnector>, Full<Bytes>>,
}

impl Http {
    pub fn new() -> Result<Self> {
        // The ring provider offers no post-quantum key exchange; that is accepted for now.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let mut roots = rustls::RootCertStore::empty();
        // A machine with no certificate store can still reach a server on itself.
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        let tls = rustls::ClientConfig::builder_with_provider(provider.into())
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let connector = HttpsConnectorBuilder::new()
            .with_tls_config(tls)
            .https_or_http()
            .enable_all_versions()
            .build();
        Ok(Http {
            timeout: Cell::new(TIMEOUT),
            runtime: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?,
            pool: Pool::builder(TokioExecutor::new()).build(connector),
        })
    }

    /// How long each later request may take, in place of the usual minute.
    pub fn limit(&self, d: Duration) {
        self.timeout.set(d);
    }

    /// The status and at most `limit` bytes of the answer.
    fn send(
        &self,
        request: Request<Full<Bytes>>,
        limit: usize,
        wanted: fn(u16) -> bool,
    ) -> Result<(u16, Vec<u8>)> {
        self.runtime.block_on(async {
            tokio::time::timeout(self.timeout.get(), async {
                let answer = self.pool.request(request).await?;
                let status = answer.status().as_u16();
                if !wanted(status) {
                    return Ok::<_, Error>((status, Vec::new()));
                }
                let gzip = answer
                    .headers()
                    .get(CONTENT_ENCODING)
                    .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"gzip"));
                let mut body = answer.into_body();
                let mut raw = Vec::new();
                // A compressed answer is held a little past the limit so that it can be opened.
                let held = if gzip { limit + (1 << 20) } else { limit };
                while raw.len() < held {
                    let Some(frame) = body.frame().await else {
                        break;
                    };
                    if let Ok(data) = frame?.into_data() {
                        raw.extend_from_slice(&data);
                    }
                }
                if gzip {
                    let mut opened = Vec::new();
                    flate2::read::MultiGzDecoder::new(&raw[..])
                        .take(limit as u64)
                        .read_to_end(&mut opened)?;
                    raw = opened;
                }
                raw.truncate(limit);
                Ok::<_, Error>((status, raw))
            })
            .await
            .map_err(|_| "request timed out")?
        })
    }

    fn build(
        method: Method,
        url: String,
        token: Option<&str>,
    ) -> Result<hyper::http::request::Builder> {
        let mut request = Request::builder()
            .method(method)
            .uri(url)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT_ENCODING, "gzip")
            .header(USER_AGENT, "openagentinbox-client");
        if let Some(token) = token {
            request = request.header(
                AUTHORIZATION,
                HeaderValue::from_bytes(format!("Bearer {token}").as_bytes())?,
            );
        }
        Ok(request)
    }

    /// One call of the agent API: a GET without a body, a POST with one. The answer is the server's
    /// own bytes, which are valid JSON.
    pub fn api(
        &self,
        p: &Profile,
        route: &str,
        body: Option<String>,
        paired: Option<&str>,
    ) -> Result<Vec<u8>> {
        let method = if body.is_some() {
            Method::POST
        } else {
            Method::GET
        };
        let url = format!("{}/api/agent/{route}", p.origin);
        // An export page always carries its first item, whatever that item weighs: a body of 1 MiB,
        // the most a store admits, is six times that once every byte is escaped.
        let limit = match route.split('?').next() {
            Some("export") => 8 << 20,
            _ => 2 << 20,
        };
        let token = (!p.token.is_empty()).then_some(p.token.as_str());
        let data = body.unwrap_or_default().into_bytes();
        let mut request = Self::build(method, url, token)?;
        if let Some(paired) = paired {
            request = request.header(
                "X-Inbox-Paired-Client",
                HeaderValue::from_bytes(paired.as_bytes())?,
            );
        }
        let (status, answer) = self.send(request.body(Full::new(data.into()))?, limit, |_| true)?;
        if status != 200 {
            let body = String::from_utf8_lossy(&answer).trim().to_string();
            return Err(Box::new(Remote { status, body }));
        }
        if !json::valid(&answer) {
            return Err("invalid JSON response".into());
        }
        Ok(answer)
    }

    /// One call of the admin API: a POST authorized by an OpenPassword delegation presented as the bearer.
    pub fn admin(
        &self,
        origin: &str,
        route: &str,
        delegation: &str,
        body: String,
    ) -> Result<Vec<u8>> {
        let url = format!("{origin}/api/admin/{route}");
        let request = Self::build(Method::POST, url, Some(delegation))?;
        let data = body.into_bytes();
        let (status, answer) =
            self.send(request.body(Full::new(data.into()))?, 2 << 20, |_| true)?;
        if status != 200 {
            let body = String::from_utf8_lossy(&answer).trim().to_string();
            return Err(Box::new(Remote { status, body }));
        }
        if !json::valid(&answer) {
            return Err("invalid JSON response".into());
        }
        Ok(answer)
    }

    /// One MCP frame forwarded. None when the server accepted it and has nothing to say.
    pub fn mcp(&self, p: &Profile, frame: &[u8]) -> Result<Option<Vec<u8>>> {
        const LIMIT: usize = 8 << 20;
        let request = Self::build(Method::POST, format!("{}/mcp", p.origin), Some(&p.token))?
            .header(ACCEPT, "application/json, text/event-stream")
            .body(Full::new(Bytes::copy_from_slice(frame)))?;
        let (status, answer) = self
            .send(request, LIMIT + 1, |status| status == 200)
            .map_err(|_| "inbox connection failed")?;
        match status {
            202 => Ok(None),
            200 if answer.len() <= LIMIT && json::valid(&answer) => Ok(Some(answer)),
            200 => Err("invalid or oversized inbox response".into()),
            other => Err(format!("inbox HTTP {other}").into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn every_member_of_an_answer_is_read() {
        let mut two = gzip(b"{\"a\":");
        two.extend(gzip(b"1}"));
        let mut opened = Vec::new();
        flate2::read::MultiGzDecoder::new(&two[..])
            .read_to_end(&mut opened)
            .unwrap();
        assert_eq!(opened, b"{\"a\":1}");
    }

    #[test]
    fn bytes_after_the_last_member_are_refused() {
        let mut bad = gzip(b"{}");
        bad.extend(b"junk");
        let mut opened = Vec::new();
        assert!(flate2::read::MultiGzDecoder::new(&bad[..])
            .read_to_end(&mut opened)
            .is_err());
    }
}
