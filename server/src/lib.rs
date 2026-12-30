//! openagentinbox-read serves reads of the OpenAgentInbox store, on a port of its own beside the daemon.
//! The store is opened read-only; this program never writes, migrates or creates it.

pub mod blob;
mod config;
mod export;
mod identity;
mod json;
mod peek;
mod server;
mod store;

pub fn serve() -> config::Result<()> {
    let config = config::Config::from_env()?;
    let store = store::Store::new(&config.store);
    store.check()?;
    server::serve(config, store)
}
