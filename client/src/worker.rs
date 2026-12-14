//! Candidate onboarding worker definitions and publication; not wired into CLI yet.
use crate::{files, host, http::Http, text, Result};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command};

pub(crate) fn xml(s: &str) -> String {
    let mut out = String::from("<string>");
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            '\t' => out.push_str("&#x9;"),
            _ => out.push(c),
        }
    }
    out.push_str("</string>");
    out
}
pub(crate) fn unit_arg(s: &str) -> Result<String> {
    // Fail closed for controls until their systemd and Go escaping is verified.
    if s.chars().any(char::is_control) {
        return Err("control character in service argument".into());
    }
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '%' => out.push_str("%%"),
            '$' => out.push_str("$$"),
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(c),
        }
    }
    out.push('"');
    Ok(out)
}

fn definition(
    platform: &str,
    home: &Path,
    exe: &str,
    origin: &str,
) -> Result<(String, std::path::PathBuf, String)> {
    let hash: String = Sha256::digest(origin.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let id = format!("openagentinbox-onboard-{}", &hash[..16]);
    match platform {
        "linux" => {
            let name = format!("{id}.service");
            let body = format!("[Unit]\nDescription=OpenAgentInbox paired host onboarding\n[Service]\nExecStart={} onboard {} --watch\nRestart=on-failure\nRestartSec=60\nUMask=0077\n[Install]\nWantedBy=default.target\n", unit_arg(exe)?, unit_arg(origin)?);
            Ok((
                name.clone(),
                home.join(".config/systemd/user").join(name),
                body,
            ))
        }
        "darwin" => {
            let args = [exe, "onboard", origin, "--watch"]
                .iter()
                .map(|s| xml(s))
                .collect::<String>();
            let body = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>Label</key>{}<key>ProgramArguments</key><array>{args}</array><key>RunAtLoad</key><true/><key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict><key>ThrottleInterval</key><integer>60</integer></dict></plist>",xml(&id));
            Ok((
                id.clone(),
                home.join("Library/LaunchAgents")
                    .join(format!("{id}.plist")),
                body,
            ))
        }
        _ => Err("use onboard ORIGIN --watch with this host's process supervisor".into()),
    }
}
fn run(program: &str, args: &[&str]) -> Result<()> {
    if Command::new(program).args(args).status()?.success() {
        Ok(())
    } else {
        Err(format!("{program} failed").into())
    }
}
#[allow(dead_code)]
pub fn install(home: &Path, origin: &str) -> Result<()> {
    if !text::valid_origin(origin) {
        return Err("invalid workspace origin".into());
    }
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return Err("run under the paired host user, without sudo".into());
    }
    let host = files::read_profile(&host::path(home, origin))?;
    if host.origin != origin {
        return Err("paired profile belongs to another workspace".into());
    }
    Http::new()?.api(&host, "pair/status", None, None)?;
    let exe = std::env::current_exe()?;
    let exe = exe.to_str().ok_or("client path is not UTF-8")?;
    let (id, path, body) = definition(std::env::consts::OS, home, exe, origin)?;
    let dir = files::parent(&path);
    files::private_dir(&dir)?;
    let temp = files::Temporary::write(&dir, ".onboarding-", body.as_bytes(), true)?;
    match fs::hard_link(&temp.path, &path) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if fs::read(&path)? != body.as_bytes() {
                return Err(
                    format!("existing service definition differs: {}", path.display()).into(),
                );
            }
        }
        Err(e) => return Err(e.into()),
    }
    println!("User service: {}", path.display());
    if std::env::consts::OS == "linux" {
        run("systemctl", &["--user", "daemon-reload"])?;
        run("systemctl", &["--user", "enable", "--now", &id])
    } else {
        // SAFETY: getuid has no preconditions.
        let domain = format!("gui/{}", unsafe { libc::getuid() });
        let job = format!("{domain}/{id}");
        if Command::new("launchctl")
            .args(["print", &job])
            .output()?
            .status
            .success()
        {
            return Ok(());
        }
        run(
            "launchctl",
            &[
                "bootstrap",
                &domain,
                path.to_str().ok_or("service path is not UTF-8")?,
            ],
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn definitions_escape_and_choose_platform() {
        let home = Path::new("/home/test");
        let (name, path, body) =
            definition("linux", home, "/opt/a $%/client", "https://example.test").unwrap();
        assert!(name.ends_with(".service"));
        assert!(path.starts_with(home));
        assert_eq!(
            unit_arg("a & <b> $%\\\"").unwrap(),
            "\"a & <b> $$%%\\\\\\\"\""
        );
        assert!(unit_arg("bad\npath").is_err());
        assert!(body
            .contains("ExecStart=\"/opt/a $$%%/client\" onboard \"https://example.test\" --watch"));
        let (_, _, body) =
            definition("darwin", home, "/opt/a & b/client", "https://example.test").unwrap();
        assert!(body.contains("<string>/opt/a &amp; b/client</string><string>onboard</string>"));
        assert!(definition("other", home, "x", "https://example.test").is_err());
    }
}
