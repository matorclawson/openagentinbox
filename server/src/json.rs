//! The few JSON writers the service needs, writing what Go writes: no space between tokens, and
//! `<`, `>`, `&`, U+2028 and U+2029 escaped.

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

/// An object from names and already encoded values. The daemon writes its answers from maps, which Go
/// encodes with the names in byte order, so the names are put in that order here.
pub fn object(fields: &[(&str, String)]) -> String {
    let mut fields: Vec<&(&str, String)> = fields.iter().collect();
    fields.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let inner: Vec<String> = fields
        .iter()
        .map(|(k, v)| format!("{}:{}", quote(k), v))
        .collect();
    format!("{{{}}}", inner.join(","))
}

/// An object whose names stay in the order given, for answers that are written from a structure.
pub fn in_order(fields: &[(&str, String)]) -> String {
    let inner: Vec<String> = fields
        .iter()
        .map(|(k, v)| format!("{}:{}", quote(k), v))
        .collect();
    format!("{{{}}}", inner.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_matches_go() {
        assert_eq!(
            quote("a<b>&\u{2028}\n\"\\"),
            "\"a\\u003cb\\u003e\\u0026\\u2028\\n\\\"\\\\\""
        );
        assert_eq!(
            object(&[("b", quote("x")), ("a", "1".into())]),
            "{\"a\":1,\"b\":\"x\"}"
        );
    }
}
