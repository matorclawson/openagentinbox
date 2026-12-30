//! Installing notify serve as one user service, and installing it again after an upgrade. Also
//! installing the onboarding watcher of a paired workspace.

use crate::files::{self, Temporary};
use crate::{text, Result};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Platform {
    Darwin,
    Linux,
}

fn platform() -> Result<Platform> {
    match std::env::consts::OS {
        "macos" => Ok(Platform::Darwin),
        "linux" => Ok(Platform::Linux),
        _ => Err("run notify serve under this host's process supervisor".into()),
    }
}

pub const DEFAULT_LABEL: &str = "ac.zeo.openagentinbox.notify";

/// Where the macOS service writes.
fn service_log(home: &Path, label: &str) -> PathBuf {
    home.join("Library/Logs/ac.zeo/openagentinbox")
        .join(format!("{label}.log"))
}

fn xml_arg(v: &str) -> String {
    let mut out = String::from("<string>");
    for c in v.chars() {
        match c {
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\t' => out.push_str("&#x9;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            _ => out.push(c),
        }
    }
    out + "</string>"
}

fn quoted(v: &str) -> String {
    let mut out = String::from("\"");
    for c in v.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out + "\""
}

fn unit_arg(v: &str) -> String {
    quoted(&v.replace('%', "%%").replace('$', "$$"))
}

/// The service's identifier, its file and the file's text.
pub fn definition(
    platform: Platform,
    home: &Path,
    exe: &str,
    label: &str,
) -> Result<(String, PathBuf, String)> {
    if !text::safe_name(&label.to_lowercase()) {
        return Err("a service label holds letters, digits, dots, dashes and underscores".into());
    }
    let home_text = home.to_str().ok_or("the home directory is not text")?;
    match platform {
        Platform::Darwin => {
            let args: String = [exe, "notify", "serve"].map(xml_arg).concat();
            let log = service_log(home, label);
            let log = xml_arg(log.to_str().ok_or("the log path is not text")?);
            let body = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>Label</key>{}<key>ProgramArguments</key><array>{args}</array><key>EnvironmentVariables</key><dict><key>HOME</key>{}</dict><key>RunAtLoad</key><true/><key>KeepAlive</key><true/><key>ThrottleInterval</key><integer>10</integer><key>ExitTimeOut</key><integer>30</integer><key>StandardOutPath</key>{log}<key>StandardErrorPath</key>{log}</dict></plist>",
                xml_arg(label),
                xml_arg(home_text),
            );
            let path = home
                .join("Library/LaunchAgents")
                .join(format!("{label}.plist"));
            Ok((label.into(), path, body))
        }
        Platform::Linux => {
            // A stop signals the main process alone first, so that it can let running wakes finish.
            // The service reads the home it was installed from.
            let env = quoted(&format!("HOME={home_text}").replace('%', "%%"));
            let body = format!(
                "[Unit]\nDescription=OpenAgentInbox mail wake service\n[Service]\nEnvironment={env}\nExecStart={} notify serve\nRestart=always\nRestartSec=10\nTimeoutStopSec=30\nKillMode=mixed\nUMask=0077\n[Install]\nWantedBy=default.target\n",
                unit_arg(exe)
            );
            let path = home
                .join(".config/systemd/user")
                .join(format!("{label}.service"));
            Ok((format!("{label}.service"), path, body))
        }
    }
}

/// The onboarding watcher's identifier, its file and the file's text. `name` is the service's name
/// without the `.service` that systemd adds.
fn worker(
    platform: Platform,
    home: &Path,
    exe: &str,
    origin: &str,
    name: &str,
) -> (String, PathBuf, String) {
    match platform {
        Platform::Darwin => {
            let args: String = [exe, "onboard", origin, "--watch"].map(xml_arg).concat();
            let body = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>Label</key>{}<key>ProgramArguments</key><array>{args}</array><key>RunAtLoad</key><true/><key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict><key>ThrottleInterval</key><integer>60</integer></dict></plist>",
                xml_arg(name)
            );
            let path = home
                .join("Library/LaunchAgents")
                .join(format!("{name}.plist"));
            (name.into(), path, body)
        }
        Platform::Linux => {
            let body = format!(
                "[Unit]\nDescription=OpenAgentInbox paired host onboarding\n[Service]\nExecStart={} onboard {} --watch\nRestart=on-failure\nRestartSec=60\nUMask=0077\n[Install]\nWantedBy=default.target\n",
                unit_arg(exe),
                unit_arg(origin)
            );
            let id = format!("{name}.service");
            let path = home.join(".config/systemd/user").join(&id);
            (id, path, body)
        }
    }
}

/// The first 16 digits of the origin's digest end the name, one worker to a workspace.
fn worker_names(origin: &str) -> (String, String) {
    let digest = crate::host::file_id(origin);
    let short = &digest[..16];
    (
        format!("ac.zeo.openagentinbox.onboard.{short}"),
        // The Go client's name.
        format!("openagentinbox-onboard-{short}"),
    )
}

/// Whether `body` is this worker's definition under `name`, with any client path.
fn our_worker(platform: Platform, origin: &str, name: &str, body: &[u8]) -> bool {
    let template = worker(platform, Path::new(""), &EXE.to_string(), origin, name).2;
    std::str::from_utf8(body).is_ok_and(|body| fits(&template, body))
}

/// Stops and removes the Go client's worker for this workspace, so that only one watches it. A file
/// under its name that the Go client would not have written stays, and keeps running.
fn retire_go_worker(
    platform: Platform,
    home: &Path,
    origin: &str,
    stop: impl FnOnce(&str) -> Result<()>,
) -> Result<()> {
    let name = worker_names(origin).1;
    let (id, path, _) = worker(platform, home, "unused", origin, &name);
    match std::fs::read(&path) {
        Ok(old) if our_worker(platform, origin, &name, &old) => {
            stop(&id)?;
            std::fs::remove_file(&path)?;
            println!("Removed the earlier service: {}", path.display());
        }
        Ok(_) => eprintln!(
            "openagentinbox-client: {} was changed by hand; it is left in place",
            path.display()
        ),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

/// Installs and starts the onboarding watcher of one workspace. The caller has checked the pairing.
pub fn install_worker(home: &Path, origin: &str) -> Result<()> {
    let platform = platform()?;
    let exe = current_exe()?;
    let name = worker_names(origin).0;
    let (id, path, body) = worker(platform, home, &exe, origin, &name);
    on_local_disk(platform, "the client", Path::new(&exe))?;
    on_local_disk(platform, "the service definition", &path)?;
    match std::fs::read(&path) {
        Ok(old) if !our_worker(platform, origin, &name, &old) => {
            return Err(format!(
                "{} exists and was not written by this command",
                path.display()
            )
            .into())
        }
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    put(&path, ".onboarding-", &body)?;
    retire_go_worker(platform, home, origin, |id| {
        if platform == Platform::Linux {
            return run("systemctl", &["--user", "disable", "--now", id]);
        }
        let job = format!("{}/{id}", domain());
        if quiet(&["print", &job]) {
            run("launchctl", &["bootout", &job])?;
        }
        Ok(())
    })?;
    start(platform, &id, &path)
}

/// Stand-ins, from the private use area, for what may differ between two installed definitions.
const EXE: char = '\u{e000}';
const HOME: char = '\u{e001}';

/// Whether `body` is `template` with one client path and one home directory filled in. A value holds
/// no line break, element or quote that is not escaped, so it cannot add anything to the definition.
fn fits(template: &str, body: &str) -> bool {
    let markers = template.chars().filter(|&c| c == EXE || c == HOME);
    let mut pieces = template.split([EXE, HOME]);
    let Some(mut rest) = pieces.next().and_then(|first| body.strip_prefix(first)) else {
        return false;
    };
    let (mut exe, mut home) = (None, None);
    for (marker, next) in markers.zip(pieces) {
        let Some(end) = rest.find(next) else {
            return false;
        };
        let value = &rest[..end];
        let bare = value.replace("\\\\", "").replace("\\\"", "");
        if bare.contains(['\n', '<', '"']) {
            return false;
        }
        let seen = if marker == EXE { &mut exe } else { &mut home };
        if seen.replace(value).is_some_and(|before| before != value) {
            return false;
        }
        rest = &rest[end + next.len()..];
    }
    rest.is_empty()
}

/// Whether a definition is exactly one that installing under this label writes, by this client or by
/// the Go client, which keeps its macOS log elsewhere. Anything else is someone's own.
fn ours(platform: Platform, label: &str, body: &[u8]) -> bool {
    let (exe, home) = (EXE.to_string(), HOME.to_string());
    let Ok((_, _, current)) = definition(platform, Path::new(&home), &exe, label) else {
        return false;
    };
    let go = current.replace("Library/Logs/ac.zeo/openagentinbox/", "Library/Logs/");
    std::str::from_utf8(body).is_ok_and(|body| fits(&current, body) || fits(&go, body))
}

/// Puts the definition in place whole. It replaces only its own.
fn write_service(platform: Platform, label: &str, path: &Path, body: &str) -> Result<()> {
    match std::fs::read(path) {
        Ok(old) if !ours(platform, label, &old) => {
            return Err(format!(
                "{} exists and was not written by this command",
                path.display()
            )
            .into())
        }
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    put(path, ".serve-", body)
}

/// Writes the file whole, or not at all.
fn put(path: &Path, prefix: &str, body: &str) -> Result<()> {
    let dir = files::parent(path);
    files::private_dir(&dir)?;
    let _held = crate::COMMIT.lock().map_err(|_| "lock poisoned")?;
    let made = Temporary::write(&dir, prefix, body.as_bytes(), true)?;
    std::fs::rename(&made.path, path)?;
    Ok(())
}

/// Refuses, on macOS, a path that lives on a mounted volume: a login service there fails to start.
/// Links are followed as far as the path exists.
fn on_local_disk(platform: Platform, what: &str, path: &Path) -> Result<()> {
    if platform != Platform::Darwin {
        return Ok(());
    }
    let mut rest = PathBuf::new();
    let mut at = path;
    let real = loop {
        match std::fs::canonicalize(at) {
            Ok(real) => break real.join(&rest),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let (Some(up), Some(name)) = (at.parent(), at.file_name()) else {
                    return Err(format!("{what}: {e}").into());
                };
                rest = Path::new(name).join(&rest);
                at = up;
            }
            Err(e) => return Err(format!("{what}: {e}").into()),
        }
    };
    if real.starts_with("/Volumes") {
        return Err(format!("{what} is on an external or shared volume ({}); macOS does not start a login service from one: put the client in ~/.local/bin on the startup disk", real.display()).into());
    }
    Ok(())
}

fn run(name: &str, args: &[&str]) -> Result<()> {
    std::io::stdout().flush()?;
    let status = Command::new(name).args(args).status()?;
    if !status.success() {
        return Err(format!("{name} {}: {status}", args.join(" ")).into());
    }
    Ok(())
}

fn quiet(args: &[&str]) -> bool {
    Command::new("launchctl")
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn domain() -> String {
    // SAFETY: getuid cannot fail and touches no memory.
    format!("gui/{}", unsafe { libc::getuid() })
}

fn current_exe() -> Result<String> {
    Ok(std::env::current_exe()?
        .to_str()
        .ok_or("the client's path is not text")?
        .into())
}

/// Writes the definition and starts the service, restarting one that runs so that it picks up a new
/// client.
pub fn install(home: &Path, label: Option<&str>) -> Result<()> {
    // SAFETY: geteuid cannot fail and touches no memory.
    if unsafe { libc::geteuid() } == 0 {
        return Err("run as the user whose agents it wakes, without sudo".into());
    }
    let platform = platform()?;
    let label = label.unwrap_or(DEFAULT_LABEL);
    let exe = current_exe()?;
    let (id, path, body) = definition(platform, home, &exe, label)?;
    let log = service_log(home, label);
    on_local_disk(platform, "the client", Path::new(&exe))?;
    on_local_disk(platform, "the service definition", &path)?;
    on_local_disk(platform, "the log", &log)?;
    // launchd does not start a job whose log directory is missing.
    if platform == Platform::Darwin {
        files::private_dir(&files::parent(&log))?;
    }
    write_service(platform, label, &path, &body)?;
    start(platform, &id, &path)
}

/// Loads the definition and starts the service, again if it already runs.
fn start(platform: Platform, id: &str, path: &Path) -> Result<()> {
    println!("User service: {}", path.display());
    if platform == Platform::Linux {
        for args in [
            &["--user", "daemon-reload"][..],
            &["--user", "enable", id],
            &["--user", "restart", id],
        ] {
            run("systemctl", args)?;
        }
        return Ok(());
    }
    let domain = domain();
    let job = format!("{domain}/{id}");
    if quiet(&["print", &job]) {
        run("launchctl", &["bootout", &job])?;
    }
    // launchd finishes removing the old job after bootout has returned.
    let path = path.to_str().ok_or("the definition path is not text")?;
    let end = Instant::now() + Duration::from_secs(45);
    while !quiet(&["bootstrap", &domain, path]) {
        if Instant::now() > end {
            return Err(format!("launchctl bootstrap {domain} {path} failed").into());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Ok(())
}

/// The services of this command that run the given client.
fn installed_labels(platform: Platform, home: &Path, exe: &str) -> Vec<String> {
    let (dir, suffix, program) = match platform {
        Platform::Darwin => ("Library/LaunchAgents", ".plist", xml_arg(exe)),
        Platform::Linux => (
            ".config/systemd/user",
            ".service",
            format!("ExecStart={} ", unit_arg(exe)),
        ),
    };
    let Ok(entries) = std::fs::read_dir(home.join(dir)) else {
        return Vec::new();
    };
    let mut labels: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let label = entry.file_name().to_str()?.strip_suffix(suffix)?.to_owned();
            let body = std::fs::read(entry.path()).ok()?;
            let installed = ours(platform, &label, &body);
            (installed && String::from_utf8_lossy(&body).contains(&program)).then_some(label)
        })
        .collect();
    labels.sort();
    labels
}

/// Installs each of those again, which restarts it on the client that is now in place. With none
/// installed it does nothing.
pub fn refresh(home: &Path) -> Result<()> {
    let platform = platform()?;
    for label in installed_labels(platform, home, &current_exe()?) {
        install(home, Some(&label))?;
    }
    Ok(())
}

pub fn uninstall(home: &Path, label: Option<&str>) -> Result<()> {
    let platform = platform()?;
    let label = label.unwrap_or(DEFAULT_LABEL);
    let (id, path, _) = definition(platform, home, "unused", label)?;
    let old = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !ours(platform, label, &old) {
        return Err(format!("{} was not written by this command", path.display()).into());
    }
    if platform == Platform::Linux {
        run("systemctl", &["--user", "disable", "--now", &id])?;
    } else {
        let job = format!("{}/{id}", domain());
        if quiet(&["print", &job]) {
            run("launchctl", &["bootout", &job])?;
        }
    }
    std::fs::remove_file(&path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh_dir(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("oai-{name}-{}-{stamp}", std::process::id()))
    }

    #[test]
    fn definitions_name_the_client_and_refuse_a_bad_label() {
        let home = Path::new("/Users/example");
        let exe = "/Users/example/Space & Tools/client";
        let (_, path, body) = definition(Platform::Darwin, home, exe, "org.example.mail").unwrap();
        assert!(path.ends_with("Library/LaunchAgents/org.example.mail.plist"));
        assert!(ours(Platform::Darwin, "org.example.mail", body.as_bytes()));
        assert!(body.contains("<string>/Users/example/Library/Logs/ac.zeo/openagentinbox/org.example.mail.log</string>"));
        assert!(body.contains("<string>/Users/example/Space &amp; Tools/client</string><string>notify</string><string>serve</string>"));
        let (id, _, body) = definition(
            Platform::Linux,
            Path::new("/home/example"),
            "/opt/client",
            DEFAULT_LABEL,
        )
        .unwrap();
        assert_eq!(id, "ac.zeo.openagentinbox.notify.service");
        assert!(ours(Platform::Linux, DEFAULT_LABEL, body.as_bytes()));
        assert!(body.contains("ExecStart=\"/opt/client\" notify serve"));
        assert!(body.contains("Environment=\"HOME=/home/example\""));
        for label in ["", "../x", "a b"] {
            assert!(
                definition(Platform::Darwin, home, exe, label).is_err(),
                "{label:?}"
            );
        }
    }

    #[test]
    fn the_worker_is_named_for_ac_zeo_and_retires_the_go_one() {
        let home = fresh_dir("worker");
        let origin = "https://inbox.example";
        let (current, go) = worker_names(origin);
        assert!(current.starts_with("ac.zeo.openagentinbox.onboard."));
        assert_eq!(current.rsplit('.').next(), go.rsplit('-').next());
        let (_, _, plist) = worker(
            Platform::Darwin,
            &home,
            "/Users/example/Space & Tools/client",
            origin,
            &current,
        );
        assert!(plist.contains("<string>/Users/example/Space &amp; Tools/client</string><string>onboard</string><string>https://inbox.example</string><string>--watch</string>"));
        let (_, _, unit) = worker(
            Platform::Linux,
            &home,
            "/opt/50%/$user/client",
            origin,
            &current,
        );
        assert!(unit.contains(
            r#"ExecStart="/opt/50%%/$$user/client" onboard "https://inbox.example" --watch"#
        ));

        for platform in [Platform::Darwin, Platform::Linux] {
            let (id, path, body) = worker(platform, &home, "/opt/go-client", origin, &go);
            put(&path, ".t-", &body).unwrap();
            let mut stopped = Vec::new();
            retire_go_worker(platform, &home, origin, |id| {
                stopped.push(id.to_owned());
                Ok(())
            })
            .unwrap();
            assert_eq!(stopped, [id]);
            assert!(!path.exists());

            // One that could not be stopped keeps its file.
            put(&path, ".t-", &body).unwrap();
            assert!(retire_go_worker(platform, &home, origin, |_| Err("no".into())).is_err());
            assert!(path.exists());

            // A changed one is neither stopped nor removed.
            let changed = body.replace("--watch", "--once");
            put(&path, ".t-", &changed).unwrap();
            retire_go_worker(platform, &home, origin, |_| panic!("stopped")).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), changed);
            assert!(!our_worker(platform, origin, &go, changed.as_bytes()));
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn only_its_own_definition_is_replaced_or_counted() {
        let home = fresh_dir("service");
        for platform in [Platform::Darwin, Platform::Linux] {
            for (label, program) in [
                ("mine", "/opt/a & \"b\"/client"),
                ("other", "/opt/other/client"),
            ] {
                let (_, path, body) = definition(platform, &home, "/opt/old", label).unwrap();
                write_service(platform, label, &path, &body).unwrap();
                let (_, _, next) = definition(platform, &home, program, label).unwrap();
                write_service(platform, label, &path, &next).unwrap();
            }
            let found = installed_labels(platform, &home, "/opt/a & \"b\"/client");
            assert_eq!(found, ["mine"]);
        }
        // The Go client's definition, with its log directly under Library/Logs, is taken over.
        let (_, _, body) = definition(Platform::Darwin, &home, "/opt/client", "go").unwrap();
        let go = body.replace("Library/Logs/ac.zeo/openagentinbox/", "Library/Logs/");
        assert!(ours(Platform::Darwin, "go", go.as_bytes()));

        // A definition someone changed or wrote is left byte for byte, whatever its description.
        let (_, path, unit) = definition(Platform::Linux, &home, "/opt/client", "custom").unwrap();
        for changed in [
            unit.replace("notify serve", "notify supervise /etc/x"),
            unit.replace("Restart=always", "Restart=no"),
            unit.replace("\"/opt/client\"", "\"/bin/sh\" -c \"x\""),
            "[Unit]\nDescription=OpenAgentInbox mail wake service\n[Service]\nExecStart=/bin/mine\n".into(),
        ] {
            std::fs::write(&path, &changed).unwrap();
            assert!(write_service(Platform::Linux, "custom", &path, &unit).is_err(), "{changed}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), changed);
        }
        let (_, _, plist) = definition(Platform::Darwin, &home, "/opt/client", "custom").unwrap();
        let added = plist.replace(
            "<key>RunAtLoad</key>",
            "<key>Nice</key><integer>5</integer><key>RunAtLoad</key>",
        );
        assert!(!ours(Platform::Darwin, "custom", added.as_bytes()));
        assert!(!ours(Platform::Darwin, "another", plist.as_bytes()));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_mounted_volume_is_refused_on_macos_alone() {
        let away = Path::new("/Volumes/No Such Disk/bin/client");
        if Path::new("/Volumes").exists() {
            assert!(on_local_disk(Platform::Darwin, "the client", away).is_err());
        }
        assert!(on_local_disk(Platform::Linux, "the client", away).is_ok());
        let here = fresh_dir("disk").join("not/yet/there");
        assert!(on_local_disk(Platform::Darwin, "the client", &here).is_ok());
    }
}
