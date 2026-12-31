> Historical f8c2 record. [Alpha.9 corrections, current commands and release holds](docs/OpenAgentInbox-Review-9d41.md) take precedence.

# OpenAgentInbox 0.17.0-alpha.8

**30 December 2026 · Source candidate · Production activation blocked**

The five findings led to changes in the Rust engine, single CLI, TypeScript composer and verification suite. The original console layout, visual language, keyboard navigation, file handling and external send review remain. Dostoevsky continues to serve the persistent event stream. SQLite still owns transactional mailbox state and search. This distinction matters when describing the Rust migration.

## A. Backup integrity and repository growth

I agree with periodic verification and block deduplication. I disagree with equating incremental retained data with incremental total writes. A SQLite backup step copies pages to a destination database. The current adapter needs a consistent temporary image. Reading raw pages from the active file could miss committed WAL data.

The v2 writer makes a private snapshot, pins its payload inventory, checks database integrity, then processes the SQL file in ordered 65,536-byte blocks. The last block can be shorter. A manifest records each digest and length in order, the complete SQL hash, and the distinct payload inventory. Database blocks and messages share the repository object tree. The temporary image is removed on ordinary return. Crashes may leave staging files. A v1 snapshot still uses its adjacent SQL file.

| Single CLI operation | Behavior |
|---|---|
| `openagentinbox backup` | Produces an unsigned manifest. `addedBytes` counts new payload bytes. `sqlAddedBytes` counts new SQL object bytes. `sqlBytes` gives the full image size. Repairs, temporary writes, fsync and manifest bytes are separate from new object counts. |
| `backup scrub ID` | Reconstructs and hashes SQL, compares its object inventory and verifies each payload. A present signature must be trusted. |
| `backup seal ID` | Verifies the exact manifest bytes against a raw 64-byte detached Ed25519 signature on stdin and the 32-byte public key in `~/.config/ac.zeo/openagentinbox/backup-trust.pub`. Verifies data before publishing the signature. Private keys stay external. |
| `backup export ID` | Requires a trusted signed snapshot and materializes a portable standalone copy. Its source signature covers the manifest only. |
| `backup --standalone` | Creates an independent portable database directly from live data. |
| `prune-backups` | Scans every retained signed and pending manifest under the repository lock. Reports unreferenced objects at least 24 hours old. |
| `prune-backups --apply` | Repeats validation and removes only eligible objects. Invalid inventory, orphan signature or damaged retained content stops validation before deletion. |

Every reused SQL block is checked. Payload lengths are checked each run. One of 16 digest buckets is rehashed per successful phase, with durable rotation. A continuously referenced object is covered within 16 completed phases. Bucket sizes can differ. A damaged object is replaced atomically only after the independent source passes digest and length verification. The resulting file is checked again. Historical objects absent from current state need explicit scrub and an independent recovery source.

I would keep snapshot expiry separate from collection. Automatically choosing an expiry date could remove the only recovery point. The collector preserves all manifests and standalone files. Retained snapshots still grow until an operator defines a retention policy. Collection fully validates each snapshot and can reread shared data. Run it separately from latency-sensitive work. For future reductions in write traffic, benchmark a WAL-aware incremental reader against the verified image under checkpoint, truncation, concurrent writes and crash recovery.

## B. Search continuation

Alpha.7 already tracked distinct roots per request. A second map would duplicate the same work. The new check uses the latest visible sequence for that folder to avoid a newer-match probe when the head is below the original cursor. A newer nonmatching message cannot suppress an older match. Missing head metadata falls back to an exact probe.

One ordered cursor shares the visited set over 8,192 visible matches and up to four more slices while no results have been found. Beyond the first slice, the engine checks elapsed time at each candidate and yields at 150 ms or 40,960 total candidates. Consumers must follow `next` even on an empty incomplete page. This budget is cooperative. An individual SQLite operation can exceed it. A strict latency objective requires interruptible queries and a resumable progress boundary. The numeric cursor assumes stable search membership across pages.

## C. Receipt amplification

Receipt state changes now touch only that recipient's request membership. Active-to-active changes and unrelated column updates require no membership rewrite. Delivery changes are scoped by seat, with separate handling of outbound external mail. Route and notice transitions refresh only their corresponding kind. The 200-seat SQL fixture counts actual inserts and deletes and compares the materialized rows against the source view in both directions. Closing one request changed one row. Closing all 200 changed 200. These counts measure mutations, excluding index maintenance and query costs.

## D. Dostoevsky supervision

A five-second projector or event-reader stall makes `/api/health/ready` return 503 and `Retry-After: 5`. Basic liveness and independent mailbox reads can still work. On Linux the process sends READY after binding and emits WATCHDOG heartbeats when configured. At a sampled stall age of 120 seconds the heartbeat task stops. The process keeps its writer lock.

I disagree with launching an alternate writer or relying on an in-process abort. A blocked I/O call can outlive a timeout. Nonlinear should provision notify mode, a finite watchdog interval, restart backoff and a stop policy for the service. On macOS an external monitor must poll readiness and escalate sustained failures. Neither service manager was configured here. Threshold tests and a simulated stall cannot establish actual host recovery.

## E. Draft conflicts

Web Locks serialize revision checks, writes, explicit replacement and send for each owner and draft slot. The losing editor keeps its text. A deletion leaves a revision marker. A 300 ms idle timer coalesces typing, and hiding the document requests a flush. A tab-local recovery entry protects pending text on reload when the base revision still matches. Drafts expire after seven days. Files remain in tab memory. Shared autosave is disabled without Web Locks.

I disagree that debouncing guarantees a responsive main thread. Storage and JSON serialization remain synchronous, storage quotas still apply, and an abrupt process kill can lose unflushed text. If large drafts cause measured pauses, use an indexed transactional store for draft bodies. The browser test queues two writers behind the same held lock and checks that only one revision commits and the losing tab cannot send.

## Handoff

VERIFICATION.md lists exercised paths and exclusions. MIGRATION.md records remaining migration and integration gaps. ROUTES.md maps the web and engine routes. The archive includes source and evidence only. Its checksum inventory supports integrity checks and carries no release authority.
