// A restricted, single-recipient MTA pipe. Reject unsupported formats before
// recording anything. Routing uses trusted envelope metadata, never headers.
use super::*;
use mail_parser::{MessageParser, MimeHeaders};
pub fn parse(
    raw: &[u8],
    sender: &str,
    recipient: &str,
    event: &str,
) -> std::result::Result<V, &'static str> {
    if raw.len() > 180000 || !channels::valid("email", sender, false) || event.is_empty() {
        return Err("invalid envelope or size");
    }
    if !channels::valid("email", recipient, true)
        || raw.contains(&0)
        || raw
            .iter()
            .enumerate()
            .any(|(i, b)| *b == b'\r' && raw.get(i + 1) != Some(&b'\n'))
    {
        return Err("invalid envelope or line break");
    }
    let message = MessageParser::default()
        .parse(raw)
        .ok_or("malformed message")?;
    let root = message.root_part();
    if root.offset_body > 32768
        || message.parts.len() != 1
        || root.is_encoding_problem
        || message.attachment_count() != 0
    {
        return Err("single clean text part required");
    }
    for name in [
        "Subject",
        "Content-Type",
        "Content-Transfer-Encoding",
        "Content-Disposition",
        "In-Reply-To",
    ] {
        if message.header_values(name).count() > 1 {
            return Err("ambiguous field");
        }
    }
    if message.content_type().is_some_and(|ct| {
        !ct.ctype().eq_ignore_ascii_case("text")
            || !ct
                .subtype()
                .is_some_and(|s| s.eq_ignore_ascii_case("plain"))
    }) || message
        .content_disposition()
        .is_some_and(|d| !d.ctype().eq_ignore_ascii_case("inline"))
    {
        return Err("single inline text/plain part required");
    }
    let body = message.body_text(0).ok_or("missing text")?;
    let subject = message.subject().unwrap_or("(no subject)");
    if subject.contains(['\r', '\n', '\0']) || body.contains('\0') {
        return Err("invalid content");
    }
    let mut v = json!({"event":event,"to":recipient,"from":sender,"body":body,"subject":subject});
    if let Some((id, domain)) = message
        .in_reply_to()
        .as_text()
        .and_then(|s| s.split_once('@'))
    {
        if recipient.split_once('@').map(|p| p.1) == Some(domain) && Uuid::parse_str(id).is_ok() {
            v["replyTo"] = json!(id)
        }
    }
    Ok(v)
}
pub fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 160
        && !s.starts_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._ -".contains(&b))
}

#[test]
fn mime_boundary() {
    let decode = |raw: &[u8]| parse(raw, "a@example.org", "b@example.org", "id");
    let v=decode(b"Subject: =?UTF-8?B?Y2Fmw6k=?=\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\na=3Db").unwrap();
    assert_eq!(v["subject"], "café");
    assert_eq!(v["body"], "a=b");
    for raw in [
        "Subject: a\r\nSubject: b\r\n\r\nx",
        "Subject: x\rInjected: y\r\n\r\nx",
        "Content-Type: text/html\r\n\r\nx",
    ] {
        assert!(decode(raw.as_bytes()).is_err(), "{raw:?}");
    }
}
