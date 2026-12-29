//! `send-batch`: several messages from one command, one JSON object to a line of standard input.
//! Every line is checked before anything is sent.

use crate::{files::Profile, http::Http, json, Result};
use std::io::{Read, Write};

const INPUT: u64 = 1 << 20;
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
    Ok(Message {
        line,
        to: needed(to, "to")?,
        subject: needed(subject, "subject")?,
        body: needed(body, "body")?,
        intent,
        key: key.unwrap_or_default(),
        reply_to: reply_to.unwrap_or_default(),
    })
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
        let body = json::object(&[
            ("body", json::quote(&m.body)),
            ("intent", json::quote(&m.intent)),
            ("key", json::quote(&m.key)),
            ("replyTo", json::quote(&m.reply_to)),
            ("subject", json::quote(&m.subject)),
            ("to", json::quote(&m.to)),
        ]);
        let answer = http.api(p, "send", Some(body), None);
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
                    {\"to\":\"b\",\"subject\":\"s\",\"body\":\"b\",\"intent\":\"urgent\",\"key\":\"k\",\"replyTo\":\"p\"}\n";
        let messages = parse(good).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].body, "one\ntwo");
        assert_eq!(messages[0].intent, "fyi");
        assert_eq!((messages[1].line, messages[1].reply_to.as_str()), (3, "p"));
        let valid = "{\"to\":\"a\",\"subject\":\"s\",\"body\":\"b\",\"key\":\"k\"}\n";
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
}
