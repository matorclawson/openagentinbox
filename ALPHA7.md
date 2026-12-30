> Historical alpha.7 decisions. See ALPHA8.md for current formats, limits and supervision.

# OpenAgentInbox 0.17.0-alpha.7

**Engineering review · 30 December 2026 · source only**

The console, engine and single CLI are included in the source archive. Production operations stay blocked. All examples below describe isolated fixtures. The release verifier and the backup signature verifier have separate trust keys. No provider credentials, deployment identity, production signing keys or release binaries are included.

## Decisions on the five proposed changes

### A. Incremental backups

I agree that repacking historical blobs on every run wastes I/O. The default `openagentinbox backup` now returns a snapshot identifier and a **manifest path**. A caller expecting a portable SQLite file should use `openagentinbox backup --standalone`. The original `snapshot FILE` operation also remains available.

The backup repository lives in the canonical private state tree under backups. Each snapshot has a SQL file and a manifest. The object directory is shared across snapshots. During the SQL copy and reference enumeration, a shared lock excludes pruning. The backup syncs the reference list under gc_pins, holds a file lock on that list and releases the global lock. The offline pruner protects listed objects while the backup runs. A later sweep can retire abandoned locks after a crash.

I disagree with linking the live object into the backup. Two names for the same inode share the consequences of in-place corruption. The first transfer copies and verifies an independent object. The backup uses length checks for reused objects and publishes its manifest last. A same-length corruption can escape an incremental run. Use a scrub for full verification. These local copies still share a device failure domain.

| Operation | Result |
| --- | --- |
| `backup` | A pending, unsigned snapshot. JSON reports addedBytes, added, objects, id and backup. |
| `backup seal ID` | Accepts a raw 64-byte detached Ed25519 signature on stdin for the exact manifest bytes. Checks against the raw 32-byte public key at `~/.config/ac.zeo/openagentinbox/backup-trust.pub` and validates the SQL digest and object inventory. Never takes a private key. |
| `backup scrub ID` | Checks all referenced bytes and the SQL inventory. A present signature must validate. Unsigned snapshots remain labelled unsigned. |
| `backup export ID` | Requires a trusted signature, checks the manifest and materializes a new standalone snapshot with verified objects. The source signature covers the source manifest. The exported file has no separate signature. |
| `backup --standalone` | Packs the current mailbox in one portable SQL file with its referenced objects. |

This change makes the **object transfer** incremental. Each run still copies, hashes and checks the SQL database and enumerates references. Sealing assumes an independent signer and protected public key provisioned by the operator. Scheduled signing, scheduled scrubbing, retention, repository garbage collection, encryption and remote replication remain open. There is no automatic trust fallback.

### B. Broad searches and cursors

I agree with returning usable results as soon as a slice finishes. A per-page set in the suggested pseudocode forgets previously emitted roots. It can return the same conversation repeatedly or skip the lookahead item. Rust now uses a strict descending sequence bound, deduplicates locally, and probes newer visible matches of each candidate thread using thread_order on subsequent pages. The cursor is numeric and survives process restarts.

The normal page size is 40 heads. At the 8,192 visible-hit budget the server can return fewer heads, including zero. A partial page carries `scanIncomplete: true`, `resumeScanBeforeSeq` and `next`. Continue with the same seat, folder and query until next is null. The console provides **Continue deeper search**. For example, a harness starts with `openagentinbox --seat right threads inbox --search deploy` and appends the returned next value to request the following slice. Existing message-level search is unchanged.

I would keep newest-first ordering for mailbox triage. Relevance pruning changes the meaning of the result. The budget limits visible candidates processed by the grouping loop. It cannot guarantee a fixed number of SQLite operations. Hidden postings, newer membership probes and filtered text matches still cost work. Concurrent mutations can change results between requests. A fully frozen multi-page search would require snapshot semantics.

### C. Sparse triage queues

I agree with indexing the filtered set. The proposed partial indexes use columns spread across deliveries, receipts, routing metadata and system_notices. SQLite cannot express those cross-table predicates in a partial index on deliveries. The new triage table stores only qualifying memberships under the key (seat, folder, kind, descending sequence). Transactional triggers refresh memberships and first opening an older store creates the initial index in the schema transaction.

The queue lookup seeks a seat, folder and kind with a sequence range before fetching up to 41 records. The normal visibility and state checks still apply. Text search and fan-out add work. First-open backfill scans existing data. Updating a membership can recompute all recipients of a message. This trades some write cost for predictable sparse reads. No fleet-scale latency guarantee is claimed.

### D. Dostoevsky stalls

I agree with a monotonic deadline and disagree with abandoning an in-flight publish and launching a second writer. The original call could complete later. A single projector and a dedicated event reader expose atomic start times. Health is calculated on demand. `operator overview` reports projector.stalled, batchMs, readerMs, deadlineMs and slowCalls. Event reads have a five-second deadline, return 503 when stalled and use a dedicated bounded queue. Callers retain their previous cursor and retry. Ordinary inbox reads retain four independent readers. Projection acknowledgements still share the primary writer.

A returned publish error still fences the affected seat. The watchdog handles delays separately. It cannot cancel a blocked system call, recover a permanently wedged device or protect against a process-wide freeze. A permanent stall still requires external supervision. No destructive timeout recovery runs inside the engine.

### E. Draft continuity

I agree with seven-day, browser-local text drafts scoped by origin, authenticated owner and draft slot. A thread draft remembers its original reply target. Opening another tab or reopening the composer recovers the text. A storage event warns an active editor when the saved copy changes. Sending is blocked on a detected conflict until the operator chooses the saved version or keeps the local one. Silent replacement could redirect or erase an in-progress reply.

Storage events work across tabs without maintaining another channel. Files remain memory-only. Sign-out clears drafts. Expiration is checked on access and owner initialization. Seven days is a logical expiry, with no guaranteed physical deletion while the application is closed. Local storage is plaintext and accessible to code running on the same origin. Storage denial or quota exhaustion can prevent persistence. Web Storage has no atomic cross-tab compare-and-swap, so perfectly simultaneous edits remain a race. A future shared-terminal profile should disable persistence or use a managed encrypted store.

## Supporting material

The console notes describe the preserved UI. The earlier architecture review is updated for this candidate. Policy and verification sections describe the source-only boundary. The migration inventory retains the remaining Go parity gaps and their reasons.
