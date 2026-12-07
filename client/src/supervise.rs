//! The configuration of `notify serve` and `notify supervise`, read the way the Go client reads it.
//! A configuration may name a command to run, so it must be a plain file, not a link, that belongs
//! to the user running it and that nobody else may write.

// The loops that use these come in the next commits.
#![allow(dead_code)]

use crate::{json, text, Result};
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

#[derive(Debug, Default, PartialEq)]
pub struct SuperviseConfig {
    pub wake: Vec<String>,
    pub agents: Vec<String>,
    pub onboard: Vec<String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct ServeConfig {
    /// A command that wakes any agent, used instead of tmux.
    pub wake: Vec<String>,
    /// The tmux program, and the sockets to look in, first match first.
    pub tmux: String,
    pub tmux_sockets: Vec<String>,
    /// Profiles this process leaves alone.
    pub skip: Vec<String>,
    /// Whether paired workspaces are watched for new agents. On unless false.
    pub onboard: Option<bool>,
}

/// The bytes of a private configuration file, after the checks above.
fn read_private(path: &Path) -> Result<Vec<u8>> {
    // Without O_NONBLOCK, opening a named pipe would wait for its writer.
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| format!("configuration must be a readable file, not a link: {e}"))?;
    let info = f.metadata()?;
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    if !info.is_file() || info.uid() != me {
        return Err("configuration must be a regular file owned by the user running it".into());
    }
    if info.mode() & 0o022 != 0 {
        return Err("configuration must be writable by its owner only (chmod 600)".into());
    }
    let mut raw = Vec::new();
    f.take(1 << 20).read_to_end(&mut raw)?;
    Ok(raw)
}

/// The members of exactly one JSON object, with nothing after it.
fn one_object(raw: &[u8]) -> Result<Vec<(String, &[u8])>> {
    let end = json::value_end(raw, 0).ok_or("configuration: invalid JSON")?;
    if raw[end..].iter().any(|c| !b" \t\r\n".contains(c)) {
        return Err("configuration: unexpected data after the object".into());
    }
    json::members(&raw[..end]).ok_or_else(|| "configuration: invalid JSON".into())
}

/// Go's strict decoder: a member the configuration does not define is refused.
fn only_known(members: &[(String, &[u8])], known: &[&str]) -> Result<()> {
    for (key, _) in members {
        if !known.iter().any(|k| json::names(key, k)) {
            return Err(format!("configuration: unknown field {key:?}").into());
        }
    }
    Ok(())
}

/// A list of strings; absent or null is empty, anything else is refused.
fn string_list(members: &[(String, &[u8])], field: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for (key, raw) in members {
        if json::names(key, field) && *raw != b"null" {
            out = json::elements(raw)
                .ok_or("configuration: expected a list of strings")?
                .into_iter()
                .map(|e| json::text(e).ok_or("configuration: expected a list of strings"))
                .collect::<std::result::Result<_, _>>()?;
        }
    }
    Ok(out)
}

fn absolute(path: &str) -> bool {
    path.starts_with('/')
}

pub fn parse_supervise(raw: &[u8]) -> Result<SuperviseConfig> {
    let members = one_object(raw)?;
    only_known(&members, &["wake", "agents", "onboard"])?;
    let c = SuperviseConfig {
        wake: string_list(&members, "wake")?,
        agents: string_list(&members, "agents")?,
        onboard: string_list(&members, "onboard")?,
    };
    if c.agents.is_empty() && c.onboard.is_empty() {
        return Err("configuration names no agents and no onboarding workspace".into());
    }
    if !c.agents.is_empty() && !c.wake.first().is_some_and(|w| absolute(w)) {
        return Err("configuration: wake must start with an absolute path".into());
    }
    let mut seen: Vec<&str> = Vec::new();
    for name in &c.agents {
        if !text::safe_name(name) || seen.contains(&name.as_str()) {
            return Err(format!("configuration: invalid or repeated agent {name:?}").into());
        }
        seen.push(name);
    }
    for origin in &c.onboard {
        if !text::valid_origin(origin) || seen.contains(&origin.as_str()) {
            return Err(format!("configuration: invalid or repeated workspace {origin:?}").into());
        }
        seen.push(origin);
    }
    Ok(c)
}

pub fn read_supervise(path: &Path) -> Result<SuperviseConfig> {
    parse_supervise(&read_private(path)?)
}

pub fn parse_serve(raw: &[u8]) -> Result<ServeConfig> {
    let members = one_object(raw)?;
    only_known(&members, &["wake", "tmux", "tmux_sockets", "skip", "onboard"])?;
    let mut onboard = None;
    for (key, value) in &members {
        if json::names(key, "onboard") && *value != b"null" {
            onboard = Some(match *value {
                b"true" => true,
                b"false" => false,
                _ => return Err("configuration: onboard must be true or false".into()),
            });
        }
    }
    let c = ServeConfig {
        wake: string_list(&members, "wake")?,
        tmux: json::string_field(&members, "tmux").ok_or("configuration: tmux must be a string")?,
        tmux_sockets: string_list(&members, "tmux_sockets")?,
        skip: string_list(&members, "skip")?,
        onboard,
    };
    for path in c.tmux_sockets.iter().chain(std::iter::once(&c.tmux)) {
        if !path.is_empty() && !absolute(path) {
            return Err(format!("configuration: {path:?} must be an absolute path").into());
        }
    }
    if c.wake.first().is_some_and(|w| !absolute(w)) {
        return Err("configuration: wake must start with an absolute path".into());
    }
    Ok(c)
}

/// Without the file every profile is woken through the tmux session that carries its name.
pub fn read_serve(path: &Path) -> Result<ServeConfig> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ServeConfig::default()),
        _ => parse_serve(&read_private(path)?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supervise_needs_something_to_watch_and_a_wake_command() {
        assert!(parse_supervise(br#"{"agents":["a"],"wake":["/bin/wake"]}"#).is_ok());
        assert!(parse_supervise(br#"{"agents":[],"wake":["/bin/wake"]}"#).is_err());
        assert!(parse_supervise(br#"{"agents":["a"],"wake":["wake"]}"#).is_err());
        assert!(parse_supervise(br#"{"agents":["a"]}"#).is_err());
        assert!(parse_supervise(br#"{"onboard":["https://example.com"]}"#).is_ok());
    }

    #[test]
    fn supervise_refuses_repeats_bad_names_unknown_fields_and_trailing_data() {
        let wake = r#""wake":["/bin/wake"]"#;
        assert!(parse_supervise(format!(r#"{{"agents":["a","a"],{wake}}}"#).as_bytes()).is_err());
        assert!(parse_supervise(format!(r#"{{"agents":["A"],{wake}}}"#).as_bytes()).is_err());
        assert!(parse_supervise(format!(r#"{{"agents":["a"],{wake},"x":1}}"#).as_bytes()).is_err());
        assert!(parse_supervise(format!(r#"{{"agents":["a"],{wake}}} {{}}"#).as_bytes()).is_err());
        assert!(parse_supervise(br#"{"onboard":["https://example.com","https://example.com"]}"#).is_err());
        assert!(parse_supervise(br#"{"onboard":["ftp://example.com"]}"#).is_err());
    }

    #[test]
    fn serve_defaults_and_refusals() {
        assert_eq!(parse_serve(b"{}").unwrap(), ServeConfig::default());
        let c = parse_serve(br#"{"tmux":"/usr/bin/tmux","tmux_sockets":["/tmp/s"],"skip":["x"],"onboard":false}"#).unwrap();
        assert_eq!(c.onboard, Some(false));
        assert_eq!(c.skip, ["x"]);
        assert!(parse_serve(br#"{"tmux":"tmux"}"#).is_err());
        assert!(parse_serve(br#"{"tmux_sockets":["s"]}"#).is_err());
        assert!(parse_serve(br#"{"wake":["wake"]}"#).is_err());
        assert!(parse_serve(br#"{"onboard":"yes"}"#).is_err());
        assert!(parse_serve(br#"{"nope":1}"#).is_err());
    }

    #[test]
    fn a_file_that_others_can_write_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("oai-serve-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("serve.json");
        std::fs::write(&path, "{}").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666)).unwrap();
        assert!(read_serve(&path).is_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(read_serve(&path).is_ok());
        let link = dir.join("link.json");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(read_serve(&link).is_err());
        assert_eq!(read_serve(&dir.join("absent.json")).unwrap(), ServeConfig::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
