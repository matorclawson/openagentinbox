//! Names, origins, escapes and times, each accepted exactly where the Go client accepts it.

pub fn safe_name(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=64).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(&c))
}

pub fn credential(s: &str) -> bool {
    s.len() == 43
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

fn port(s: &str) -> bool {
    s.is_empty()
        || s.strip_prefix(':')
            .is_some_and(|p| p.bytes().all(|c| c.is_ascii_digit()))
}

/// An origin is a scheme and a host and nothing else: HTTPS, or HTTP to this machine.
pub fn valid_origin(raw: &str) -> bool {
    let (secure, host) = match (raw.strip_prefix("https://"), raw.strip_prefix("http://")) {
        (Some(host), _) => (true, host),
        (None, Some(host)) => (false, host),
        _ => return false,
    };
    let allowed = |c: char| {
        !c.is_ascii() || c.is_ascii_alphanumeric() || "-._~!$&'()*+,;=:[]<>\"".contains(c)
    };
    if host.is_empty() || !host.chars().all(allowed) {
        return false;
    }
    let name = if let Some(rest) = host.strip_prefix('[') {
        let Some((address, after)) = rest.split_once(']') else {
            return false;
        };
        if address.parse::<std::net::Ipv6Addr>().is_err() || !port(after) {
            return false;
        }
        address
    } else {
        let end = host.find(':').unwrap_or(host.len());
        if host.contains(['[', ']']) || !port(&host[end..]) {
            return false;
        }
        &host[..end]
    };
    secure || matches!(name, "localhost" | "127.0.0.1" | "::1")
}

/// Whether two origins are both valid and name the same host, whatever their schemes and ports.
pub fn same_host(origin: &str, other: &str) -> bool {
    fn name(raw: &str) -> &str {
        let host = raw.split_once("://").map_or("", |(_, host)| host);
        match host.strip_prefix('[') {
            Some(rest) => rest.split(']').next().unwrap_or(""),
            None => host.split(':').next().unwrap_or(""),
        }
    }
    valid_origin(origin) && valid_origin(other) && name(origin).eq_ignore_ascii_case(name(other))
}

fn escape(s: &[u8], keep: &[u8], plus: bool) -> String {
    let mut out = String::new();
    for &c in s {
        if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) || keep.contains(&c) {
            out.push(c as char);
        } else if plus && c == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
    }
    out
}

pub fn query_escape(s: &[u8]) -> String {
    escape(s, b"", true)
}

pub fn path_escape(s: &[u8]) -> String {
    escape(s, b"$&+=:@", false)
}

fn number(b: &[u8]) -> Option<i64> {
    (!b.is_empty() && b.iter().all(u8::is_ascii_digit))
        .then(|| b.iter().fold(0, |n, c| n * 10 + i64::from(c - b'0')))
}

/// Days from 1970-01-01 in the proleptic Gregorian calendar.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// Unix milliseconds of an RFC 3339 time.
/// A Unix time in UTC as Go writes `time.RFC3339`: `2026-12-06T03:04:05Z`.
pub fn rfc3339_utc(secs: i64) -> String {
    let (days, rest) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Days since 1970-01-01 to a calendar date (Howard Hinnant's civil_from_days).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

pub fn rfc3339_millis(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' {
        return None;
    }
    let (year, month, day) = (number(&b[0..4])?, number(&b[5..7])?, number(&b[8..10])?);
    let colon = 11 + b[11..].iter().position(|&c| c == b':')?;
    if !(12..=13).contains(&colon) || b.len() < colon + 6 || b[colon + 3] != b':' {
        return None;
    }
    let (hour, minute, second) = (
        number(&b[11..colon])?,
        number(&b[colon + 1..colon + 3])?,
        number(&b[colon + 4..colon + 6])?,
    );
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let length = match month {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if day < 1 || day > length || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let mut rest = &b[colon + 6..];
    let mut millis = 0;
    if matches!(rest.first(), Some(b'.' | b',')) {
        let end = 1 + rest[1..].iter().take_while(|c| c.is_ascii_digit()).count();
        if end == 1 {
            return None;
        }
        for place in 1..4 {
            millis = millis * 10
                + rest[1..end]
                    .get(place - 1)
                    .map_or(0, |c| i64::from(c - b'0'));
        }
        rest = &rest[end..];
    }
    let offset = match rest {
        b"Z" => 0,
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            let (h, m) = (number(&[*h1, *h2])?, number(&[*m1, *m2])?);
            if h > 24 || m > 60 {
                return None;
            }
            (h * 3600 + m * 60) * if *sign == b'+' { 1 } else { -1 }
        }
        _ => return None,
    };
    Some(
        (days(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - offset) * 1000
            + millis,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_host_may_differ_in_port_only() {
        assert!(same_host("https://a.example", "https://A.example:4311"));
        assert!(same_host("http://127.0.0.1:1", "http://127.0.0.1:2"));
        assert!(same_host("http://[::1]:1", "http://[::1]"));
        assert!(!same_host("https://a.example", "https://b.example"));
        assert!(!same_host(
            "https://a.example",
            "https://a.example.evil.example"
        ));
        assert!(!same_host("https://a.example", "http://a.example"));
        assert!(!same_host(
            "https://a.example",
            "https://a.example@b.example"
        ));
    }

    #[test]
    fn origins() {
        for good in [
            "https://a.example",
            "https://a.example:8443",
            "http://localhost:1",
            "http://127.0.0.1",
            "http://[::1]:80",
        ] {
            assert!(valid_origin(good), "{good}");
        }
        for bad in [
            "HTTPS://a",
            "https://",
            "https://a/",
            "https://u@a",
            "https://a?x",
            "https://a b",
            "https://a%41",
            "http://localhost.",
            "http://a.example",
            "http://::1",
            "https://[a]",
            "https://a:x",
            "ftp://a",
        ] {
            assert!(!valid_origin(bad), "{bad}");
        }
    }

    #[test]
    fn times() {
        assert_eq!(rfc3339_millis("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            rfc3339_millis("2026-12-06T03:04:05.6789+01:30"),
            Some(1_796_520_845_678)
        );
        assert_eq!(rfc3339_millis("2026-02-29T00:00:00Z"), None);
        assert_eq!(rfc3339_millis("2026-12-06 03:04:05Z"), None);
    }

    #[test]
    fn a_unix_time_is_written_as_go_writes_rfc3339() {
        assert_eq!(rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_utc(-1), "1969-12-31T23:59:59Z");
        for stamp in [
            "2026-12-06T03:04:05Z",
            "2024-02-29T23:59:59Z",
            "2000-03-01T00:00:00Z",
            "1999-12-31T12:00:00Z",
        ] {
            let secs = rfc3339_millis(stamp).unwrap() / 1000;
            assert_eq!(rfc3339_utc(secs), stamp);
        }
    }
}
