use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
fn field(h: &mut Sha256, b: &[u8]) {
    h.update(format!("{}:", b.len()));
    h.update(b)
}
#[allow(clippy::too_many_arguments)]
pub fn digest(
    sender: &str,
    conversation: &str,
    parent: &str,
    subject: &str,
    priority: i64,
    to: &[String],
    body: &[u8],
    finished: bool,
    intent: &str,
    due: i64,
    transport: &[u8],
) -> Vec<u8> {
    let mut h = Sha256::new();
    for s in [sender, conversation, parent, subject, &priority.to_string()] {
        field(&mut h, s.as_bytes())
    }
    h.update(format!("r{}:", to.len()));
    for s in to {
        field(&mut h, s.as_bytes())
    }
    field(&mut h, body);
    if finished {
        field(&mut h, b"final")
    }
    if !intent.is_empty() {
        field(&mut h, format!("intent/{intent}").as_bytes())
    }
    if due != 0 {
        field(&mut h, format!("due/{due}").as_bytes())
    }
    if !transport.is_empty() {
        field(&mut h, b"transport");
        field(&mut h, transport)
    }
    h.finalize().to_vec()
}
pub fn file(name: &str, data: &str) -> Result<Vec<u8>> {
    let raw = STANDARD.decode(data).map_err(|_| BAD)?;
    Ok(Sha256::new()
        .chain_update(name)
        .chain_update([0])
        .chain_update(raw)
        .finalize()
        .to_vec())
}
#[test]
fn all_go_vectors() {
    let cases: Vec<V> =
        serde_json::from_str(include_str!("../tests/submission-digests.json")).unwrap();
    assert_eq!(cases.len(), 18);
    for case in cases {
        let m = &case["message"];
        let s = |key: &str| m[key].as_str().unwrap_or_default();
        let d = digest(
            s("Sender"),
            s("ConversationID"),
            s("ParentID"),
            s("Subject"),
            m["Priority"].as_i64().unwrap_or_default(),
            &serde_json::from_value::<Vec<String>>(m["Recipients"].clone()).unwrap(),
            &STANDARD.decode(s("Body")).unwrap(),
            m["Final"] == true,
            s("Intent"),
            m["Due"].as_i64().unwrap_or(0),
            &STANDARD.decode(s("ExternalPayloadDigest")).unwrap(),
        );
        assert_eq!(hex(&d), case["sha256"], "{}", case["name"])
    }
}
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
