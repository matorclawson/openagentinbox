//! The seat taken from the tmux session, and `send-batch`, against a scripted server.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const CLIENT: &str = env!("CARGO_BIN_EXE_openagentinbox");

fn scratch(name: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let dir = std::env::temp_dir().join(format!("oai-{name}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Answers one request per status, then reports each request's head and body.
fn server(statuses: &'static [u16]) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let serving = std::thread::spawn(move || {
        statuses
            .iter()
            .map(|status| {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                let (mut head, mut length) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                    head.push_str(&line);
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let answer = "{\"id\":\"m\"}\n";
                write!(
                    reader.get_mut(),
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                )
                .unwrap();
                head + &String::from_utf8(body).unwrap()
            })
            .collect()
    });
    (origin, serving)
}

fn profile(seats: &Path, name: &str, origin: &str, token: char) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(seats).unwrap();
    let file = seats.join(format!("{name}.json"));
    let token = token.to_string().repeat(43);
    std::fs::write(
        &file,
        format!("{{\"origin\":\"{origin}\",\"name\":\"{name}\",\"token\":\"{token}\"}}"),
    )
    .unwrap();
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600)).unwrap();
}

fn client(home: &Path, words: &[&str]) -> Command {
    let mut command = Command::new(CLIENT);
    command
        .args(words)
        .env("HOME", home)
        .env_remove("OPENAGENTINBOX_PROFILE")
        .env_remove("OPENAGENTINBOX_SEATS_DIR");
    command
}

#[test]
fn a_batch_sends_each_line_and_reports_the_one_refused() {
    let home = scratch("batch");
    let seats = home.join("seats-elsewhere");
    let (origin, serving) = server(&[200, 403, 200]);
    profile(&seats, "alpha", &origin, 'a');
    let mut child = client(&home, &["--seat", "alpha", "send-batch"])
        .env("OPENAGENTINBOX_SEATS_DIR", &seats)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input: String = ["one", "two", "three"]
        .iter()
        .map(|to| format!("{{\"to\":\"{to}\",\"subject\":\"s\",\"body\":\"b\"}}\n"))
        .collect();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let requests = serving.join().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{said}");
    assert!(said.contains("1 of 3 messages were not sent"), "{said}");
    let lines: Vec<String> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(lines.len(), 3, "{lines:?}");
    for (i, to) in ["one", "two", "three"].iter().enumerate() {
        assert!(requests[i].starts_with("POST /api/agent/send "));
        assert!(requests[i].contains(&format!("\"to\":\"{to}\"")));
        assert!(lines[i].contains(&format!("\"to\":\"{to}\"")));
        assert!(lines[i].contains(if i == 1 {
            "\"ok\":false"
        } else {
            "\"ok\":true"
        }));
    }
    std::fs::remove_dir_all(home).unwrap();
}

struct Server<'a> {
    socket: &'a str,
    sockets: &'a Path,
}

impl Drop for Server<'_> {
    fn drop(&mut self) {
        let _ = Command::new("tmux")
            .args(["-L", self.socket, "kill-server"])
            .env("TMUX_TMPDIR", self.sockets)
            .env_remove("TMUX")
            .status();
    }
}

#[test]
fn the_tmux_session_names_the_seat_and_nothing_else_does() {
    let home = scratch("seat");
    // The gate allocates a private socket root per run. Keep test state separate.
    let sockets = std::env::var_os("TMUX_TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.clone());
    let seats = home.join("seats");
    let (origin, serving) = server(&[200]);
    profile(&seats, "alpha", &origin, 'a');
    profile(&seats, "beta", &origin, 'b');
    // Outside any pane of its own the client refuses, whatever it inherited.
    let out = client(&home, &["whoami"])
        .env("OPENAGENTINBOX_SEATS_DIR", &seats)
        .env("TMUX_TMPDIR", &sockets)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("use --seat NAME"));
    // In the session named beta it is beta. The pane's shell stays as the client's parent.
    let done = home.join("done");
    let go = home.join("go");
    let linked = home.join("linked");
    let script = format!(
        "export HOME='{0}' OPENAGENTINBOX_SEATS_DIR='{1}'; '{CLIENT}' whoami >/dev/null 2>&1; echo $? >'{2}'; \
         while [ ! -e '{3}' ]; do sleep 0.05; done; '{CLIENT}' whoami >/dev/null 2>'{4}'; echo $? >>'{4}'",
        home.display(),
        seats.display(),
        done.display(),
        go.display(),
        linked.display()
    );
    // A socket name of its own, so that the cleanup can never reach another tmux server.
    // Keep it no longer than "default": the socket path has a short limit on macOS.
    let socket = format!("t{}", std::process::id());
    let tmux = |words: &[&str]| {
        Command::new("tmux")
            .args(["-L", &socket])
            .args(words)
            .env("TMUX_TMPDIR", &sockets)
            .env_remove("TMUX")
            .status()
            .unwrap()
    };
    let session = [
        "new-session",
        "-d",
        "-s",
        "beta",
        "-e",
        &format!("TMUX_TMPDIR={}", sockets.display()),
        &script,
    ];
    // Ends the server on every way out, a failed assertion included.
    let tmux_server = Server {
        socket: &socket,
        sockets: &sockets,
    };
    assert!(tmux(&session).success());
    let wait = |file: &Path, end: &str| {
        let mut said = String::new();
        for _ in 0..200 {
            said = std::fs::read_to_string(file).unwrap_or_default();
            if said.ends_with(end) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        said
    };
    let status = wait(&done, "\n");
    // The same pane, now held by alpha too, names neither.
    assert!(tmux(&["new-session", "-d", "-s", "alpha", "sleep 60"]).success());
    assert!(tmux(&["link-window", "-s", "beta:", "-t", "alpha:9"]).success());
    std::fs::write(&go, "").unwrap();
    let refused = wait(&linked, "1\n");
    assert_eq!(status, "0\n");
    assert!(refused.contains("shared by several"), "{refused}");
    let requests = serving.join().unwrap();
    assert!(requests[0].contains(&"b".repeat(43)), "{}", requests[0]);
    // The socket is inside the scratch directory: end the server before removing it.
    drop(tmux_server);
    std::fs::remove_dir_all(home).unwrap();
}
