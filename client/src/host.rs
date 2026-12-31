//! This machine's pairing with a workspace, and the roster tickets made from it.

use crate::{files, http, http::Http, json, text, Result, Stop};
use base64::engine::{general_purpose::URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, ErrorKind, IsTerminal, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn file_id(value: &str) -> String {
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn path(home: &Path, origin: &str) -> Result<PathBuf> {
    Ok(crate::paths::config_dir(home)?
        .join("hosts")
        .join(file_id(origin))
        .join("host.json"))
}

pub fn name() -> Result<String> {
    let mut buffer = [0u8; 512];
    // SAFETY: the buffer is writable for the length given.
    if unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Ok(String::from_utf8_lossy(&buffer[..end]).into_owned())
}

/// At most 256 bytes of standard input, without the space around them.
pub fn secret_from_stdin() -> Result<String> {
    let mut raw = Vec::new();
    std::io::stdin().lock().take(256).read_to_end(&mut raw)?;
    Ok(String::from_utf8_lossy(&raw).trim().to_string())
}

fn stty(arguments: &str) -> Result<Vec<u8>> {
    let out = Command::new("stty")
        .arg(arguments)
        .stdin(Stdio::inherit())
        .output()?;
    if !out.status.success() {
        return Err("stty failed".into());
    }
    Ok(out.stdout)
}

/// Turns the terminal's echo back on, also when a signal ends the program.
pub fn restore_terminal(stop: &Stop) {
    if let Some(before) = stop.terminal.lock().ok().and_then(|mut t| t.take()) {
        let _ = stty(&before);
        eprintln!();
    }
}

fn pairing_code(stop: &Stop) -> Result<String> {
    let typed = std::io::stdin().is_terminal();
    if typed {
        let before =
            stty("-g").map_err(|_| "cannot read terminal settings; supply the token on stdin")?;
        stty("-echo")?;
        if let Ok(mut t) = stop.terminal.lock() {
            *t = Some(String::from_utf8_lossy(&before).trim().to_string());
        }
        eprint!("Paste the pairing token from Agents and press Enter: ");
    }
    let mut line = Vec::new();
    let read = std::io::stdin()
        .lock()
        .take(256)
        .read_until(b'\n', &mut line);
    restore_terminal(stop);
    read?;
    let code = String::from_utf8_lossy(&line).trim().to_string();
    if code.len() != 43 {
        return Err("expected the pairing token from the browser".into());
    }
    Ok(code)
}

pub fn login(http: &Http, home: &Path, origin: &str, stop: &Stop) -> Result<()> {
    if !text::valid_origin(origin) {
        return Err("invalid workspace origin".into());
    }
    let code = pairing_code(stop)?;
    let active = path(home, origin)?;
    let pending = files::parent(&active).join(format!("pending-{}", file_id(&code)));
    // The new private key is saved before the exchange, so a lost answer can be recovered.
    let p = files::ensure(&crate::paths::writable(&pending)?, origin, "host")?;
    let body = json::object(&[
        ("code", json::quote(&code)),
        ("label", json::quote(&name()?)),
    ]);
    let answer = match http.api(&p, "pair", Some(body), None) {
        Ok(answer) => answer,
        Err(refused) if http::status_of(&refused) == Some(403) => {
            match http.api(&p, "pair/status", None, None) {
                Ok(answer) => answer,
                Err(e) => {
                    if http::status_of(&e) == Some(401) {
                        let _ = fs::remove_file(&pending);
                    }
                    return Err(refused);
                }
            }
        }
        Err(e) => return Err(e),
    };
    fs::rename(&pending, &active)?;
    std::io::stdout().write_all(&answer)?;
    Ok(())
}

pub fn info(http: &Http, origin: &str) -> Result<()> {
    let host = name()?;
    let anonymous = files::Profile {
        origin: origin.into(),
        ..Default::default()
    };
    let answer = http.api(&anonymous, "peer", None, None)?;
    let members = json::members(&answer).ok_or("unexpected answer")?;
    let ip = json::string_field(&members, "ip").ok_or("unexpected answer")?;
    println!(
        "{}",
        json::object(&[("hostname", json::quote(&host)), ("ip", json::quote(&ip))])
    );
    Ok(())
}

fn roster(answer: &[u8]) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for (key, raw) in json::members(answer)? {
        if json::names(&key, "names") {
            names = if raw == b"null" {
                Vec::new()
            } else {
                json::elements(raw)?
                    .into_iter()
                    .map(|e| {
                        if e == b"null" {
                            Some(String::new())
                        } else {
                            json::text(e)
                        }
                    })
                    .collect::<Option<_>>()?
            };
        }
    }
    Some(names)
}

/// `tickets` asks as this paired machine; `handshake` asks with a host secret from standard input.
pub fn tickets(
    http: &Http,
    home: &Path,
    command: &str,
    origin: &str,
    directory: &str,
) -> Result<()> {
    let (secret, answer) = if command == "tickets" {
        let p = files::read_profile(&path(home, origin)?)?;
        let answer = http.api(&p, "pair/tickets", Some("{}".into()), None)?;
        (p.token, answer)
    } else {
        let secret = secret_from_stdin()?;
        let p = files::Profile {
            origin: origin.into(),
            token: secret.clone(),
            ..Default::default()
        };
        let body = json::object(&[("host", json::quote(&name()?))]);
        let answer = http.api(&p, "handshake", Some(body), None)?;
        (secret, answer)
    };
    let names = roster(&answer).ok_or("unexpected answer")?;
    let directory_path = Path::new(directory);
    files::private_dir(directory_path)?;
    if !fs::symlink_metadata(directory_path)
        .is_ok_and(|m| m.is_dir() && m.permissions().mode() & 0o077 == 0)
    {
        return Err("ticket directory must be private".into());
    }
    for n in &names {
        if !text::safe_name(n) {
            return Err("invalid name in roster".into());
        }
        let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())?;
        mac.update(n.as_bytes());
        let ticket = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        let destination = directory_path.join(format!("{n}.ticket"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&destination)
        {
            Ok(mut f) => writeln!(f, "{ticket}")?,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                if !fs::read(&destination)
                    .is_ok_and(|old| String::from_utf8_lossy(&old).trim() == ticket)
                {
                    return Err(
                        format!("conflicting ticket file: {}", destination.display()).into(),
                    );
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    println!("Prepared {} per-agent tickets in {directory}", names.len());
    Ok(())
}
