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

## Switching implementations: what is proven and what is not (revised 21 Dec 2026)

Evidence is maintainer evidence on the Mac mini against the Go daemon. It is not an independent gate. The receipts below
are the ones that bind their pins inside the receipt: `sw-16`, `sw-18` and `sw-17` (the `sw-2`, `sw-7` and `sw-10` drills rebuilt; `sw-16` also asserts the proxy key equals the saved key and keeps each scenario's proxy log) print the Rust source commit and tree, build the
Rust binary themselves from that clean commit with `cargo build --release --locked` under `pipefail` into a fresh target
directory, keep the full build log (its SHA-256 is printed) and print the binary's full SHA-256, and print the
Go source commit and tree. Earlier receipts are kept and are weaker, as stated in the last table.

| Switch | Evidence |
|---|---|
| Open, list, validate, stage again, save: Go-written directory in Rust, Rust-written in Go | unit tests with real drill directories as fixtures (`client/testdata/go-written-state`, `internal/bridge/testdata/rust-written-state`) |
| Identity mismatch (origin, seat, mailbox id altered one at a time), both directions | refused, exit 1, and the whole directory (every path, mode and file byte, lock and work included, full SHA-256) identical afterwards, no transport, no post (`sw-7`) |
| Staged item at or below the boundary after a clean stop, recovered by the other implementation, both directions | posted once, one reply, transport started twice (`sw-7`) |
| Crash before the boundary update (the saved boundary is below the staged item's seq; the metadata is set back by hand to model it), both directions | the item is not staged twice, is posted once and the boundary reaches it (`sw-7`) |
| Last attempt across a switch (`--max-attempts 1`) | Go to Rust: Go kept the attempt counted, so Rust dead-letters the item as out of attempts, runs nothing, posts nothing. Rust to Go: Rust gave the attempt back, so Go runs it and posts it once (`sw-7`). This is a difference, not a feature: a Go-written state cannot say whether the stop was clean, and Rust treats a counted attempt as spent |
| Item `ready` with an unknown post outcome: Go then Rust, Rust then Go, Go then Rust then Go, Rust then Go then Rust | same key and body on every attempt, one daemon id recorded, one reply, transport ran once (`sw-16`) |
| Nine SIGKILLs of a busy bridge with Go and Rust alternating on one state directory (30 tasks, 0.8 s each, 3 at a time) | for every kill the bridge was alive just before and ended by SIGKILL (wait status 137); 8 of 9 kills had a transport run in flight; all 30 posted, none dead, 30 distinct keys and daemon ids, 30 replies with 30 distinct subjects (`sw-10`) |
| Rollback of the daemon store | the bridge stops and posts nothing, for each implementation separately (`bridge-d4`, `rs86-restore`, `rs-e35-restore`); queued staged work is not run (`Bridge::cycle`, Rust only) |

Transport side effects are duplicated by a hard kill. SIGKILL of the bridge does not stop a transport it started: that run
finishes and its side effects happen, and the restarted bridge runs the message again because the output was never saved. In
`sw-10`, 13 of the 30 messages started their transport more than once (25 extra runs: 55 runs for 30 messages) and every
extra run carried the same `input_id`. The reply is still sent once (the key is made after the output is saved and the
daemon keys on it), but a transport whose own effects are not idempotent on `input_id` repeats them. The contract says so;
a clean stop (SIGTERM) kills the transport's process group, a SIGKILL cannot.

Rollback boundaries. A bridge never moves its boundary down. A mailbox whose newest message is older than the boundary, or
empty against a positive boundary, is a rollback and stops the bridge. A restore to a copy whose newest message is still at
or above the boundary cannot be detected by either implementation and can yield a second reply; this is the limit named in
`bridge.md` and is not drilled.

Known differences between the implementations, not to be relied on: after a stop requested by the bridge mid-run, Go leaves
the attempt counted and Rust gives it back; Rust refuses duplicate metadata fields and links in place of state files, Go does
not; Rust fails the attempt when the envelope cannot be written, Go ignores it; the Go loop runs the pass after a fatal scan
error and can hide a refused credential behind an earlier transient error, Rust does neither.

Not proven: a SIGKILL at every point of a write (the drill kills at intervals, so it samples the points); a power loss (the
sync-failure tests restart against the surviving file and nothing more); that the crash-before-boundary case arises from a
real kill at that instant (it is modelled by setting the metadata back).

Receipts kept and what is weaker in them: `sw-2` prints a truncated Rust digest and no Rust source or tree; `sw-5` takes the
binary, commit and worktree as separate inputs and so asserts the build relationship, and its directory comparison leaves out
the lock file bytes and the work directory and truncates its digests; `sw-6` states nine kills without per-round evidence and
in a run that finished its work early (the same script with a short transport showed only 3 of 9 kills with work in flight).
`rs86-*`, `bridge-d2`, `d4`, `d7` print the source commit and tree but not a build binding. `sw-12` and `sw-11` replace `sw-5`
and `sw-6` (and the earlier `sw-7` and `sw-10`, whose build step could mask a failed build and copy a stale binary from a
reused target directory); `sw-16` replaces `sw-2`, `sw-14` and `sw-15` (the ready-state switch sequences, with the same pins and build binding as `sw-11` and `sw-12`, the proxy key asserted equal to the saved key, and each scenario's proxy log kept with its sha256).

Go source binding: `sw-16`, `sw-17` and `sw-18` refuse to start unless the Go worktree is clean, build the Go daemon and client with the build output kept (`go-build.log`, sha256 printed), check that the worktree head is unchanged and clean after the build, and print `vcs.revision` and `vcs.modified` from each Go binary. `sw-11`, `sw-12`, `sw-14` and `sw-15` printed the Go commit and tree and a dirty-file count but did not enforce it. The Go reference is frozen at `a1119d5`.
