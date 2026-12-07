//! openagentinbox-read serves reads of the OpenAgentInbox store, on a port of its own beside the daemon.
//! The store is opened read-only; this program never writes, migrates or creates it.

mod config;
mod export;
mod identity;
mod json;
mod peek;
mod server;
mod store;

fn run() -> config::Result<()> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("serve") || args.next().is_some() {
        return Err("openagentinbox-read serve".into());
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
