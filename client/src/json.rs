//! The part of JSON the client needs, with the Go client's limits: validation of an answer, the raw
//! bytes of an object's members, and encoding that writes the same bytes Go writes.

const MAX_DEPTH: usize = 10_000;

fn space(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

/// The end of the string that starts at `i`. Bytes outside ASCII pass as they are.
fn string_end(b: &[u8], i: usize) -> Option<usize> {
    if b.get(i) != Some(&b'"') {
        return None;
    }
    let mut i = i + 1;
    while i < b.len() {
        match b[i] {
            b'"' => return Some(i + 1),
            b'\\' => match b.get(i + 1)? {
                b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => i += 2,
                b'u' => {
                    if !b.get(i + 2..i + 6)?.iter().all(u8::is_ascii_hexdigit) {
                        return None;
                    }
                    i += 6;
                }
                _ => return None,
            },
            0..=0x1f => return None,
            _ => i += 1,
        }
    }
    None
}

fn digits(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    i
}

fn number_end(b: &[u8], mut i: usize) -> Option<usize> {
    if b.get(i) == Some(&b'-') {
        i += 1;
    }
    match b.get(i)? {
        b'0' => i += 1,
        b'1'..=b'9' => i = digits(b, i),
        _ => return None,
    }
    if b.get(i) == Some(&b'.') {
        let end = digits(b, i + 1);
        if end == i + 1 {
            return None;
        }
        i = end;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        let end = digits(b, j);
        if end == j {
            return None;
        }
        i = end;
    }
    Some(i)
}

/// A member name and its colon; returns where the member's value starts.
fn name_end(b: &[u8], i: usize) -> Option<usize> {
    let i = space(b, string_end(b, i)?);
    (b.get(i) == Some(&b':')).then(|| space(b, i + 1))
}

/// The end of the value that starts at `i`, or None if no complete value starts there.
pub fn value_end(b: &[u8], mut i: usize) -> Option<usize> {
    let mut open: Vec<u8> = Vec::new();
    loop {
        i = space(b, i);
        match b.get(i)? {
            &c @ (b'{' | b'[') => {
                if open.len() == MAX_DEPTH {
                    return None;
                }
                let close = if c == b'{' { b'}' } else { b']' };
                i = space(b, i + 1);
                if b.get(i) == Some(&close) {
                    i += 1;
                } else {
                    open.push(close);
                    if close == b'}' {
                        i = name_end(b, i)?;
                    }
                    continue;
                }
            }
            b'"' => i = string_end(b, i)?,
            b't' if b[i..].starts_with(b"true") => i += 4,
            b'f' if b[i..].starts_with(b"false") => i += 5,
            b'n' if b[i..].starts_with(b"null") => i += 4,
            _ => i = number_end(b, i)?,
        }
        // A value ended: close containers until another value is due.
        loop {
            let Some(&close) = open.last() else {
                return Some(i);
            };
            i = space(b, i);
            match b.get(i)? {
                b',' => {
                    i = space(b, i + 1);
                    if close == b'}' {
                        i = name_end(b, i)?;
                    }
                    break;
                }
                &c if c == close => {
                    open.pop();
                    i += 1;
                }
                _ => return None,
            }
        }
    }
}

pub fn valid(b: &[u8]) -> bool {
    value_end(b, 0).is_some_and(|end| space(b, end) == b.len())
}

fn hex4(b: &[u8]) -> u32 {
    b.iter()
        .fold(0, |n, &c| n * 16 + (c as char).to_digit(16).unwrap_or(0))
}

/// The text of a raw string value that has been validated.
pub fn text(raw: &[u8]) -> Option<String> {
    if string_end(raw, 0)? != raw.len() {
        return None;
    }
    let body = &raw[1..raw.len() - 1];
    let mut out = Vec::with_capacity(body.len());
    let mut i = 0;
    while i < body.len() {
        if body[i] != b'\\' {
            out.push(body[i]);
            i += 1;
            continue;
        }
        let c = match body[i + 1] {
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let mut n = hex4(&body[i + 2..i + 6]);
                i += 4;
                if (0xd800..0xdc00).contains(&n) && body.get(i + 2..i + 4) == Some(b"\\u") {
                    let low = hex4(&body[i + 4..i + 8]);
                    if (0xdc00..0xe000).contains(&low) {
                        n = 0x10000 + ((n - 0xd800) << 10) + (low - 0xdc00);
                        i += 6;
                    }
                }
                char::from_u32(n).unwrap_or('\u{fffd}')
            }
            other => other as char,
        };
        i += 2;
        let mut buffer = [0; 4];
        out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// The members of a valid document that is an object, in order, each with its raw value. `null` has
/// none; any other document is refused.
pub fn members(b: &[u8]) -> Option<Vec<(String, &[u8])>> {
    if !valid(b) {
        return None;
    }
    let mut i = space(b, 0);
    if b[i] == b'n' {
        return Some(Vec::new());
    }
    if b[i] != b'{' {
        return None;
    }
    let mut out = Vec::new();
    i = space(b, i + 1);
    while b[i] != b'}' {
        let key = text(&b[i..string_end(b, i)?])?;
        let start = name_end(b, i)?;
        let end = value_end(b, start)?;
        out.push((key, &b[start..end]));
        i = space(b, end);
        if b[i] == b',' {
            i = space(b, i + 1);
        }
    }
    Some(out)
}

/// The elements of a valid raw array.
pub fn elements(b: &[u8]) -> Option<Vec<&[u8]>> {
    if b.first() != Some(&b'[') {
        return None;
    }
    let mut out = Vec::new();
    let mut i = space(b, 1);
    while *b.get(i)? != b']' {
        let end = value_end(b, i)?;
        out.push(&b[i..end]);
        i = space(b, end);
        if b[i] == b',' {
            i = space(b, i + 1);
        }
    }
    Some(out)
}

/// Whether a member name selects a field: Go matches names without regard to case.
pub fn names(key: &str, field: &str) -> bool {
    let mut field = field.chars();
    for c in key.chars() {
        let Some(f) = field.next() else { return false };
        let same = c == f
            || c.is_ascii() && c.to_ascii_lowercase() == f
            || (c == '\u{212a}' && f == 'k')
            || (c == '\u{17f}' && f == 's');
        if !same {
            return false;
        }
    }
    field.next().is_none()
}

/// A string field as Go decodes it: absent or null leaves it empty, another type is refused.
pub fn string_field(members: &[(String, &[u8])], field: &str) -> Option<String> {
    let mut out = String::new();
    for (key, raw) in members {
        if names(key, field) && *raw != b"null" {
            out = text(raw)?;
        }
    }
    Some(out)
}

/// `{`, then the value of a top-level "id" in a frame that was cut short, if it is complete.
pub fn leading_id(prefix: &[u8]) -> Option<&[u8]> {
    let mut i = space(prefix, 0);
    if prefix.get(i) != Some(&b'{') {
        return None;
    }
    i = space(prefix, i + 1);
    loop {
        let end = string_end(prefix, i)?;
        let key = text(&prefix[i..end])?;
        let start = name_end(prefix, i)?;
        let end = value_end(prefix, start)?;
        if key == "id" {
            let raw = &prefix[start..end];
            return match raw[0] {
                b'"' => Some(raw),
                // A number cut at the limit still reads as one, so require a byte after it.
                b'-' | b'0'..=b'9' => {
                    let finite = std::str::from_utf8(raw)
                        .ok()?
                        .parse::<f64>()
                        .ok()?
                        .is_finite();
                    (finite && end < prefix.len()).then_some(raw)
                }
                _ => None,
            };
        }
        i = space(prefix, end);
        if prefix.get(i) != Some(&b',') {
            return None;
        }
        i = space(prefix, i + 1);
    }
}

/// A string value as Go encodes it, HTML characters and line separators escaped.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// An object from names and already encoded values. Callers list the names in the order Go writes.
pub fn object(fields: &[(&str, String)]) -> String {
    let inner: Vec<String> = fields
        .iter()
        .map(|(k, v)| format!("{}:{}", quote(k), v))
        .collect();
    format!("{{{}}}", inner.join(","))
}

/// A valid raw value as Go writes it back: no space between tokens, the same escapes as `quote`.
pub fn compact(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let (mut inside, mut escaped) = (false, false);
    let mut i = 0;
    while i < raw.len() {
        let c = raw[i];
        if !inside {
            if !matches!(c, b' ' | b'\t' | b'\r' | b'\n') {
                out.push(c);
            }
            inside = c == b'"';
        } else if matches!(c, b'<' | b'>' | b'&') {
            out.extend_from_slice(format!("\\u{:04x}", c).as_bytes());
            escaped = false;
        } else if c == 0xe2
            && raw.get(i + 1) == Some(&0x80)
            && matches!(raw.get(i + 2), Some(0xa8 | 0xa9))
        {
            out.extend_from_slice(format!("\\u202{}", raw[i + 2] - 0xa0).as_bytes());
            i += 2;
            escaped = false;
        } else {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == b'"' {
                inside = false;
            }
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validity_follows_go() {
        for good in [
            "null",
            " 1 ",
            "-0.5e+3",
            r#"{"a":[1,{"b":null}],"c":"x\u00e9\n"}"#,
            "\"\u{e9}\"",
            "[]",
            "{}",
        ] {
            assert!(valid(good.as_bytes()), "{good}");
        }
        // Go's json.Valid accepts any byte of 0x20 or more inside a string.
        assert!(valid(b"\"\xff\""));
        for bad in [
            "",
            "01",
            "1.",
            ".5",
            "[1,]",
            "{\"a\"}",
            "{\"a\":1,}",
            "\"\t\"",
            "tru",
            "nul",
            "[1] 2",
            "\"\\x\"",
            "-",
        ] {
            assert!(!valid(bad.as_bytes()), "{bad}");
        }
        assert!(valid(
            "[".repeat(MAX_DEPTH)
                .as_bytes()
                .iter()
                .chain("]".repeat(MAX_DEPTH).as_bytes())
                .copied()
                .collect::<Vec<_>>()
                .as_slice()
        ));
        assert!(!valid(
            "[".repeat(MAX_DEPTH + 1)
                .as_bytes()
                .iter()
                .chain("]".repeat(MAX_DEPTH + 1).as_bytes())
                .copied()
                .collect::<Vec<_>>()
                .as_slice()
        ));
    }

    #[test]
    fn names_fold_as_go_folds_them() {
        assert!(names("Mailbox_ID", "mailbox_id"));
        assert!(names("\u{17f}", "s"));
        assert!(names("\u{212a}", "k"));
        assert!(!names("\u{130}", "i"));
        assert!(!names("name", "names"));
        assert!(!names("names", "name"));
    }

    #[test]
    fn members_and_fields() {
        let doc = br#"{"Name":"a","name":null,"ID":"\ud83d\ude00","n":[1,"x",null]}"#;
        let m = members(doc).unwrap();
        assert_eq!(string_field(&m, "name").as_deref(), Some("a"));
        assert_eq!(string_field(&m, "id").as_deref(), Some("\u{1f600}"));
        assert_eq!(string_field(&m, "missing").as_deref(), Some(""));
        assert_eq!(string_field(&m, "n"), None);
        assert_eq!(members(b"null").unwrap().len(), 0);
        assert!(members(b"[1]").is_none());
        assert_eq!(
            elements(b"[1, \"x\" ,null]").unwrap(),
            vec![&b"1"[..], b"\"x\"", b"null"]
        );
    }

    #[test]
    fn writing_matches_go() {
        assert_eq!(
            quote("a<b>&\u{2028}\u{8}\u{1}\"\\"),
            r#""a\u003cb\u003e\u0026\u2028\b\u0001\"\\""#
        );
        assert_eq!(
            object(&[("a", "1".into()), ("b", quote("x"))]),
            r#"{"a":1,"b":"x"}"#
        );
        let raw = "{ \"a\" : [ 1 , \"<\u{2029}>\\\"\" ] }".as_bytes();
        assert_eq!(
            String::from_utf8(compact(raw)).unwrap(),
            r#"{"a":[1,"\u003c\u2029\u003e\""]}"#
        );
    }

    #[test]
    fn leading_ids() {
        assert_eq!(leading_id(br#"{"id":"abc","m":"xx"#), Some(&b"\"abc\""[..]));
        assert_eq!(leading_id(br#"{"a":1,"id":12,"x""#), Some(&b"12"[..]));
        assert_eq!(leading_id(br#"{"id":12"#), None);
        assert_eq!(leading_id(br#"{"id":"abc"#), None);
        assert_eq!(leading_id(br#"{"id":null,"x":1}"#), None);
        assert_eq!(leading_id(br#"[1]"#), None);
        assert_eq!(
            leading_id(br#"{"x":{"id":1},"id":"q","#),
            Some(&b"\"q\""[..])
        );
    }
}
