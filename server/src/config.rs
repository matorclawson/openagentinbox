//! Where the store is and where to listen, from the variables the daemon reads for the same things.

use std::path::PathBuf;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

pub const VERSION: &str = include_str!("../../VERSION");

pub struct Config {
    pub store: PathBuf,
    pub listen: String,
    pub port: u16,
    pub instance: String,
}

fn env(name: &str, default: impl Into<String>) -> String {
    match std::env::var(name) {
        Ok(v) if !v.is_empty() => v,
        _ => default.into(),
    }
}

/// An origin is a scheme and a host and nothing else: HTTPS, or HTTP to this machine.
pub fn valid_origin(raw: &str) -> bool {
    let (secure, host) = match (raw.strip_prefix("https://"), raw.strip_prefix("http://")) {
        (Some(host), _) => (true, host),
        (None, Some(host)) => (false, host),
        _ => return false,
    };
    if host.is_empty() || host.contains(['/', '?', '#', '@', ' ', '%']) {
        return false;
    }
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    secure || matches!(name, "localhost" | "127.0.0.1" | "::1")
}

fn random_hex() -> Result<String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let home = std::env::var("HOME").map_err(|_| "HOME is not set")?;
        let dir = env(
            "INBOX_DATA",
            if cfg!(target_os = "macos") {
                format!("{home}/Library/Application Support/ac.zeo.openagentinbox/server")
            } else {
                format!("{home}/.local/share/ac.zeo.openagentinbox/server")
            },
        );
        let port_text = env("INBOX_PORT", "4312");
        let port: u16 = port_text.parse().map_err(|_| "INBOX_PORT is not a port")?;
        let origin = env("INBOX_ORIGIN", format!("http://127.0.0.1:{port}"));
        let listen = env("INBOX_LISTEN", "127.0.0.1");
        if !valid_origin(&origin)
            || !(listen == "127.0.0.1" || listen == "0.0.0.0" && origin.starts_with("https://"))
        {
            return Err("invalid origin or bind address".into());
        }
        let instance = match std::env::var("INBOX_DEPLOY_INSTANCE") {
            Ok(v) if !v.is_empty() => v,
            _ => random_hex()?,
        };
        Ok(Config {
            store: PathBuf::from(dir).join("console.sqlite"),
            listen,
            port,
            instance,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        for good in [
            "https://a.example",
            "http://localhost:1",
            "http://127.0.0.1",
            "http://[::1]:80",
        ] {
            assert!(valid_origin(good), "{good}");
        }
        for bad in [
            "http://a.example",
            "https://",
            "https://a/",
            "https://u@a",
            "ftp://a",
            "HTTPS://a",
        ] {
            assert!(!valid_origin(bad), "{bad}");
        }
    }
}
