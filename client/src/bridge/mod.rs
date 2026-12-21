//! The host bridge: stages the mail a seat receives in a private ledger, hands each message to a transport
//! command, and posts its validated output as a threaded reply under a send key saved before the first attempt.
//! The contract is `docs/design/bridge.md` of the Go reference branch; this module is its Rust port.

#![allow(dead_code)] // wired into the command line in a later commit

pub mod ledger;
pub mod runner;
pub mod transport;
