// One process entry point. Command handlers own their runtime and signals.
use super::*;
use std::os::unix::fs::PermissionsExt;
use std::{
    ffi::OsString,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::ExitCode,
};
type Checked<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const VERSION: &str = env!("CARGO_PKG_VERSION");
const HELP: &str = r#"openagentinbox [--json] [--seat NAME] COMMAND

Discover   schema [COMMAND]   doctor   version   help [COMMAND]
Set up     install --dry-run   service plan   upgrade check|apply|rollback
Store      migrate-paths   init   server   reader serve
Connect    join ORIGIN NAME   bind ORIGIN --token-stdin   whoami   verify   login
Read       inbox [BEFORE]   sent   search TEXT   peek ID   read ID   thread ROOT
Send       send TO SUBJECT BODY [KEY]   submit < JSON   send-batch < JSONL
Act        reply ID TO SUBJECT BODY [KEY]   request   request-action   receipt   alerts
Listen     events [AFTER]   watch   mcp   notify help   onboard ORIGIN
Operate    prune-backups [--apply]      backup [--standalone | scrub ID | seal ID | export ID]   operator ACTION   snapshot FILE   rotate-operator   reindex-events
Integrate  worker email|email-in|telegram|receive   pomar   telegram decode   release

For a harness, start with openagentinbox --seat research whoami
Use peek for triage. Read records an open. Submit accepts a stable key on stdin.
Use help client for the complete legacy-compatible seat command syntax."#;
fn catalog() -> V {
    let specs = [
        (
            "prune-backups",
            "[--apply]",
            "local",
            "Verify all retained manifests and report unreferenced objects older than 24 hours. Apply to delete.",
        ),
        (
            "prune-blobs",
            "",
            "local",
            "Offline only. Remove unreferenced payloads after a 24 hour grace period.",
        ),
        ("server", "[serve]", "service", "Serve the console and API."),
        (
            "backup",
            "[--standalone | scrub ID | seal ID | export ID]",
            "local",
            "Incremental by default. Seal reads a detached Ed25519 signature on stdin. Export requires a trusted signature.",
        ),
        (
            "upgrade",
            "check|apply VERSION|rollback",
            "admin",
            "Inspect deployment status. Activation requires Nonlinear and is blocked in this candidate.",
        ),
        (
            "schema",
            "[COMMAND]",
            "read",
            "Discover commands and input formats as JSON.",
        ),
        (
            "help",
            "[COMMAND]",
            "read",
            "Show usage for the CLI or one command.",
        ),
        ("version", "", "read", "Show the installed build version."),
        (
            "service",
            "plan",
            "service",
            "Emit a Nonlinear deployment plan without changing this host.",
        ),
        (
            "install",
            "--dry-run",
            "local",
            "Show canonical deployment destinations. Only Nonlinear installs.",
        ),
        (
            "doctor",
            "",
            "read",
            "Report local paths and conflicts without printing credentials.",
        ),
        (
            "migrate-paths",
            "",
            "local",
            "Back up and move old profiles, retaining a compatibility link.",
        ),
        (
            "init",
            "",
            "secret",
            "Create the local store. Capture the returned operator key privately.",
        ),
        (
            "serve",
            "",
            "service",
            "Serve the engine and embedded web console on loopback.",
        ),
        (
            "reader",
            "serve",
            "service",
            "Run the optional read-only service on port 4312.",
        ),
        (
            "snapshot",
            "FILE",
            "local",
            "Verify and save a consistent database snapshot.",
        ),
        (
            "reindex-events",
            "",
            "local",
            "Replay persisted event obligations on the next start.",
        ),
        (
            "rotate-operator",
            "",
            "secret",
            "Replace the operator credential while stopped.",
        ),
        (
            "bind",
            "ORIGIN --token-stdin",
            "credential",
            "Read one seat token from stdin.",
        ),
        (
            "join",
            "ORIGIN NAME [--ticket-stdin]",
            "credential",
            "Repeat after owner approval.",
        ),
        (
            "login",
            "ORIGIN",
            "credential",
            "Pair a host using an owner-issued code.",
        ),
        (
            "onboard",
            "ORIGIN [--watch|--install-worker]",
            "service",
            "Reconcile paired seats.",
        ),
        ("status", "ORIGIN", "read", "Inspect the paired host."),
        (
            "whoami",
            "",
            "read",
            "Check the acting seat and bound endpoints.",
        ),
        ("authorization", "", "read", "Check onboarding evidence."),
        ("directory", "", "read", "List active inboxes."),
        (
            "verify",
            "ORIGIN NAME [MAILBOX_ID]",
            "read",
            "Verify a profile.",
        ),
        (
            "use-name",
            "ORIGIN NAME MAILBOX_ID",
            "local",
            "Follow a verified rename.",
        ),
        (
            "inbox",
            "[BEFORE]",
            "read",
            "Newest first. Continue with next.",
        ),
        ("sent", "[BEFORE]", "read", "List sent mail."),
        (
            "threads",
            "inbox|sent [--search QUERY] [BEFORE]",
            "read",
            "List conversation heads. Pass next as BEFORE, even for empty scanIncomplete pages.",
        ),
        (
            "thread",
            "ROOT [BEFORE]",
            "read",
            "Read a conversation window.",
        ),
        (
            "search",
            "QUERY [BEFORE]",
            "read",
            "Search the inbox by prefix.",
        ),
        (
            "peek",
            "ID",
            "read",
            "Inspect a message without recording an open.",
        ),
        (
            "read",
            "ID [--peek]",
            "receipt",
            "Record an open unless --peek is given.",
        ),
        ("receipt", "ID", "read", "Inspect recipient status."),
        ("alerts", "", "read", "List open requests."),
        ("mail-counts", "", "read", "Authorized mailbox counts."),
        (
            "events",
            "[AFTER]",
            "read",
            "Read Dostoevsky events. Save cursor only after processing.",
        ),
        (
            "send",
            "TO SUBJECT BODY [UUID]",
            "write",
            "Send a message. Reuse the UUID on retry.",
        ),
        (
            "submit",
            "< JSON",
            "write",
            "Submit a structured message with a stable key over stdin.",
        ),
        ("send-batch", "< JSONL", "write", "One submission per line."),
        (
            "request",
            "TO SUBJECT BODY [UUID]",
            "write",
            "Request a reply.",
        ),
        (
            "urgent",
            "TO SUBJECT BODY [UUID]",
            "write",
            "Send an urgent request.",
        ),
        (
            "reply",
            "ID TO SUBJECT BODY [UUID]",
            "write",
            "Reply through the original route.",
        ),
        (
            "request-action",
            "accept|defer|resolve|decline ID [RFC3339]",
            "write",
            "Update a request.",
        ),
        (
            "email-file",
            "TO SUBJECT BODY FILE [UUID]",
            "write",
            "Attach a file to email.",
        ),
        (
            "email-original",
            "ID",
            "read",
            "Retrieve the original email.",
        ),
        (
            "export",
            "[AFTER] [--no-bodies] [--limit N]",
            "read",
            "Export a mailbox page.",
        ),
        ("mcp", "", "stream", "Serve MCP over stdio."),
        ("watch", "", "stream", "Wait for new mail."),
        (
            "notify",
            "help",
            "service",
            "Configure notification listeners or the user service.",
        ),
        (
            "operator",
            "ACTION [< JSON]",
            "admin",
            "Use a local operator token file. Read actions take no input.",
        ),
        (
            "worker",
            "email|email-in|receive|telegram [--once]",
            "service",
            "Run a provider worker.",
        ),
        ("pomar", "OPTIONS", "service", "Run the Pomar bridge."),
        (
            "telegram",
            "decode",
            "stream",
            "Decode provider responses as JSON lines.",
        ),
        (
            "release",
            "verify DIR",
            "admin",
            "Signed release tooling for managed system deployments.",
        ),
        (
            "admin",
            "archive|unarchive ORIGIN NAME... [--dry-run]",
            "admin",
            "Legacy remote administration contract.",
        ),
        (
            "tickets",
            "ORIGIN DIRECTORY",
            "credential",
            "Write paired seat tickets.",
        ),
        (
            "handshake",
            "ORIGIN DIRECTORY",
            "credential",
            "Exchange a roster grant.",
        ),
        (
            "host-info",
            "ORIGIN",
            "read",
            "Query host enrollment information.",
        ),
    ];
    let mut commands = serde_json::Map::new();
    for (name, args, effect, about) in specs {
        commands.insert(
            name.into(),
            json!({"args":args,"effect":effect,"description":about}),
        );
    }
    commands.get_mut("submit").unwrap()["stdin"] = json!({"required":["subject","body","key"],"routing":["to","recipients","replyTo","endpoint","consultAbout"],"example":{"to":"editor","subject":"Check","body":"Please review","key":"review-001"}});
    commands.get_mut("operator").unwrap()["actions"] = json!({"get":GET,"post":POST,"credential":"INBOX_OPERATOR_FILE","postInput":"one JSON object on stdin","examples":{
        "create":{"name":"research","authMode":"lease_only"},"lease":{"seat":"research","authMode":"lease_only","runtime":"session-01","ttl":600,"scopes":3},
        "bind":{"seat":"research","kind":"telegram","address":"@research_bot"},
        "takeover":{"seat":"research","id":"MESSAGE_ID","revision":1}
        },"scopeBits":{"read":1,"internalSend":2,"externalSend":4,"requestState":8}});
    json!({"schema":1,"activation":false,"sourceCandidate":true,"version":VERSION,"command":"openagentinbox","namespace":"ac.zeo.openagentinbox","usage":"openagentinbox [--json] [--seat NAME] COMMAND","commands":commands,"retry":"Reuse the same key and content. Reconcile uncertain provider outcomes before sending again."})
}
pub fn home() -> Checked<PathBuf> {
    Ok(std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("absolute HOME required")?)
}
pub fn data() -> Checked<PathBuf> {
    policy::data()
}
const GET: &[&str] = &["overview", "audit"];
const POST: &[&str] = &[
    "create",
    "rotate",
    "revoke",
    "archive",
    "unarchive",
    "alias",
    "mail-counts-access",
    "lease",
    "takeover",
    "bind",
    "enable",
    "disable",
    "rekey",
    "disconnect",
    "reconcile",
];
#[tokio::main(flavor = "current_thread")]
async fn operator(action: &str) -> Checked<V> {
    let request = if GET.contains(&action) {
        reqwest::Method::GET
    } else if POST.contains(&action) {
        reqwest::Method::POST
    } else {
        return Err("unknown operator action, see schema operator".into());
    };
    let path = std::env::var_os("INBOX_OPERATOR_FILE")
        .ok_or("set INBOX_OPERATOR_FILE to a private operator key file")?;
    let meta = fs::symlink_metadata(&path)?;
    if !meta.is_file() || meta.permissions().mode() & 0o077 != 0 || meta.len() > 256 {
        return Err("operator key must be a private regular file".into());
    }
    let token = fs::read_to_string(path)?;
    let port = std::env::var("INBOX_PORT")
        .unwrap_or_else(|_| "4310".into())
        .parse::<u16>()?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()?;
    let post = request == reqwest::Method::POST;
    let mut req = client
        .request(
            request,
            format!("http://127.0.0.1:{port}/api/admin/{action}"),
        )
        .bearer_auth(token.trim());
    if post {
        let mut b = Vec::new();
        std::io::stdin().take(524289).read_to_end(&mut b)?;
        if b.len() > 524288 {
            return Err("input exceeds 512 KiB".into());
        }
        let Strict(v) = serde_json::from_slice(&b)?;
        if !v.is_object() {
            return Err("expected JSON object".into());
        }
        req = req.json(&v);
    }
    let response = req.send().await?;
    if !response.status().is_success() {
        return Err(format!("operator request refused ({})", response.status()).into());
    }
    Ok(response.json().await?)
}
pub fn dispatch(args: Vec<OsString>, machine: bool) -> Checked<ExitCode> {
    if openagentinbox_update::root() {
        return Err("OpenAgentInbox refuses root execution".into());
    }
    let words = args.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>();
    let parts = words.iter().map(|s| s.as_ref()).collect::<Vec<&str>>();
    if !policy::fixture()
        && !matches!(
            parts.as_slice(),
            [] | [
                "schema" | "help" | "version" | "doctor" | "--help" | "--version" | "-h" | "-V",
                ..
            ] | ["service", "plan"]
                | ["install", "--dry-run"]
                | ["release", "verify", _]
                | ["upgrade", "check"]
                | [_, "--help"]
        )
    {
        return Err(policy::BLOCK.into());
    }
    let value = match parts.as_slice() {
        [] | ["help" | "--help" | "-h"] => {
            if machine {
                catalog()
            } else {
                println!("{HELP}");
                return Ok(ExitCode::SUCCESS);
            }
        }
        ["help", "client"] => {
            println!("{}", openagentinbox_client::usage());
            return Ok(ExitCode::SUCCESS);
        }
        ["version" | "--version" | "-V"] => {
            if machine {
                json!({"version":VERSION})
            } else {
                println!("{VERSION}");
                return Ok(ExitCode::SUCCESS);
            }
        }
        ["schema"] => catalog(),
        ["schema" | "help", name] | [name, "--help"] => {
            let c = catalog();
            let entry = c["commands"]
                .get(name)
                .ok_or("unknown command, see openagentinbox schema")?;
            if machine || parts[0] == "schema" {
                json!({"name":name,"command":entry})
            } else {
                println!(
                    "openagentinbox {name} {}\n{}",
                    entry["args"].as_str().unwrap(),
                    entry["description"].as_str().unwrap()
                );
                return Ok(ExitCode::SUCCESS);
            }
        }
        ["service", "plan"] | ["install", "--dry-run"] | ["doctor"] => policy::plan()?,
        ["install", ..] | ["service", ..] => {
            return Err("Host changes belong to Nonlinear. Use service plan.".into());
        }
        ["upgrade", "check"] => policy::request("check", None)?,
        ["upgrade", "apply", v] => policy::request("apply", Some(v))?,
        ["upgrade", "rollback"] => policy::request("rollback", None)?,
        ["upgrade", ..] => return Err("use upgrade check, apply VERSION or rollback".into()),
        ["server"] | ["server", "serve"] => {
            super::engine(vec!["serve".into()])?;
            return Ok(ExitCode::SUCCESS);
        }
        ["prune-backups"] => backup::prune(false)?,
        ["prune-backups", "--apply"] => backup::prune(true)?,
        ["backup"] => backup::incremental()?,
        ["backup", action @ ("scrub" | "seal" | "export"), name] => backup::inspect(action, name)?,
        ["backup", "--standalone"] => {
            let path = policy::backup_path()?;
            super::engine(vec![
                "snapshot".into(),
                path.to_str().ok_or("invalid backup path")?.into(),
            ])?;
            json!({"backup":path})
        }
        ["migrate-paths"] => policy::migrate()?,
        ["operator", action] => operator(action)?,
        ["reader", "serve"] => {
            openagentinbox_read_service::serve().map_err(|e| e.to_string())?;
            return Ok(ExitCode::SUCCESS);
        }
        ["release", "verify", dir] => openagentinbox_update::verify_release(Path::new(dir))?,
        ["release", ..] => return Err("use release verify DIR or upgrade check".into()),
        ["pomar", tail @ ..] => {
            return Ok(openagentinbox_pomar_bridge::execute(
                tail.iter().map(|s| s.to_string()).collect(),
            ));
        }
        ["telegram", "decode"] => {
            openagentinbox_telegram::frames::run()?;
            return Ok(ExitCode::SUCCESS);
        }
        ["worker", ..]
        | ["serve" | "init" | "rotate-operator" | "reindex-events" | "prune-blobs"]
        | ["snapshot", _] => {
            super::engine(parts.iter().map(|s| s.to_string()).collect())?;
            return Ok(ExitCode::SUCCESS);
        }
        _ => {
            let cmd = if parts.first() == Some(&"--seat") {
                parts.get(2)
            } else {
                parts.first()
            };
            if !cmd.is_some_and(|s| catalog()["commands"].get(*s).is_some()) {
                return Err("unknown command, see openagentinbox schema".into());
            }
            if parts.first() == Some(&"submit") {
                return Err("submit requires --seat NAME".into());
            }
            openagentinbox_client::execute(args, machine);
            return Ok(ExitCode::SUCCESS);
        }
    };
    println!("{value}");
    Ok(ExitCode::SUCCESS)
}
