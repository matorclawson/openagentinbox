//! openagentinbox-read serves reads of the OpenAgentInbox store, on a port of its own beside the daemon.
//! The store is opened read-only; this program never writes, migrates or creates it.

mod config;
mod export;
mod identity;
mod json;
mod peek;
mod roster;
mod roster_snapshot;
mod server;
mod store;

fn run() -> config::Result<()> {
    let mut args = std::env::args().skip(1);
    match (args.next().as_deref(), args.next(), args.next()) {
        (Some("roster-snapshot"), Some(path), None) => {
            return roster_snapshot::write(&path, &mut std::io::stdout().lock())
        }
        (Some("roster"), Some(path), None) => {
            return roster::write(&path, &mut std::io::stdout().lock())
        }
        (Some("serve"), None, None) => {}
        _ => {
            return Err(
                "usage: openagentinbox-read serve | roster DATABASE | roster-snapshot DATABASE"
                    .into(),
            )
        }
    }
    let config = config::Config::from_env()?;
    let store = store::Store::new(&config.store);
    store.check()?;
    server::serve(config, store)
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
