use crate::{decode, Page, MAX_RESPONSE_BYTES};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Read, Write};

// Every byte of a legal body can take up to six bytes as a JSON string escape.
// Reserve space for the operation, request fields, and framing whitespace.
const MAX_FRAME_BYTES: usize = 6 * MAX_RESPONSE_BYTES + 256;

#[derive(Deserialize)]
struct Request {
    op: String,
    status: Option<u16>,
    body: Option<String>,
    limit: Option<usize>,
    offset: Option<u64>,
}

#[derive(Serialize)]
struct Reply {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Page>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'static str>,
}

impl Reply {
    fn refused(code: &'static str) -> Self {
        Self {
            ok: false,
            result: None,
            error: Some(code),
        }
    }
}

fn handle(frame: &[u8]) -> Reply {
    let request = std::str::from_utf8(frame)
        .ok()
        .and_then(|line| serde_json::from_str::<Request>(line).ok());
    let Some(request) = request else {
        return Reply::refused("invalid");
    };
    let result = match (request.op.as_str(), request.status, request.body) {
        ("close", _, _) => None,
        ("integrations_telegram_update_page", Some(status), Some(body)) => Some(decode(
            status,
            &body,
            request.limit.unwrap_or(100),
            request.offset,
        )),
        _ => return Reply::refused("invalid"),
    };
    Reply {
        ok: true,
        result,
        error: None,
    }
}

pub fn run() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::BufWriter::new(io::stdout().lock());
    let mut frame = Vec::with_capacity(MAX_FRAME_BYTES + 1);
    loop {
        frame.clear();
        if (&mut input)
            .take((MAX_FRAME_BYTES + 1) as u64)
            .read_until(b'\n', &mut frame)?
            == 0
        {
            return Ok(());
        }

        let reply = if frame.len() > MAX_FRAME_BYTES && !frame.ends_with(b"\n") {
            input.skip_until(b'\n')?;
            Reply::refused("frame_too_large")
        } else {
            handle(&frame)
        };
        serde_json::to_writer(&mut output, &reply)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::handle;

    #[test]
    fn a_bad_frame_does_not_poison_the_next() {
        for bad in [&b"{\n"[..], b"\xff\n", b"{\"op\":\"nope\"}\n"] {
            assert_eq!(handle(bad).error, Some("invalid"));
            assert!(handle(b"{\"op\":\"close\"}\n").ok);
        }
    }
}
