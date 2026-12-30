//! Offline Telegram update-page decoding. Offsets belong to the caller.

mod strict_json;
mod unicode;

use serde::Serialize;
use serde_json::{value::RawValue, Value};

#[derive(Serialize)]
pub struct Page {
    pub rows: Option<Vec<Update>>,
    pub code: Option<&'static str>,
    pub outcome_unknown: bool,
    pub retry_after_seconds: Option<u64>,
}

#[derive(Serialize)]
pub struct Update {
    pub update_id: u64,
    pub kind: &'static str,
    pub message: Option<Message>,
    pub callback_query: Option<Callback>,
    pub unsupported_reason: Option<&'static str>,
    pub raw_payload: Box<RawValue>,
}

#[derive(Serialize)]
pub struct User {
    pub id: u64,
    pub is_bot: bool,
    pub first_name: String,
    pub username: Option<String>,
}

#[derive(Serialize)]
pub struct Chat {
    pub id: i64,
    pub r#type: String,
}

#[derive(Serialize)]
pub struct Message {
    pub message_id: serde_json::Number,
    pub date: serde_json::Number,
    pub chat: Chat,
    pub from_user: Option<User>,
    pub text: Option<String>,
}

#[derive(Serialize)]
pub struct Callback {
    pub id: String,
    pub from_user: User,
    pub chat_instance: String,
    pub message: Option<Message>,
    pub inline_message_id: Option<String>,
    pub data: Option<String>,
}

const MAX_UPDATE_ID: u64 = 1 << 53;
const MAX_PROVIDER_ID: u64 = 1 << 52;
pub const MAX_RESPONSE_BYTES: usize = 1 << 20;
const UPDATE_CONTAINER_DEPTH: usize = 255;

impl Page {
    fn failed(code: &'static str, outcome_unknown: bool) -> Self {
        Self {
            rows: None,
            code: Some(code),
            outcome_unknown,
            retry_after_seconds: None,
        }
    }
}

pub fn decode(status: u16, body: &str, limit: usize, offset: Option<u64>) -> Page {
    if !(1..=100).contains(&limit) || offset.is_some_and(|value| value > MAX_UPDATE_ID) {
        return Page::failed("invalid_request", false);
    }

    let effect = offset.is_some();
    if body.len() > MAX_RESPONSE_BYTES {
        return Page::failed("transport_unavailable", effect);
    }
    let Some((envelope, ok, provider_error, retry_hint)) = decode_envelope(body) else {
        return Page::failed("invalid_response", effect);
    };
    if !ok {
        if provider_error.is_some_and(|code| {
            (400..500).contains(&code) && code != 408 && (status == 200 || status == code)
        }) {
            return Page {
                retry_after_seconds: retry_hint,
                ..Page::failed("provider_refused", false)
            };
        }
        return Page::failed("provider_unavailable", effect);
    }
    if status != 200 || provider_error.is_some() {
        return Page::failed("invalid_response", effect);
    }
    let Some(items) = envelope.get("result").and_then(Value::as_array) else {
        return Page::failed("invalid_updates", effect);
    };
    if items.len() > limit {
        return Page::failed("invalid_updates", effect);
    }
    let Some(rows) = items.iter().map(decode_update).collect::<Option<Vec<_>>>() else {
        return Page::failed("invalid_updates", effect);
    };
    if rows
        .windows(2)
        .any(|pair| pair[0].update_id >= pair[1].update_id)
        || offset.is_some_and(|first| rows.first().is_some_and(|row| row.update_id < first))
    {
        return Page::failed("invalid_update_order", effect);
    }
    Page {
        rows: Some(rows),
        code: None,
        outcome_unknown: false,
        retry_after_seconds: None,
    }
}

fn decode_envelope(body: &str) -> Option<(Value, bool, Option<u16>, Option<u64>)> {
    let encoded = unicode::encode_json(body);
    let envelope = strict_json::parse(&encoded).ok()?;
    let ok = envelope.get("ok")?.as_bool()?;
    let error = nullable(envelope.get("error_code"), |value| {
        unsigned(value, 100, 599).map(|code| code as u16)
    })?;
    let retry = nullable(envelope.get("parameters"), |parameters| {
        parameters.as_object()?;
        nullable(parameters.get("retry_after"), |value| {
            unsigned(value, 0, 86_400)
        })
    })?
    .flatten();
    Some((envelope, ok, error, retry))
}

fn decode_update(raw: &Value) -> Option<Update> {
    if exceeds_update_depth(raw, 0) {
        return None;
    }
    let update_id = unsigned(raw.get("update_id")?, 0, MAX_UPDATE_ID)?;
    let mut update = Update {
        update_id,
        kind: "unsupported",
        message: None,
        callback_query: None,
        unsupported_reason: None,
        raw_payload: raw_payload(raw)?,
    };
    let message = raw.get("message").filter(|value| !value.is_null());
    let callback = raw.get("callback_query").filter(|value| !value.is_null());
    match (message, callback) {
        (Some(_), Some(_)) => update.unsupported_reason = Some("conflicting_kinds"),
        (Some(message), None) => match decode_message(message) {
            Some(message) => {
                update.kind = "message";
                update.message = Some(message);
            }
            None => update.unsupported_reason = Some("invalid_message"),
        },
        (None, Some(callback)) => match decode_callback(callback) {
            Some(callback) => {
                update.kind = "callback_query";
                update.callback_query = Some(callback);
            }
            None => update.unsupported_reason = Some("invalid_callback_query"),
        },
        (None, None) => (),
    }
    Some(update)
}

fn decode_message(value: &Value) -> Option<Message> {
    let chat = value.get("chat")?;
    let chat_id = chat.get("id")?.as_i64()?;
    let chat_type = chat.get("type")?.as_str()?;
    if chat_id == 0 || chat_id.unsigned_abs() > MAX_PROVIDER_ID {
        return None;
    }
    if !matches!(chat_type, "private" | "group" | "supergroup" | "channel") {
        return None;
    }
    Some(Message {
        message_id: nonnegative_integer(value.get("message_id")?)?,
        date: nonnegative_integer(value.get("date")?)?,
        chat: Chat {
            id: chat_id,
            r#type: chat_type.to_owned(),
        },
        from_user: nullable(value.get("from"), decode_user)?,
        text: nullable(value.get("text"), |text| bounded_string(text, 0, 16_384))?,
    })
}

fn decode_user(value: &Value) -> Option<User> {
    Some(User {
        id: unsigned(value.get("id")?, 1, MAX_PROVIDER_ID)?,
        is_bot: value.get("is_bot")?.as_bool()?,
        first_name: bounded_string(value.get("first_name")?, 0, 1_024)?,
        username: nullable(value.get("username"), |name| bounded_string(name, 0, 1_024))?,
    })
}

fn decode_callback(value: &Value) -> Option<Callback> {
    Some(Callback {
        id: bounded_string(value.get("id")?, 1, 256)?,
        from_user: decode_user(value.get("from")?)?,
        chat_instance: bounded_string(value.get("chat_instance")?, 1, 256)?,
        message: nullable(value.get("message"), decode_message)?,
        inline_message_id: nullable(value.get("inline_message_id"), |value| {
            bounded_string(value, 0, usize::MAX)
        })?,
        data: nullable(value.get("data"), |data| bounded_string(data, 0, 256))?,
    })
}

fn nullable<T>(
    value: Option<&Value>,
    parse: impl FnOnce(&Value) -> Option<T>,
) -> Option<Option<T>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(value) => parse(value).map(Some),
    }
}

fn unsigned(value: &Value, min: u64, max: u64) -> Option<u64> {
    let number = value.as_u64()?;
    (min..=max).contains(&number).then_some(number)
}

fn nonnegative_integer(value: &Value) -> Option<serde_json::Number> {
    let number = value.as_number()?;
    number
        .as_str()
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| number.clone())
}

fn bounded_string(value: &Value, min: usize, max: usize) -> Option<String> {
    let text = unicode::typed_text(value.as_str()?)?;
    (min..=max)
        .contains(&text.chars().count())
        .then(|| text.into_owned())
}

fn exceeds_update_depth(value: &Value, depth: usize) -> bool {
    match value {
        Value::Array(items) => {
            depth >= UPDATE_CONTAINER_DEPTH
                || items
                    .iter()
                    .any(|item| exceeds_update_depth(item, depth + 1))
        }
        Value::Object(items) => {
            depth >= UPDATE_CONTAINER_DEPTH
                || items
                    .values()
                    .any(|item| exceeds_update_depth(item, depth + 1))
        }
        _ => false,
    }
}

fn raw_payload(value: &Value) -> Option<Box<RawValue>> {
    RawValue::from_string(unicode::raw_json(value)?).ok()
}

pub mod frames;
