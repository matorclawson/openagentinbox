//! Candidate notify service definitions. Deliberately not wired to the CLI.
use crate::{files, text, worker, Result};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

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

// Never replace a path, including one created after the temporary file.
// Identical existing definitions permit retry; different definitions require
// an explicit migration policy. A later supervisor read can still race.
#[allow(dead_code)]
fn write_service(path: &Path, body: &str) -> Result<()> {
    let dir = files::parent(path);
    files::private_dir(&dir)?;
    let temp = files::Temporary::write(&dir, ".serve-", body.as_bytes(), true)?;
    match fs::hard_link(&temp.path, path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(path)?;
            if !meta.file_type().is_file() || fs::read(path)? != body.as_bytes() {
                return Err(
                    format!("existing service definition differs: {}", path.display()).into(),
                );
            }
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

// Plan only: execution, cancellation and partial failure handling are not wired.
#[allow(dead_code)]
fn linux_install_commands(id: &str) -> Vec<Vec<String>> {
    [
        vec!["--user", "daemon-reload"],
        vec!["--user", "enable", id],
        vec!["--user", "restart", id],
    ]
    .into_iter()
    .map(|args| args.into_iter().map(str::to_owned).collect())
    .collect()
}

#[allow(dead_code)]
fn linux_uninstall_command(id: &str) -> Vec<String> {
    ["--user", "disable", "--now", id]
        .into_iter()
        .map(str::to_owned)
        .collect()
}

// Retry a bootstrap operation until it succeeds, the deadline passes, or cancellation
// is observed. The operation itself must separately support cancellation.
#[allow(dead_code)]
fn retry_bootstrap(
    cancelled: &std::sync::atomic::AtomicBool,
    window: std::time::Duration,
    interval: std::time::Duration,
    mut attempt: impl FnMut() -> Result<()>,
) -> Result<()> {
    use std::sync::atomic::Ordering;
    use std::time::Instant;
    let start = Instant::now();
    loop {
        if cancelled.load(Ordering::SeqCst) {
            return Err("bootstrap cancelled".into());
        }
        match attempt() {
            Ok(()) => return Ok(()),
            Err(e) if start.elapsed() >= window => return Err(e),
            Err(_) => {}
        }
        let remaining = window.saturating_sub(start.elapsed());
        let sleep = interval.min(remaining);
        let mut waited = std::time::Duration::ZERO;
        while waited < sleep {
            if cancelled.load(Ordering::SeqCst) {
                return Err("bootstrap cancelled".into());
            }
            let part = (sleep - waited).min(std::time::Duration::from_millis(50));
            std::thread::sleep(part);
            waited += part;
        }
    }
}

// A timed-out wait continues in the reaper thread, which retains ownership.
#[allow(dead_code)]
fn reap_bounded(
    wait: impl FnOnce() -> std::io::Result<()> + Send + 'static,
    timeout: std::time::Duration,
) -> Result<()> {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = sender.send(wait());
    });
    match receiver.recv_timeout(timeout) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(format!("supervisor child wait failed: {e}").into()),
        Err(e) => Err(format!("supervisor child cleanup pending or reaper failed: {e}").into()),
    }
}

// Abstract the two child operations so failure paths can be exercised without
// depending on host-specific process permissions.
#[allow(dead_code)]
trait ReapChild: Send + 'static {
    fn terminate(&mut self) -> std::io::Result<()>;
    fn reap(&mut self) -> std::io::Result<()>;
}
impl ReapChild for std::process::Child {
    fn terminate(&mut self) -> std::io::Result<()> {
        self.kill()
    }
    fn reap(&mut self) -> std::io::Result<()> {
        self.wait().map(|_| ())
    }
}

// Return promptly on kill failure while a reaper retains the direct child.
#[allow(dead_code)]
fn stop_child(mut child: impl ReapChild) -> Result<()> {
    let killed = child.terminate();
    let timeout = if killed.is_ok() {
        std::time::Duration::from_secs(1)
    } else {
        std::time::Duration::ZERO
    };
    let reaped = reap_bounded(move || child.reap(), timeout);
    if let Err(e) = killed {
        return Err(format!(
            "could not terminate supervisor child; cleanup may be pending: {e}; {reaped:?}"
        )
        .into());
    }
    reaped
}

// Stops on the first failed command or cancellation; published definitions remain.
// Only the direct child is terminated, not any descendants it may create.
#[allow(dead_code)]
fn run_commands(
    program: &Path,
    commands: &[Vec<String>],
    cancelled: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    for args in commands {
        if cancelled.load(Ordering::SeqCst) {
            return Err("supervisor command cancelled".into());
        }
        let mut child = Command::new(program).args(args).spawn()?;
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) => return Err(format!("{} failed", program.display()).into()),
                Ok(None) => {}
                Err(e) => {
                    if let Err(cleanup) = stop_child(child) {
                        return Err(format!("supervisor wait failed: {e}; {cleanup}").into());
                    }
                    return Err(e.into());
                }
            }
            if cancelled.load(Ordering::SeqCst) {
                stop_child(child)?;
                return Err("supervisor command cancelled".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bootstrap_retry_succeeds_or_stops() {
        use std::sync::atomic::AtomicBool;
        use std::time::Duration;
        let cancelled = AtomicBool::new(false);
        let mut calls = 0;
        retry_bootstrap(&cancelled, Duration::from_secs(1), Duration::ZERO, || {
            calls += 1;
            if calls == 1 {
                Err("transient".into())
            } else {
                Ok(())
            }
        })
        .unwrap();
        assert_eq!(calls, 2);
        let mut calls = 0;
        assert!(
            retry_bootstrap(&cancelled, Duration::ZERO, Duration::ZERO, || {
                calls += 1;
                Err("failed".into())
            })
            .is_err()
        );
        assert_eq!(calls, 1);
        cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(
            retry_bootstrap(&cancelled, Duration::from_secs(1), Duration::ZERO, || {
                panic!("cancelled operation started")
            })
            .is_err()
        );
    }
    #[test]
    fn failed_kill_returns_and_reaper_keeps_child() {
        use std::sync::mpsc;
        use std::time::Duration;
        struct Denied {
            started: mpsc::Sender<()>,
            release: mpsc::Receiver<()>,
            finished: mpsc::Sender<()>,
        }
        impl ReapChild for Denied {
            fn terminate(&mut self) -> std::io::Result<()> {
                Err(std::io::Error::other("injected kill failure"))
            }
            fn reap(&mut self) -> std::io::Result<()> {
                self.started.send(()).unwrap();
                self.release.recv().unwrap();
                self.finished.send(()).unwrap();
                Ok(())
            }
        }
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let child = Denied {
            started: started_tx,
            release: release_rx,
            finished: finished_tx,
        };
        let error = stop_child(child).unwrap_err();
        assert!(error.to_string().contains("injected kill failure"));
        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(finished_rx.try_recv().is_err());
        release_tx.send(()).unwrap();
        finished_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    }
    #[test]
    fn reaper_reports_wait_failure_and_timeout() {
        use std::time::Duration;
        let error = reap_bounded(
            || Err(std::io::Error::other("injected wait failure")),
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(error.to_string().contains("injected wait failure"));
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let error = reap_bounded(
            move || {
                let _ = wait.recv();
                Ok(())
            },
            Duration::from_millis(20),
        )
        .unwrap_err();
        assert!(error.to_string().contains("cleanup pending"));
        release.send(()).unwrap();
    }
    #[test]
    fn supervisor_pre_cancel_does_not_spawn() {
        let cancelled = std::sync::atomic::AtomicBool::new(true);
        let result = run_commands(Path::new("/not-a-real-supervisor"), &[vec![]], &cancelled);
        assert_eq!(
            result.unwrap_err().to_string(),
            "supervisor command cancelled"
        );
    }
    #[test]
    fn supervisor_cancels_running_child() {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };
        use std::time::{Duration, Instant};
        let dir = std::env::temp_dir().join(format!(
            "oai-cancel-test-{}",
            u64::from_le_bytes(files::random().unwrap())
        ));
        fs::create_dir(&dir).unwrap();
        let marker = dir.join("started");
        let later = dir.join("later");
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let commands = vec![
            vec![
                "-c".into(),
                format!(
                    "printf started > '{}'; exec /bin/sleep 30",
                    marker.display()
                ),
            ],
            vec!["-c".into(), format!("printf later > '{}'", later.display())],
        ];
        let thread =
            std::thread::spawn(move || run_commands(Path::new("/bin/sh"), &commands, &flag));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !marker.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let started = marker.exists();
        stop.store(true, Ordering::SeqCst);
        let result = thread.join().unwrap();
        assert!(started);
        assert!(result.is_err());
        assert!(!later.exists());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn supervisor_stops_after_failure() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "oai-supervisor-test-{}",
            u64::from_le_bytes(files::random().unwrap())
        ));
        fs::create_dir(&dir).unwrap();
        let script = dir.join("manager");
        let log = dir.join("calls");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$1\" >> '{}'\n[ \"$1\" != fail ]\n",
                log.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let commands = [
            vec!["first".into()],
            vec!["fail".into()],
            vec!["never".into()],
        ];
        assert!(run_commands(
            &script,
            &commands,
            &std::sync::atomic::AtomicBool::new(false)
        )
        .is_err());
        assert_eq!(fs::read_to_string(log).unwrap(), "first\nfail\n");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn linux_supervisor_order() {
        assert_eq!(
            linux_install_commands("example.service"),
            vec![
                vec!["--user", "daemon-reload"],
                vec!["--user", "enable", "example.service"],
                vec!["--user", "restart", "example.service"],
            ]
        );
        assert_eq!(
            linux_uninstall_command("example.service"),
            vec!["--user", "disable", "--now", "example.service"]
        );
    }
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
        write_service(&path, recognized).unwrap();
        assert!(write_service(&path, &format!("{recognized}updated\n")).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), recognized);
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
