// Deserialize before building a Value so no duplicate object key is lost.
use super::*;
use serde::{
    Deserialize, Deserializer,
    de::{Error as DeError, MapAccess, SeqAccess, Visitor},
};
pub struct Strict(pub V);
struct Parse;
impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        d.deserialize_any(Parse).map(Strict)
    }
}
impl<'de> Visitor<'de> for Parse {
    type Value = V;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON with unique keys")
    }
    fn visit_bool<E>(self, x: bool) -> std::result::Result<V, E> {
        Ok(json!(x))
    }
    fn visit_i64<E>(self, x: i64) -> std::result::Result<V, E> {
        Ok(json!(x))
    }
    fn visit_u64<E>(self, x: u64) -> std::result::Result<V, E> {
        Ok(json!(x))
    }
    fn visit_f64<E>(self, x: f64) -> std::result::Result<V, E> {
        Ok(json!(x))
    }
    fn visit_unit<E>(self) -> std::result::Result<V, E> {
        Ok(V::Null)
    }
    fn visit_str<E>(self, x: &str) -> std::result::Result<V, E> {
        Ok(json!(x))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<V, A::Error> {
        let mut a = vec![];
        while let Some(Strict(v)) = seq.next_element()? {
            a.push(v)
        }
        Ok(V::Array(a))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<V, A::Error> {
        let mut obj = serde_json::Map::new();
        while let Some(k) = map.next_key::<String>()? {
            if obj.contains_key(&k) || k.starts_with("$serde_json::private::") {
                return Err(A::Error::custom("ambiguous key"));
            }
            obj.insert(k, map.next_value::<Strict>()?.0);
        }
        Ok(V::Object(obj))
    }
}
impl<S: Send + Sync> axum::extract::FromRequest<S> for Strict {
    type Rejection = Error;
    async fn from_request(r: axum::extract::Request, s: &S) -> Result<Self> {
        let Json(v) = Json::<Strict>::from_request(r, s).await.map_err(|_| BAD)?;
        Ok(v)
    }
}
