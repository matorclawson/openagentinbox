// Provider secrets stay in worker processes. No redirects and no environment proxy.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{env, io::Read};
type Any<T> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Edge {
    client: reqwest::Client,
    port: u16,
    key: String,
}
impl Edge {
    async fn call(&self, op: &str, b: V) -> Any<V> {
        let r = self
            .client
            .post(format!("http://127.0.0.1:{}/api/channel/{op}", self.port))
            .bearer_auth(&self.key)
            .json(&b)
            .send()
            .await?;
        if !r.status().is_success() {
            return Err(format!("channel {op} refused {}", r.status()).into());
        }
        Ok(r.json().await?)
    }
    async fn telegram(&self, bot: &str, op: &str, b: V) -> Any<V> {
        let r = self
            .client
            .post(format!("https://api.telegram.org/bot{bot}/{op}"))
            .json(&b)
            .send()
            .await
            .map_err(|_| "telegram transport")?;
        let v: V = r.json().await.map_err(|_| "telegram response")?;
        if v["ok"] != true {
            return Err("telegram refused".into());
        }
        Ok(v["result"].clone())
    }
}
pub async fn run(args: &[String]) -> Any<()> {
    let e = Edge {
        client: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(20))
            .build()?,
        port: env::var("INBOX_PORT").unwrap_or("4310".into()).parse()?,
        key: env::var("CHANNEL_TOKEN")?,
    };
    let info = e.call("info", json!({})).await?;
    let mode = args.first().ok_or("worker email | telegram | receive")?;
    if mode == "email-in" {
        let recipient = env::var("ENVELOPE_TO")?;
        if info["kind"] != "email" || info["address"] != recipient {
            return Err("wrong envelope recipient".into());
        }
        let mut raw = vec![];
        std::io::stdin().take(180001).read_to_end(&mut raw)?;
        let mut event = email::parse(
            &raw,
            &env::var("ENVELOPE_FROM")?,
            &recipient,
            &env::var("DELIVERY_ID")?,
        )?;
        event["raw"] = json!(STANDARD.encode(raw));
        println!("{}", e.call("receive", event).await?);
        return Ok(());
    }
    if mode == "receive" {
        let mut s = String::new();
        std::io::stdin().take(262145).read_to_string(&mut s)?;
        if s.len() > 262144 {
            return Err("oversize event".into());
        }
        println!(
            "{}",
            e.call("receive", serde_json::from_str::<Strict>(&s)?.0)
                .await?
        );
        return Ok(());
    }
    if info["kind"] != *mode {
        return Err("wrong endpoint".into());
    }
    let mut offset = info["cursor"].as_i64().ok_or("cursor")?;
    let mut relay = 0;
    let bot = match mode.as_str() {
        "telegram" => {
            let t = env::var("TELEGRAM_BOT_TOKEN")?;
            let me = e.telegram(&t, "getMe", json!({})).await?;
            if info["address"]
                != format!(
                    "@{}",
                    me["username"]
                        .as_str()
                        .ok_or("bot name")?
                        .to_ascii_lowercase()
                )
            {
                return Err("bot mismatch".into());
            }
            t
        }
        "email" => {
            relay = env::var("SMTP_LOOPBACK_PORT")?.parse::<u16>()?;
            if relay == 0 {
                return Err("invalid port".into());
            }
            String::new()
        }
        _ => return Err("unsupported worker".into()),
    };
    loop {
        let job = e.call("claim", json!({})).await?;
        if !job.is_null() {
            let status = std::cell::Cell::new("retryable");
            let mut delay = 0;
            let proof = if relay != 0 {
                smtp(&job, relay, &status).ok()
            } else {
                let result = e
                    .client
                    .post(format!("https://api.telegram.org/bot{bot}/sendMessage"))
                    .json(&json!({"chat_id":job["to"],"text":job["body"]}))
                    .send()
                    .await;
                status.set("uncertain");
                match result {
                    Err(err) => {
                        if err.is_connect() {
                            status.set("retryable")
                        }
                        None
                    }
                    Ok(response) => match response.json::<V>().await {
                        Ok(v) if v["ok"] == true => {
                            v["result"]["message_id"].as_i64().map(|id| id.to_string())
                        }
                        Ok(v) if v["ok"] == false => {
                            match v["error_code"].as_i64() {
                                Some(429) => {
                                    status.set("retryable");
                                    delay = v["parameters"]["retry_after"].as_i64().unwrap_or(0)
                                }
                                Some(400..=499) => status.set("failed"),
                                _ => {}
                            }
                            None
                        }
                        _ => None,
                    },
                }
            };
            if proof.is_some() {
                status.set("sent")
            }
            e.call("finish",json!({"id":job["id"],"attempt":job["attempt"],"status":status.get(),"retryAfter":delay,"evidence":proof.unwrap_or_else(||format!("{} delivery outcome",status.get()))})).await?;
        }
        if args.iter().any(|s| s == "--once") {
            return Ok(());
        }
        if relay != 0 {
            if job.is_null() {
                tokio::time::sleep(Duration::from_secs(1)).await
            }
            continue;
        }
        let updates=e.telegram(&bot,"getUpdates",json!({"offset":offset,"timeout":if job.is_null(){2}else{0},"allowed_updates":["message"]})).await?;
        for u in updates.as_array().ok_or("bad updates")? {
            offset = e.call("telegram-update", u.clone()).await?["cursor"]
                .as_i64()
                .ok_or("cursor")?;
        }
    }
}
fn build_mail(job: &V) -> Any<lettre::Message> {
    use lettre::message::{
        Attachment, MultiPart, SinglePart,
        header::{ContentTransferEncoding, ContentType},
    };
    let from = job["from"].as_str().ok_or("from")?;
    let to = job["to"].as_str().ok_or("to")?;
    let subject = job["subject"].as_str().ok_or("subject")?;
    if !channels::valid("email", from, true)
        || !channels::valid("email", to, false)
        || subject.contains(['\r', '\n', '\0'])
    {
        return Err("invalid mail headers".into());
    }
    let mid = Uuid::parse_str(job["id"].as_str().ok_or("id")?)?;
    let domain = from.split_once('@').ok_or("domain")?.1;
    let builder = lettre::Message::builder()
        .from(from.parse()?)
        .to(to.parse()?)
        .subject(subject)
        .message_id(Some(format!("<{mid}@{domain}>")));
    let text = SinglePart::builder()
        .header(ContentType::TEXT_PLAIN)
        .header(ContentTransferEncoding::Base64)
        .body(job["body"].as_str().ok_or("body")?.to_owned());
    if let Some(name) = job["fileName"].as_str() {
        if !email::safe_name(name) {
            return Err("invalid filename".into());
        }
        let bytes = STANDARD.decode(job["fileData"].as_str().ok_or("missing file")?)?;
        let file = Attachment::new(name.to_owned())
            .body(bytes, ContentType::parse("application/octet-stream")?);
        Ok(builder.multipart(MultiPart::mixed().singlepart(text).singlepart(file))?)
    } else {
        Ok(builder.singlepart(text)?)
    }
}
fn smtp(job: &V, port: u16, status: &std::cell::Cell<&'static str>) -> Any<String> {
    use lettre::{SmtpTransport, Transport};
    status.set("failed");
    let message = build_mail(job)?;
    let relay = SmtpTransport::builder_dangerous("127.0.0.1")
        .port(port)
        .timeout(Some(Duration::from_secs(10)))
        .build();
    status.set("uncertain");
    match relay.send(&message) {
        Ok(reply) => Ok(format!("local SMTP relay accepted {}", reply.code())),
        Err(err) => {
            if err.is_transient() {
                status.set("retryable")
            } else if err.is_permanent() {
                status.set("failed")
            }
            Err(err.into())
        }
    }
}
