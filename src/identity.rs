//! Identity-only OIDC. The old delegation protocol is a separate trust domain.
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as URL};
use std::sync::Mutex;
#[cfg(test)]
const ISSUER: &str = "https://issuer.example";
const DISABLED: Error = Error(503, "OpenPassword identity metadata unavailable");
#[derive(Clone)]
struct Config {
    issuer: String,
    app: String,
    authorize: reqwest::Url,
    exchange: reqwest::Url,
    kid: String,
    key: Vec<u8>,
    redirect: String,
}
fn issuer_origin(raw: &str) -> Result<String> {
    let u = reqwest::Url::parse(raw).map_err(|_| DISABLED)?;
    if u.scheme() != "https" || u.origin().ascii_serialization() != raw {
        return Err(DISABLED);
    }
    Ok(raw.to_owned())
}
#[test]
fn issuer_is_a_canonical_https_origin() {
    assert!(issuer_origin("https://login.example:8443").is_ok());
    for v in [
        "https://a/b",
        "https://user@a",
        "http://login.example",
        "https://a?b",
        "https://a#b",
        "",
    ] {
        assert!(issuer_origin(v).is_err())
    }
}
fn config(origin: &str) -> Result<Config> {
    let get = |s: &str| {
        std::env::var(s)
            .ok()
            .filter(|s| !s.is_empty())
            .ok_or(DISABLED)
    };
    let issuer = issuer_origin(&get("OPENPASSWORD_ORIGIN")?)?;
    let endpoint = |name: &str| -> Result<reqwest::Url> {
        let u = reqwest::Url::parse(&get(name)?).map_err(|_| DISABLED)?;
        if u.origin().ascii_serialization() != issuer
            || u.query().is_some()
            || u.fragment().is_some()
            || !u.username().is_empty()
            || u.password().is_some()
        {
            return Err(DISABLED);
        }
        Ok(u)
    };
    let key = URL
        .decode(get("OPENPASSWORD_ED25519_X")?)
        .map_err(|_| DISABLED)?;
    if key.len() != 32 || !origin.starts_with("https://") {
        return Err(DISABLED);
    }
    Ok(Config {
        issuer: issuer.clone(),
        app: get("OPENPASSWORD_APP")?,
        authorize: endpoint("OPENPASSWORD_AUTHORIZATION_ENDPOINT")?,
        exchange: endpoint("OPENPASSWORD_TOKEN_ENDPOINT")?,
        kid: get("OPENPASSWORD_KID")?,
        key,
        redirect: format!("{origin}/api/callback"),
    })
}
pub fn recovery_origin(origin: &str) -> Option<String> {
    config(origin).ok().map(|c| c.issuer)
}
pub fn available(origin: &str) -> bool {
    config(origin).is_ok()
}
struct Attempt {
    browser: String,
    verifier: String,
    nonce: String,
    expires: i64,
    session: String,
}
static PENDING: std::sync::LazyLock<Mutex<HashMap<String, Attempt>>> =
    std::sync::LazyLock::new(Default::default);
pub async fn begin(db: Db, session: String) -> Result<Response> {
    let mut cfg = config(&db.origin)?;
    let state = token();
    let browser = token();
    let nonce = token();
    let verifier = token();
    let challenge = URL.encode(Sha256::digest(verifier.as_bytes()));
    cfg.authorize.query_pairs_mut().extend_pairs([
        ("client_id", &*cfg.app),
        ("response_type", "code"),
        ("scope", "openid"),
        ("redirect_uri", &cfg.redirect),
        ("state", &state),
        ("nonce", &nonce),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    let mut pending = PENDING.lock().map_err(|_| DISABLED)?;
    pending.retain(|_, v| v.expires > now());
    if pending.len() >= 256 {
        return Err(Error(429, "too many pending logins"));
    }
    pending.insert(
        hash(&state),
        Attempt {
            browser: hash(&browser),
            verifier,
            nonce,
            expires: now() + 300000,
            session,
        },
    );
    Ok((
        [(
            "set-cookie",
            format!(
                "__Host-oai_pair={browser}; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=300"
            ),
        )],
        Json(json!({"url":cfg.authorize.as_str()})),
    )
        .into_response())
}
fn claims(jwt: &str, cfg: &Config, nonce: &str) -> Result<(String, i64)> {
    let mut parts = jwt.split('.');
    let (Some(a), Some(b), Some(sig), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(DENY);
    };
    let parse = |s: &str| -> Result<V> {
        serde_json::from_slice::<Strict>(&URL.decode(s).map_err(|_| DENY)?)
            .map(|x| x.0)
            .map_err(|_| DENY)
    };
    let h = parse(a)?;
    if h["alg"] != "EdDSA"
        || h["kid"] != cfg.kid
        || h.get("crit").is_some()
        || !openagentinbox_update::identity_signature(
            &cfg.key,
            format!("{a}.{b}").as_bytes(),
            &URL.decode(sig).map_err(|_| DENY)?,
        )
    {
        return Err(DENY);
    }
    let c = parse(b)?;
    let t = now() / 1000;
    let exp = c["exp"].as_i64().ok_or(DENY)?;
    let issued = c["iat"].as_i64().ok_or(DENY)?;
    if c["iss"] != cfg.issuer
        || c["aud"] != cfg.app
        || c["nonce"] != nonce
        || c.get("azp").is_some_and(|z| z != &cfg.app)
        || exp <= t
        || exp <= issued
        || issued > t + 30
        || issued < t - 330
        || c.get("nbf")
            .is_some_and(|x| x.as_i64().is_none_or(|v| v > t))
    {
        return Err(DENY);
    }
    let sub = field(&c, "sub")?;
    if sub.is_empty() || sub.len() > 255 {
        return Err(DENY);
    }
    Ok((json!([cfg.issuer, sub]).to_string(), (exp - t).min(3600)))
}
pub async fn callback(db: Db, q: Args, h: HeaderMap) -> Result<Response> {
    let cfg = config(&db.origin)?;
    let browser = h
        .get("cookie")
        .and_then(|x| x.to_str().ok())
        .and_then(|s| {
            s.split(';')
                .find_map(|p| p.trim().strip_prefix("__Host-oai_pair="))
        })
        .ok_or(DENY)?;
    let attempt = PENDING
        .lock()
        .map_err(|_| DISABLED)?
        .remove(&hash(q.get("state").ok_or(DENY)?))
        .ok_or(DENY)?;
    if attempt.expires <= now() || attempt.browser != hash(browser) {
        return Err(DENY);
    }
    let params = [
        ("grant_type", "authorization_code"),
        ("code", q.get("code").ok_or(DENY)?),
        ("client_id", &cfg.app),
        ("redirect_uri", &cfg.redirect),
        ("code_verifier", &attempt.verifier),
    ];
    let mut response = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| DISABLED)?
        .post(cfg.exchange.clone())
        .form(&params)
        .send()
        .await
        .map_err(|_| DISABLED)?;
    if !response.status().is_success() {
        return Err(DENY);
    }
    let mut bytes = vec![];
    while let Some(c) = response.chunk().await.map_err(|_| DISABLED)? {
        if bytes.len() + c.len() > 65536 {
            return Err(DENY);
        }
        bytes.extend_from_slice(&c)
    }
    let Strict(reply) = serde_json::from_slice(&bytes).map_err(|_| DENY)?;
    let (principal, age) = claims(field(&reply, "id_token")?, &cfg, &attempt.nonce)?;
    let raw = token();
    let key = hash(&raw);
    db.run(true, 0, move |c, _| {
        if auth::session(c, &attempt.session)? {
            c.execute(
                "UPDATE owner SET principal=? WHERE id=1 AND principal IS NULL",
                [&principal],
            )?;
        }
        if !c.query_row(
            "SELECT EXISTS(SELECT 1 FROM owner WHERE principal=?)",
            [principal],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(DENY);
        }
        c.execute(
            "INSERT INTO sessions(key,expires) VALUES(?,?)",
            params![key, now() + age * 1000],
        )?;
        Ok(V::Null)
    })
    .await?;
    let mut res = auth::cookie(&db, &raw, age);
    *res.status_mut() = StatusCode::SEE_OTHER;
    res.headers_mut()
        .insert("location", "/activity".parse().unwrap());
    res.headers_mut()
        .insert("referrer-policy", "no-referrer".parse().unwrap());
    res.headers_mut().append(
        "set-cookie",
        "__Host-oai_pair=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0"
            .parse()
            .unwrap(),
    );
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    #[test]
    fn pinned_identity_rejects_replay_and_wrong_audience() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[22; 32]).unwrap();
        let cfg = Config {
            app: "inbox".into(),
            issuer: ISSUER.into(),
            authorize: ISSUER.parse().unwrap(),
            exchange: ISSUER.parse().unwrap(),
            kid: "test".into(),
            key: pair.public_key().as_ref().to_vec(),
            redirect: String::new(),
        };
        let head = URL.encode(br#"{"alg":"EdDSA","kid":"test"}"#);
        let t = now() / 1000;
        let make = |aud: &str, exp: i64| {
            let body = URL.encode(
                json!({"iss":ISSUER,"aud":aud,"nonce":"one","iat":t,"exp":exp,"sub":"owner"})
                    .to_string(),
            );
            let msg = format!("{head}.{body}");
            format!("{msg}.{}", URL.encode(pair.sign(msg.as_bytes()).as_ref()))
        };
        let jwt = make("inbox", t + 90);
        assert_eq!(
            claims(&jwt, &cfg, "one").unwrap().0,
            json!([ISSUER, "owner"]).to_string()
        );
        let mut wrong = cfg.clone();
        wrong.issuer = "https://other.example".into();
        assert!(claims(&jwt, &wrong, "one").is_err());
        assert!(claims(&jwt, &cfg, "two").is_err());
        assert!(claims(&make("other", t + 30), &cfg, "one").is_err());
        assert!(claims(&make("inbox", t - 30), &cfg, "one").is_err());
        assert!(claims(&(jwt + "x"), &cfg, "one").is_err());
    }
}
