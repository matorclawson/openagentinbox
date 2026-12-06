//! MCP over standard input and output. Only the framing is adapted: the server finds and runs tools.

use crate::{files::Profile, http::Http, json, Result};
use std::io::{BufRead, Write};

/// The longest frame forwarded to the server, newline excluded.
const MAX_FRAME: usize = 240_000;

/// One frame with its newline, and whether it was too long. A long frame is read to its end and
/// returned as its first MAX_FRAME bytes.
fn read_frame(input: &mut impl BufRead) -> Result<Option<(Vec<u8>, bool)>> {
    let mut frame = Vec::new();
    let mut oversized = false;
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            return Ok((!frame.is_empty()).then_some((frame, oversized)));
        }
        let newline = chunk.iter().position(|&c| c == b'\n');
        let used = newline.map_or(chunk.len(), |i| i + 1);
        if !oversized {
            frame.extend_from_slice(&chunk[..used]);
            if frame.len() - usize::from(frame.ends_with(b"\n")) > MAX_FRAME {
                frame.truncate(MAX_FRAME);
                oversized = true;
            }
        }
        input.consume(used);
        if newline.is_some() {
            return Ok(Some((frame, oversized)));
        }
    }
}

/// Space at both ends of bytes that are not valid text: the ASCII space characters, vertical tab and form feed included.
fn trim_bytes(b: &[u8]) -> &[u8] {
    let space = |c: &u8| matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
    let start = b.iter().position(|c| !space(c)).unwrap_or(b.len());
    let end = b.iter().rposition(|c| !space(c)).map_or(start, |i| i + 1);
    &b[start..end]
}

fn failure(out: &mut impl Write, id: Option<&[u8]>, code: i32, message: &str) -> Result<()> {
    let id = id.map_or_else(
        || "null".into(),
        |raw| String::from_utf8_lossy(&json::compact(raw)).into_owned(),
    );
    let error = json::object(&[
        ("code", code.to_string()),
        ("message", json::quote(message)),
    ]);
    writeln!(
        out,
        "{}",
        json::object(&[
            ("error", error),
            ("id", id),
            ("jsonrpc", json::quote("2.0"))
        ])
    )?;
    out.flush()?;
    Ok(())
}

pub fn serve(
    http: &Http,
    p: &Profile,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> Result<()> {
    while let Some((raw, oversized)) = read_frame(input)? {
        if oversized {
            failure(out, json::leading_id(&raw), -32600, "MCP frame too large")?;
            continue;
        }
        // Space outside the document, including space JSON itself does not allow, is dropped.
        let line = match std::str::from_utf8(&raw) {
            Ok(s) => s.trim().as_bytes(),
            Err(_) => trim_bytes(&raw),
        };
        if line.is_empty() {
            continue;
        }
        let members = json::members(line).ok_or("invalid MCP frame")?;
        let id = members
            .iter()
            .filter(|(key, _)| json::names(key, "id"))
            .map(|(_, raw)| *raw)
            .next_back();
        match http.mcp(p, line) {
            Err(e) => {
                if id.is_some() {
                    failure(out, id, -32000, &e.to_string())?;
                }
            }
            Ok(Some(answer)) => {
                out.write_all(&json::compact(&answer))?;
                out.write_all(b"\n")?;
                out.flush()?;
            }
            Ok(None) => {}
        }
    }
    Ok(())
}
