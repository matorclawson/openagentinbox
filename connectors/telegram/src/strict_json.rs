use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::Deserializer as _;
use serde_json::{value::RawValue, Map, Number, Value};
use std::fmt;

// Raw-value descent can scan a byte once per ancestor. Charge each slice
// before descending, limiting total rescans independently of document depth.
const MAX_SCAN_BYTES: usize = 16 * super::MAX_RESPONSE_BYTES;

pub fn parse(body: &str) -> serde_json::Result<Value> {
    let raw = serde_json::from_str::<&RawValue>(body)?;
    let mut remaining = MAX_SCAN_BYTES;
    parse_value(raw, 0, &mut remaining)
}

fn parse_value(raw: &RawValue, depth: usize, remaining: &mut usize) -> serde_json::Result<Value> {
    // Leave room for the reference's independent 255-container update limit.
    if depth >= 768 {
        return Err(de::Error::custom("JSON nesting limit"));
    }
    let text = raw.get();
    let Some(budget) = remaining.checked_sub(text.len()) else {
        return Err(de::Error::custom("JSON scan budget"));
    };
    *remaining = budget;
    if text == "-0" {
        return Ok(Value::from(0));
    }
    let mut decoder = serde_json::Deserializer::from_str(text);
    match text.as_bytes().first() {
        Some(b'{') => decoder.deserialize_map(Unique { depth, remaining }),
        Some(b'[') => decoder.deserialize_seq(Unique { depth, remaining }),
        Some(b'-' | b'0'..=b'9') if text.contains(['.', 'e', 'E']) => {
            let float = text.parse::<f64>().map_err(de::Error::custom)?;
            Number::from_f64(float)
                .map(Value::Number)
                .ok_or_else(|| de::Error::custom("non-finite JSON number"))
        }
        _ => serde_json::from_str(text),
    }
}

struct Unique<'a> {
    depth: usize,
    remaining: &'a mut usize,
}

impl<'de> Visitor<'de> for Unique<'_> {
    type Value = Value;

    fn expecting(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str("a JSON array or an object with unique keys")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Value, A::Error> {
        let mut entries = Map::new();
        while let Some((key, raw)) = access.next_entry::<String, &RawValue>()? {
            if entries.contains_key(&key) {
                return Err(de::Error::custom("duplicate JSON key"));
            }
            let value =
                parse_value(raw, self.depth + 1, self.remaining).map_err(de::Error::custom)?;
            entries.insert(key, value);
        }
        Ok(Value::Object(entries))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut access: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(raw) = access.next_element::<&RawValue>()? {
            items
                .push(parse_value(raw, self.depth + 1, self.remaining).map_err(de::Error::custom)?);
        }
        Ok(Value::Array(items))
    }
}
