//! Candidate notify service definitions. Deliberately not wired to the CLI.
use crate::{files, text, worker, Result};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[allow(dead_code)]
fn definition(
    platform: &str,
    home: &Path,
    exe: &str,
    label: &str,
) -> Result<(String, PathBuf, String)> {
    if !text::safe_name(&label.to_ascii_lowercase()) {
        return Err("invalid service label".into());
    }
    let home_text = home.to_str().ok_or("home path is not UTF-8")?;
    match platform {
        "linux" => {
            let id = format!("{label}.service");
            // Environment is parsed by systemd as one assignment, with percent specifiers escaped.
            let env = worker::unit_arg(&format!("HOME={home_text}"))?.replace("$$", "$");
            let body = format!("[Unit]\nDescription=OpenAgentInbox mail wake service\n[Service]\nEnvironment={env}\nExecStart={} notify serve\nRestart=always\nRestartSec=10\nTimeoutStopSec=30\nKillMode=mixed\nUMask=0077\n[Install]\nWantedBy=default.target\n", worker::unit_arg(exe)?);
            Ok((id.clone(), home.join(".config/systemd/user").join(id), body))
        }
        "darwin" => {
            let id = label.to_owned();
            let log = home.join("Library/Logs").join(format!("{label}.log"));
            let log = log.to_str().ok_or("log path is not UTF-8")?;
            let args = [exe, "notify", "serve"]
                .iter()
                .map(|x| worker::xml(x))
                .collect::<String>();
            let body = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>Label</key>{}<key>ProgramArguments</key><array>{args}</array><key>EnvironmentVariables</key><dict><key>HOME</key>{}</dict><key>RunAtLoad</key><true/><key>KeepAlive</key><true/><key>ThrottleInterval</key><integer>10</integer><key>ExitTimeOut</key><integer>30</integer><key>StandardOutPath</key>{}<key>StandardErrorPath</key>{}</dict></plist>", worker::xml(label), worker::xml(home_text), worker::xml(log), worker::xml(log));
            Ok((
                id,
                home.join("Library/LaunchAgents")
                    .join(format!("{label}.plist")),
                body,
            ))
        }
        _ => Err("run notify serve under this host's process supervisor".into()),
    }
}

// Recognition is compatible with the existing client; it is not a security boundary
// against concurrent replacement of the file between the check and rename.
#[allow(dead_code)]
fn ours(body: &str) -> bool {
    body.contains("<string>notify</string><string>serve</string>")
        || body.contains("Description=OpenAgentInbox mail wake service\n")
}

#[allow(dead_code)]
fn write_service(path: &Path, body: &str) -> Result<()> {
    match fs::read_to_string(path) {
        Ok(old) if !ours(&old) => {
            return Err(format!("{} was not written by this command", path.display()).into())
        }
        Ok(_) => (),
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    let dir = files::parent(path);
    files::private_dir(&dir)?;
    let temp = files::Temporary::write(&dir, ".serve-", body.as_bytes(), true)?;
    fs::rename(&temp.path, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn publication_preserves_unrecognized_definition() {
        let dir = std::env::temp_dir().join(format!(
            "oai-notify-test-{}",
            u64::from_le_bytes(files::random().unwrap())
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("example.service");
        let recognized = "Description=OpenAgentInbox mail wake service\n";
        write_service(&path, recognized).unwrap();
        write_service(&path, &format!("{recognized}updated\n")).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{recognized}updated\n")
        );
        fs::write(&path, "foreign\n").unwrap();
        assert!(write_service(&path, recognized).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "foreign\n");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn service_definitions_and_label_validation() {
        let home = Path::new("/home/a & b");
        let (id, path, body) = definition("linux", home, "/opt/a $%/client", "Example").unwrap();
        assert_eq!(id, "Example.service");
        assert_eq!(path, home.join(".config/systemd/user/Example.service"));
        assert!(body.contains("ExecStart=\"/opt/a $$%%/client\" notify serve\n"));
        assert!(body.contains("Environment=\"HOME=/home/a & b\"\n"));
        let (_, _, escaped) =
            definition("linux", Path::new("/home/$cash%path"), "client", "example").unwrap();
        assert!(escaped.contains("Environment=\"HOME=/home/$cash%%path\"\n"));
        let (_, path, body) = definition("darwin", home, "/opt/a & b/client", "example").unwrap();
        assert_eq!(path, home.join("Library/LaunchAgents/example.plist"));
        assert!(body.contains(
            "<string>/opt/a &amp; b/client</string><string>notify</string><string>serve</string>"
        ));
        assert!(definition("linux", home, "client", "../escape").is_err());
        assert!(definition("other", home, "client", "example").is_err());
    }
}
