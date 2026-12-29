//! `send-batch`: several messages from one command, one JSON object to a line of standard input.
//! Every line is checked before anything is sent: its form here, and every rule of the send handler
//! that needs no server state. Whether a recipient or a parent exists is answered line by line.

use crate::{files::Profile, http::Http, json, notify::session_uuid, Result};
use std::io::{Read, Write};

const INPUT: u64 = 1 << 20;
/// The server's limits: characters after trimming, and bytes of one encoded request.
const SUBJECT: usize = 240;
const BODY: usize = 48_000;
const REQUEST: usize = 240_000;
const MESSAGES: usize = 100;
const FIELDS: [&str; 6] = ["to", "subject", "body", "intent", "key", "replyTo"];

struct Message {
    line: usize,
    to: String,
    subject: String,
    body: String,
    intent: String,
    key: String,
    reply_to: String,
}

impl Message {
    fn request(&self) -> String {
        json::object(&[
            ("body", json::quote(&self.body)),
            ("intent", json::quote(&self.intent)),
            ("key", json::quote(&self.key)),
            ("replyTo", json::quote(&self.reply_to)),
            ("subject", json::quote(&self.subject)),
            ("to", json::quote(&self.to)),
        ])
    }
}

/// The server's `validEmail`: the syntax it asks of an address on any domain, hosted or not.
fn email(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    // Go lowercases the domain first, which turns these two letters into ASCII ones.
    let domain = domain.replace('\u{212a}', "k").replace('\u{130}', "i");
    let label = |l: &str| {
        (1..=63).contains(&l.len())
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    };
    address.len() <= 254
        && (1..=64).contains(&local.len())
        && local
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&c))
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && domain.len() <= 253
        && domain.contains('.')
        && domain.split('.').all(label)
}

/// An inbox name or an email address. A reply may name an outside sender as `external:ADDRESS`.
/// Whose domain it is, only the server knows.
fn address(to: &str, reply: bool) -> bool {
    let letter = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    if to.contains('@') {
        let outside = to.strip_prefix("external:").filter(|_| reply);
        return email(outside.unwrap_or(to));
    }
    to.len() <= 64
        && to.bytes().next().is_some_and(letter)
        && to.bytes().all(|c| letter(c) || b"._-".contains(&c))
}

/// A retry key as the server's `uuid.Validate` reads one, which wants real braces around 38 bytes.
fn retry_key(key: &str) -> bool {
    (key.len() != 38 || (key.starts_with('{') && key.ends_with('}'))) && session_uuid(key)
}

fn message(line: usize, raw: &str) -> Result<Message> {
    let bad = |why: String| -> crate::Error { format!("line {line}: {why}").into() };
    let members = json::members(raw.as_bytes())
        .filter(|m| !m.is_empty())
        .ok_or_else(|| bad("not a JSON object".into()))?;
    let mut fields: [Option<String>; 6] = Default::default();
    for (name, value) in members {
        let at = FIELDS
            .iter()
            .position(|f| *f == name)
            .ok_or_else(|| bad(format!("unknown field {name:?}")))?;
        let value = Some(value)
            .filter(|v| v.first() == Some(&b'"'))
            .and_then(json::text)
            .ok_or_else(|| bad(format!("{name} must be a string")))?;
        if fields[at].replace(value).is_some() {
            return Err(bad(format!("{name} is given twice")));
        }
    }
    let [to, subject, body, intent, key, reply_to] = fields;
    let needed = |value: Option<String>, name: &str| {
        value
            .filter(|v| !v.is_empty())
            .ok_or_else(|| bad(format!("{name} is required")))
    };
    let intent = intent.unwrap_or_else(|| "fyi".into());
    if !matches!(intent.as_str(), "fyi" | "request" | "urgent") {
        return Err(bad("intent is fyi, request or urgent".into()));
    }
    let text = |value: Option<String>, name: &str, most: usize| {
        let value = needed(value, name)?;
        match value.trim().chars().count() {
            0 => Err(bad(format!("{name} is blank"))),
            n if n > most => Err(bad(format!("{name} is over {most} characters"))),
            _ => Ok(value),
        }
    };
    let to = needed(to, "to")?;
    let reply = reply_to.as_deref().is_some_and(|r| !r.is_empty());
    if !address(&to, reply) {
        return Err(bad(format!("{to:?} is not an inbox name or email address")));
    }
    if key.as_deref().is_some_and(|k| !retry_key(k)) {
        return Err(bad("key must be a UUID".into()));
    }
    let message = Message {
        line,
        to,
        subject: text(subject, "subject", SUBJECT)?,
        body: text(body, "body", BODY)?,
        intent,
        key: key.unwrap_or_default(),
        reply_to: reply_to.unwrap_or_default(),
    };
    // A generated key is 36 bytes, and is not in the message yet.
    let generated = if message.key.is_empty() { 36 } else { 0 };
    if message.request().len() + generated > REQUEST {
        return Err(bad("the message is too large to send".into()));
    }
    Ok(message)
}

/// Reads the whole batch, or refuses it.
fn parse(input: &str) -> Result<Vec<Message>> {
    let mut messages: Vec<Message> = Vec::new();
    for (at, raw) in input.lines().enumerate() {
        if raw.trim().is_empty() {
            continue;
        }
        if messages.len() == MESSAGES {
            return Err(format!("more than {MESSAGES} messages").into());
        }
        let m = message(at + 1, raw)?;
        // The server would take the second for a retry of the first and drop it.
        if !m.key.is_empty() && messages.iter().any(|other| other.key == m.key) {
            return Err(format!("line {}: key is used twice", m.line).into());
        }
        messages.push(m);
    }
    if messages.is_empty() {
        return Err("no messages on standard input".into());
    }
    Ok(messages)
}

/// Sends each message and prints one JSON line about it. A failure does not stop the ones after it;
/// the command then fails, and a failed line is sent again with the key it printed.
pub fn send(
    http: &Http,
    p: &Profile,
    input: &mut dyn Read,
    out: &mut dyn Write,
    key: impl Fn() -> Result<String>,
) -> Result<()> {
    let mut bytes = Vec::new();
    input.take(INPUT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > INPUT {
        return Err("the batch exceeds 1 MiB".into());
    }
    let text = String::from_utf8(bytes).map_err(|_| "the batch is not UTF-8")?;
    let mut messages = parse(&text)?;
    for m in &mut messages {
        if m.key.is_empty() {
            m.key = key()?;
        }
    }
    // All the keys first, so that an interrupted batch can be retried without sending anything twice.
    for m in &messages {
        eprintln!("Retry key: {} (line {}, to {})", m.key, m.line, m.to);
    }
    let mut failed = 0;
    for m in &messages {
        let answer = http.api(p, "send", Some(m.request()), None);
        let (ok, field, value) = match answer {
            Ok(answer) => (
                "true",
                "answer",
                String::from_utf8_lossy(&json::compact(&answer))
                    .trim()
                    .to_string(),
            ),
            Err(e) => {
                failed += 1;
                ("false", "error", json::quote(&e.to_string()))
            }
        };
        let report = json::object(&[
            ("line", m.line.to_string()),
            ("to", json::quote(&m.to)),
            ("key", json::quote(&m.key)),
            ("ok", ok.to_string()),
            (field, value),
        ]);
        writeln!(out, "{}", report.trim_end())?;
        out.flush()?;
    }
    if failed > 0 {
        return Err(format!("{failed} of {} messages were not sent", messages.len()).into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_batch_is_read_whole_or_refused() {
        let good = "{\"to\":\"a\",\"subject\":\"s\",\"body\":\"one\\ntwo\"}\n\n\
                    {\"to\":\"b\",\"subject\":\"s\",\"body\":\"b\",\"intent\":\"urgent\",\"key\":\"123e4567-e89b-12d3-a456-426614174000\",\"replyTo\":\"p\"}\n";
        let messages = parse(good).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].body, "one\ntwo");
        assert_eq!(messages[0].intent, "fyi");
        assert_eq!((messages[1].line, messages[1].reply_to.as_str()), (3, "p"));
        let valid = "{\"to\":\"a\",\"subject\":\"s\",\"body\":\"b\",\
                     \"key\":\"123e4567-e89b-12d3-a456-426614174000\"}\n";
        for bad in [
            "",
            "null",
            "[]",
            "not json",
            "{\"to\":\"a\",\"subject\":\"s\"}",
            "{\"to\":\"\",\"subject\":\"s\",\"body\":\"b\"}",
            "{\"to\":1,\"subject\":\"s\",\"body\":\"b\"}",
            "{\"to\":\"a\",\"to\":\"c\",\"subject\":\"s\",\"body\":\"b\"}",
            "{\"to\":\"a\",\"subject\":\"s\",\"body\":\"b\",\"cc\":\"c\"}",
            "{\"to\":\"a\",\"subject\":\"s\",\"body\":\"b\",\"intent\":\"now\"}",
            valid,
        ] {
            let input = if bad.is_empty() {
                String::new()
            } else {
                format!("{valid}{bad}\n")
            };
            assert!(parse(&input).is_err(), "{bad}");
        }
        assert!(parse(&"{\"to\":\"a\",\"subject\":\"s\",\"body\":\"b\"}\n".repeat(101)).is_err());
    }

    #[test]
    fn a_field_the_server_would_refuse_refuses_the_batch() {
        let line = |to: &str, subject: &str, body: &str, key: &str| {
            format!(
                "{{\"to\":{},\"subject\":{},\"body\":{}{key}}}\n",
                json::quote(to),
                json::quote(subject),
                json::quote(body)
            )
        };
        let key = |k: &str| format!(",\"key\":{}", json::quote(k));
        let id = "123e4567-e89b-12d3-a456-426614174000";
        let first = line("a", "s", "b", "");
        for good in [
            line("a.b_c-9", &"é".repeat(240), &"é".repeat(48_000), ""),
            line(
                "someone@example.com",
                " s ",
                "b",
                &key(&format!("{{{id}}}")),
            ),
            line("a", "s", "b", &key(&format!("urn:uuid:{id}"))),
            line("a", "s", "b", &key(&id.replace('-', ""))),
            line("O'Neil+x.y@Mail-1.Example.co", "s", "b", ""),
            line("external:a@example.com", "s", "b", ",\"replyTo\":\"p\""),
            line("a@\u{212a}.\u{130}o", "s", "b", ""),
        ] {
            assert!(parse(&format!("{first}{good}")).is_ok(), "{good}");
        }
        for bad in [
            line("A", "s", "b", ""),
            line("-a", "s", "b", ""),
            line(&"a".repeat(65), "s", "b", ""),
            line("a", " \t\u{a0}", "b", ""),
            line("a", "s", "\n \n", ""),
            line("a", &"s".repeat(241), "b", ""),
            line("a", "s", &"b".repeat(48_001), ""),
            // Within the character limit, but each is six bytes once quoted.
            line("a", "s", &"<".repeat(40_000), ""),
            line("a", "s", "b", &key("k")),
            line("a", "s", "b", &key(&format!("({id})"))),
            line("@example.com", "s", "b", ""),
            line("a@", "s", "b", ""),
            line("a@localhost", "s", "b", ""),
            line("a@b@example.com", "s", "b", ""),
            line("a..b@example.com", "s", "b", ""),
            line(".a@example.com", "s", "b", ""),
            line("a.@example.com", "s", "b", ""),
            line("a b@example.com", "s", "b", ""),
            line("é@example.com", "s", "b", ""),
            line("\u{212a}@example.com", "s", "b", ""),
            line("a@é.com", "s", "b", ""),
            line("a@-example.com", "s", "b", ""),
            line("a@example-.com", "s", "b", ""),
            line("a@example..com", "s", "b", ""),
            line("a@example.com.", "s", "b", ""),
            line(&format!("{}@example.com", "a".repeat(65)), "s", "b", ""),
            line(&format!("a@{}.com", "b".repeat(64)), "s", "b", ""),
            line(&format!("a@{}com", "b.".repeat(125)), "s", "b", ""),
            // The reply form is for replies only.
            line("external:a@example.com", "s", "b", ""),
            line("external:a", "s", "b", ",\"replyTo\":\"p\""),
        ] {
            assert!(parse(&format!("{first}{bad}")).is_err(), "{bad}");
        }
    }
}
