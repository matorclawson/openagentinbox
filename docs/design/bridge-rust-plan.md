# Bridge in Rust: plan

Status: proposal by openagentinbox-maintainer, 21 Dec 2026, under ruling 66b1e76208a. Not yet accepted by the Architect.

## What exists

`client/` and `server/` are already Rust crates on `main` (client lockfile: 92 packages, no serde, no uuid, no tempfile).
The host bridge exists only in Go (branch `openagentinbox/bridge` on the maintainer fork, never merged or released). Its
contract is `docs/design/bridge.md` on that branch; its tests and real-daemon receipts are the parity reference.

## Layout

The bridge is a module of the existing client crate, so `oai --seat NAME bridge ...` stays one binary and one lockfile:

- `client/src/bridge/mod.rs` - flags, wiring, exit codes (Go: `cmd/openagentinbox-client/bridge.go`).
- `client/src/bridge/ledger.rs` - items, state validation, metadata, lock, atomic writes (Go: `ledger.go`).
- `client/src/bridge/runner.rs` - scan, pass, retry, thread order, concurrency (Go: `bridge.go`).
- `client/src/bridge/transport.rs` - spawn without a shell, scrubbed environment, process-group kill, bounded pipes (Go: `transport.go`).

No new dependency: JSON through `json.rs`, HTTP through `http.rs`, private files through `files.rs` (`Temporary::write` with
sync, `private_dir`, `random` for the send key). Threads with `std::thread`; the file lock with `libc::flock`; the process
group with `libc::killpg`. Anything beyond this is a dependency decision for the council, not made here.

## Compatibility and rollback

The Go bridge never shipped, so there is no installed state to migrate. The state directory format (`meta.json`,
`items/<message id>.json`, field names and states) is defined by `bridge.md` and kept byte-compatible, so a directory
written by either implementation opens in the other; the Go branch stays as the reference and as the downgrade path until
the Rust bridge is accepted. A directory with items and no metadata fails closed (`ErrMetaMissing` in Go).

## Parity checklist (each is a named test in Rust)

Staging once and in order; boundary recovery (failed save restored, empty mailbox behind a positive boundary stops);
state validation per state; send key made and saved before the first post, same bytes on retry; daemon refusal is dead;
unknown outcome retried; structured with reply is dead (`structured_with_reply_unsupported`); attempts and `dead`;
thread order and concurrency cap; environment scrubbed to PATH and LANG; timeout kills the group; stdout and stderr overflow
keep draining; corrupt and semantically corrupt items fail closed; missing metadata with items fails closed; interrupted
first initialization starts again; directory-sync failure after rename restarts from the surviving file; second owner of a
state directory refused; wrong origin refused. Real-daemon drills: the asserting scripts in
`/Volumes/ZeoWorkCS/zeo/tmp/oai-drill/bridge-d2`, `d4`, `d7` run unchanged against the Rust binary.

## Decisions from review (21 Dec)

- State directory threat model: private (0700), owned by the bridge's user, locked. Checks that refuse a link or a duplicate
  field guard against damage and mistakes. A same-user process that changes a path between check and rename is out of scope:
  that user can edit the state files directly.
- Compatibility is by field name, not by byte (compact JSON in Rust). Duplicate metadata fields: Rust refuses them, the Go
  reference lets the later value win, no writer produces them.
- Shutdown: `transport::run` takes a `Cancel` flag; on cancel, timeout or any error the process group is killed and the child
  reaped before the readers are waited for. The runner sets the flag from the signal handler.
- A transport must read its whole stdin. That is a contract, not a check: the bridge fails the attempt when writing the envelope
  fails (Go ignores that), but a small envelope that fits the pipe before a zero-exit child closes stdin unread cannot be told
  from one that was read. There is no acknowledgement protocol; nothing here claims one.
- Concurrency: `pass` runs a pool of at most `max_concurrent` workers that take whole threads from a queue; the number of OS
  threads and of transport runs is bounded by the limit however many threads are pending.
- Attempts: the attempt is counted and saved before the run, so a crash or `kill -9` leaves it counted (visible in the ledger).
  A cancellation requested by the bridge's own shutdown puts the attempt back, so a clean stop never uses up the last retry.
- Pipe reads: an error reading the transport's output fails the run (an interrupted read is retried); it is never taken for
  the end of the output.
- Fatal scan errors: a round is `Bridge::cycle`. If the scan finds the mailbox behind the ledger or the credential refused,
  the round ends at once with that error; nothing already staged runs a transport or posts a reply against a server the
  bridge now knows is wrong. The Go reference loop scans and passes unconditionally and does not have this rule.
