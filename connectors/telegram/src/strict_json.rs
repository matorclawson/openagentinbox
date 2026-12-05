use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::Deserializer as _;
use serde_json::{value::RawValue, Map, Value};
use std::fmt;

pub fn parse(body: &str) -> serde_json::Result<Value> {
    let raw = serde_json::from_str::<&RawValue>(body)?;
    parse_value(raw, 0)
}

fn parse_value(raw: &RawValue, depth: usize) -> serde_json::Result<Value> {
    // Leave room for the reference's independent 255-container update limit.
    if depth >= 768 {
        return Err(de::Error::custom("JSON nesting limit"));
    }
    if raw.get() == "-0" {
        return Ok(Value::from(0));
    }
    let mut decoder = serde_json::Deserializer::from_str(raw.get());
    match raw.get().as_bytes().first() {
        Some(b'{') => decoder.deserialize_map(Unique { depth }),
        Some(b'[') => decoder.deserialize_seq(Unique { depth }),
        _ => serde_json::from_str(raw.get()),
    }
}

struct Unique {
    depth: usize,
}

impl<'de> Visitor<'de> for Unique {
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
            let value = parse_value(raw, self.depth + 1).map_err(de::Error::custom)?;
            entries.insert(key, value);
        }
        Ok(Value::Object(entries))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut access: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(raw) = access.next_element::<&RawValue>()? {
            items.push(parse_value(raw, self.depth + 1).map_err(de::Error::custom)?);
        }
        Ok(Value::Array(items))
    }
}
