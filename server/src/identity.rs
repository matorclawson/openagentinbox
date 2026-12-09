//! The identity a credential names: the mailbox, and the address and sending right a mail domain adds to it.

use crate::json;
use rusqlite::{Connection, OptionalExtension};

/// The daemon's email settings, which it reads from its environment and this service reads from the same names.
#[derive(Clone, Default)]
pub struct Email {
    /// A domain or a socket was configured, so the daemon has email.
    pub configured: bool,
    pub domain: String,
    pub relay: bool,
    pub senders: Vec<String>,
}

impl Email {
    pub fn from_env() -> Email {
        let get = |name: &str| std::env::var(name).unwrap_or_default();
        let domain = get("INBOX_EMAIL_DOMAIN").to_lowercase();
        Email {
            configured: !domain.is_empty() || !get("INBOX_EMAIL_SOCKET").is_empty(),
            domain,
            relay: !get("INBOX_EMAIL_RELAY").is_empty(),
            senders: get("INBOX_EMAIL_SENDERS")
                .split_whitespace()
                .map(str::to_string)
                .collect(),
        }
    }
}

/// The first text a query gives, or None when there is no row, a null or any failure, as the daemon's
/// `QueryRow(...).Scan(...) == nil` has it.
fn first_text(c: &Connection, sql: &str) -> Option<String> {
    c.query_row(sql, [], |r| r.get::<_, String>(0)).ok()
}

fn dns_name(label: &str) -> bool {
    let b = label.as_bytes();
    !b.is_empty()
        && b.len() <= 63
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && b[0] != b'-'
        && b[b.len() - 1] != b'-'
}

fn valid_domain(domain: &str) -> bool {
    domain.len() <= 253 && domain.contains('.') && domain.split('.').all(dns_name)
}

pub fn valid_email(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    let atom = |c: char| c.is_ascii_alphanumeric() || ".!#$%&'*+/=?^_`{|}~-".contains(c);
    address.len() <= 254
        && (1..=64).contains(&local.len())
        && local.chars().all(atom)
        && !local.contains("..")
        && !local.starts_with('.')
        && !local.ends_with('.')
        && valid_domain(&domain.to_lowercase())
}

/// The domain mail addresses are built on: the one chosen, else the configured one, else the first that is active.
fn primary_domain(c: &Connection, email: &Email) -> String {
    if let Some(chosen) = first_text(c, "SELECT domain FROM mail_defaults WHERE singleton=1") {
        return chosen;
    }
    if email.configured && !email.domain.is_empty() {
        return email.domain.clone();
    }
    first_text(
        c,
        "SELECT domain FROM mail_domains WHERE active=1 ORDER BY rowid LIMIT 1",
    )
    .unwrap_or_default()
}

fn may_send(c: &Connection, email: &Email, mailbox: &str) -> bool {
    if !email.configured || !email.relay {
        return false;
    }
    match c
        .query_row(
            "SELECT enabled FROM mail_sender_policy WHERE box=?",
            [mailbox],
            |r| r.get::<_, i64>(0),
        )
        .optional()
    {
        Ok(Some(enabled)) => enabled == 1,
        Ok(None) => email.senders.iter().any(|s| s == mailbox),
        Err(_) => false,
    }
}

/// The answer to whoami for an agent, or None when the mailbox has no current address.
pub fn whoami(c: &Connection, email: &Email, mailbox: &str) -> rusqlite::Result<Option<String>> {
    let found = c
        .query_row(
            "SELECT id,address FROM mailbox_ids JOIN addresses USING(box) WHERE box=? AND current=1",
            [mailbox],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    let Some((id, name)) = found else {
        return Ok(None);
    };
    let mut fields = vec![
        ("mailbox_id", json::quote(&id)),
        ("name", json::quote(&name)),
        ("original_address", json::quote(mailbox)),
    ];
    let domain = primary_domain(c, email);
    if !domain.is_empty() {
        let local = if valid_email(&format!("{name}@{domain}")) {
            name
        } else {
            format!("agent+{id}")
        };
        fields.push(("email_address", json::quote(&format!("{local}@{domain}"))));
        fields.push((
            "external_send_enabled",
            may_send(c, email, mailbox).to_string(),
        ));
    }
    Ok(Some(json::object(&fields)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for good in [
            "a@b.example",
            "agent+x@b.example",
            "a.b@b-c.example",
            "A@B.EXAMPLE",
        ] {
            assert!(valid_email(good), "{good}");
        }
        for bad in [
            "a@b",
            "@b.example",
            "a..b@b.example",
            ".a@b.example",
            "a.@b.example",
            "a b@b.example",
            "a@-b.example",
            "a@b..example",
        ] {
            assert!(!valid_email(bad), "{bad}");
        }
        assert!(!valid_email(&format!("{}@b.example", "a".repeat(65))));
    }
}
