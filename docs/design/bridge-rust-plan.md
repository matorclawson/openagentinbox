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
`items/<message id>.json`, field names and states) is defined by `bridge.md`; the Rust writer is compact JSON and the Go
writer indented, so the files are compatible by field name and not by byte, and a directory written by either
implementation opens in the other; the Go branch stays as the reference and as the downgrade path until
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

## Switching implementations: what is proven and what is not (21 Dec 2026)

Evidence is maintainer evidence on the Mac mini against the Go daemon, with the pins printed in each receipt. None of it is
an independent gate.

| Switch | Evidence |
|---|---|
| Open, list, validate, stage again, save: Go-written directory in Rust, Rust-written in Go | unit tests with real drill directories as fixtures (`client/testdata/go-written-state`, `internal/bridge/testdata/rust-written-state`) |
| Item `ready` (reply and key saved, post unconfirmed because the daemon accepted it and the answer was lost): Go then Rust, Rust then Go, Go then Rust then Go, Rust then Go then Rust | real daemon behind a proxy that drops the answer after the commit: same key and body on every attempt, one daemon id recorded, one reply, the transport ran once (`sw-2`, 46 checks) |
| Identity mismatch (origin, seat, mailbox id altered one at a time), both directions | refused, exit 1, directory byte for byte unchanged, no transport, no post (`sw-5`) |
| Staged item at or below the boundary after the first implementation was stopped mid-run, recovered by the other, both directions | posted, one reply, transport started twice (`sw-5`) |
| Nine SIGKILLs at fixed odd intervals while twelve tasks are in flight, Go and Rust alternating on one state directory | all twelve posted, none dead, twelve distinct keys and daemon ids, twelve replies with twelve distinct subjects, 21 transport runs for 12 messages (nine reruns of runs killed before their output was saved), no transport left behind (`sw-6`) |
| Rollback of the daemon store | the bridge stops and posts nothing, for each implementation separately (`bridge-d4`, `rs86-restore`, `rs-e35-restore`); queued staged work is not run (`Bridge::cycle`, Rust only) |

Rollback boundaries. A bridge never moves its boundary down. A mailbox whose newest message is older than the boundary, or
empty against a positive boundary, is a rollback and stops the bridge. A restore to a copy whose newest message is still at
or above the boundary cannot be detected by either implementation and can yield a second reply; this is the limit named in
`bridge.md` and is not drilled.

Known differences between the implementations, not to be relied on: after a stop requested by the bridge mid-run, Go leaves
the attempt counted and Rust gives it back; Rust refuses duplicate metadata fields and links in place of state files, Go does
not; Rust fails the attempt when the envelope cannot be written, Go ignores it; the Go loop runs the pass after a fatal scan
error and can hide a refused credential behind an earlier transient error, Rust does neither.

Not proven: a SIGKILL placed at every point of a write (the drill kills at fixed intervals, so it samples the points and
does not enumerate them); a power loss (the sync-failure tests restart against the surviving file and nothing more); a
kill of the transport's own children, which are in their own group and killed only by a bridge that is still alive.

Pinned receipts (under `$ZEO_ROOT/tmp/oai-drill`, each prints its source commit, tree and binary hashes): `sw-2`, `sw-5`,
`sw-6`, `rs86-basic`, `rs86-faults`, `rs86-lost`, `rs86-restore`, `rs-e35-restore`.
