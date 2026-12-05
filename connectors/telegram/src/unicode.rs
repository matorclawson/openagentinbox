//! Preserve Python's escaped lone surrogates in raw payloads.
//!
//! Rust strings cannot contain a lone surrogate. During JSON decoding, a lone
//! escaped surrogate is represented by a marker and a private-use scalar. A
//! real marker from the provider is doubled, so both forms remain distinct.
//! Typed fields refuse lone surrogates. Raw JSON reverses the transformation.
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::fmt::Write as _;

const MARKER: char = '\u{e000}';
const ENCODED_START: u32 = 0xe100;
const SURROGATE_START: u16 = 0xd800;

pub fn encode_json(body: &str) -> Cow<'_, str> {
    if !body.contains("\\u") && !body.contains(MARKER) {
        return Cow::Borrowed(body);
    }

    let mut encoded = String::with_capacity(body.len());
    let mut in_string = false;
    let mut rest = body;
    while let Some(character) = rest.chars().next() {
        if in_string && character == '\\' {
            if let Some(next) = encode_escape(rest, &mut encoded) {
                rest = next;
            } else {
                // Copy the slash and the escaped character as a unit, so an
                // escaped quote cannot end the string. The parser checks syntax.
                let after_slash = &rest[1..];
                let width = after_slash.chars().next().map_or(0, char::len_utf8);
                encoded.push_str(&rest[..1 + width]);
                rest = &after_slash[width..];
            }
            continue;
        }
        if character == '"' {
            in_string = !in_string;
        } else if in_string && character == MARKER {
            encoded.push(MARKER);
        }
        encoded.push(character);
        rest = &rest[character.len_utf8()..];
    }
    Cow::Owned(encoded)
}

fn encode_escape<'a>(input: &'a str, output: &mut String) -> Option<&'a str> {
    let unit = unicode_escape(input)?;
    if (0xd800..=0xdbff).contains(&unit)
        && unicode_escape(&input[6..]).is_some_and(|next| (0xdc00..=0xdfff).contains(&next))
    {
        output.push_str(&input[..12]);
        return Some(&input[12..]);
    }
    if (SURROGATE_START..=0xdfff).contains(&unit) {
        output.push(MARKER);
        output.push(char::from_u32(ENCODED_START + u32::from(unit - SURROGATE_START)).unwrap());
    } else if u32::from(unit) == u32::from(MARKER) {
        output.push(MARKER);
        output.push(MARKER);
    } else {
        output.push_str(&input[..6]);
    }
    Some(&input[6..])
}

fn unicode_escape(input: &str) -> Option<u16> {
    let digits = input.strip_prefix("\\u")?.get(..4)?;
    u16::from_str_radix(digits, 16)
        .ok()
        .filter(|_| digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

pub fn typed_text(value: &str) -> Option<Cow<'_, str>> {
    restore(value, false)
}

pub fn raw_json(value: &Value) -> Option<String> {
    let json = serde_json::to_string(value).ok()?;
    if !json.contains(MARKER) {
        return Some(json);
    }
    let normalized = normalize_raw_keys(value)?;
    let json = serde_json::to_string(&normalized).ok()?;
    restore(&json, true).map(Cow::into_owned)
}

fn restore(value: &str, allow_surrogates: bool) -> Option<Cow<'_, str>> {
    if !value.contains(MARKER) {
        return Some(Cow::Borrowed(value));
    }
    let mut restored = String::with_capacity(value.len());
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character != MARKER {
            restored.push(character);
            continue;
        }
        let next = characters.next()?;
        if next == MARKER {
            restored.push(MARKER);
        } else if allow_surrogates
            && (ENCODED_START..ENCODED_START + 2048).contains(&u32::from(next))
        {
            let unit = u32::from(SURROGATE_START) + u32::from(next) - ENCODED_START;
            write!(restored, "\\u{unit:04x}").ok()?;
        } else {
            return None;
        }
    }
    Some(Cow::Owned(restored))
}

/// The Python reference retains the key in memory, then its JSON-mode dump
/// replaces each byte of an escaped surrogate's WTF-8 encoding.
fn normalize_raw_keys(value: &Value) -> Option<Value> {
    match value {
        Value::Array(items) => items
            .iter()
            .map(normalize_raw_keys)
            .collect::<Option<Vec<_>>>()
            .map(Value::Array),
        Value::Object(items) => {
            let mut normalized = Map::new();
            for (key, item) in items {
                normalized.insert(normalize_raw_key(key)?, normalize_raw_keys(item)?);
            }
            Some(Value::Object(normalized))
        }
        _ => Some(value.clone()),
    }
}

fn normalize_raw_key(value: &str) -> Option<String> {
    let mut normalized = String::with_capacity(value.len());
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character != MARKER {
            normalized.push(character);
            continue;
        }
        let next = characters.next()?;
        if next == MARKER {
            // The subsequent raw JSON conversion decodes this literal marker.
            normalized.push(MARKER);
            normalized.push(MARKER);
        } else if (ENCODED_START..ENCODED_START + 2048).contains(&u32::from(next)) {
            normalized.push_str("���");
        } else {
            return None;
        }
    }
    Some(normalized)
}
