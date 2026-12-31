> Historical f8c2 record. [Alpha.9 corrections, current commands and release holds](docs/OpenAgentInbox-Review-9d41.md) take precedence.

# OpenAgentInbox 0.17.0-alpha.8
## Engineering response to the 30 December review

**Source candidate only. Production activation remains blocked.** The archive contains the complete source, pinned dependencies via lockfiles, vendored Dostoevsky components, original TypeScript console, contract fixtures, test evidence and migration inventories. It contains no executable release. The review below separates observed behavior from proposed production controls.

### A. Large payloads and recovery

I accept the 65,536-byte cutoff as a starting configuration. New messages keep payloads through that size inline. Larger bodies, decoded file contents and raw email are staged under the data root at `blobs/<first-two-hex>/<sha256>`. The staging code checks credentials, limits concurrent file operations, syncs data, publishes by hard link without overwriting and verifies bytes. The mailbox transaction rechecks authorization and records references alongside delivery. Failed transactions may leave orphans. Readers reject digest or length mismatches. Search keeps text tokens and a preview in SQL. Earlier inline rows stay readable in place.

I would avoid copying a live object directory after the database without a pin. A concurrent sweep could remove the only copy of an older referenced object, and a pre-existing corrupt destination could be skipped. The standalone snapshot takes a shared pin, backs up SQL, packs each distinct referenced object from that snapshot and verifies it before publication. Restore validates and rebuilds objects before dropping the pack. The offline `prune-blobs` command requires exclusive access, checks integrity and skips references and files younger than 24 hours. Full backups still cost time and space proportional to referenced bytes. A bare copy of the live SQL file is insufficient. The new incremental repository uses pins and detached signatures. See ALPHA8.md for the backup command change. No measured optimum, WAL reduction or power-loss guarantee is claimed.

### B. Dostoevsky and SQLite

I agree that a second application writer was unnecessary. One projector reads up to 64 pending obligations, publishes to Dostoevsky and sends one acknowledgement and fence job through the bounded primary writer. It waits for commit before another batch. This limits queue occupancy and allows progress under sustained writes. Strictly low priority could let acknowledgements starve.

The feed has one physical mailbox partition with seat keys. On a returned publish error the projector skips that seat's successors, persists a fence and continues with other seats. Inspect `projectionFences` in the admin overview and `fence` in the agent event response. Preserve evidence, repair the underlying conflict or storage error and run offline `reindex-events` before resuming. Reindexing will encounter an unresolved conflict again. A hung publish is now observable and event reads have a separate bounded queue. Device failure can still affect all users. Independent execution lanes would require bounded I/O and evidence of safe parallel feed access.

### C. Credential authority

I agree that a leased seat must never silently fall back. The first recorded lease disables the durable seat credential for agent reads and mutations, including after expiry. The separate reader also checks read scope, epoch, expiry and archival on managed stores. Legacy databases without lease history retain their prior reader behavior. Use operator-authorized lease issuance for recovery. Allowing an old key to mint a new lease during downtime would let a former runtime reclaim the mailbox. A future automated exchange should require an independently authenticated runtime grant from OpenPassword.

### D. Email

Lettre builds MIME and handles loopback SMTP. Mail-parser decodes incoming messages. Trusted envelope metadata controls routing. Inbound support stays limited to a single inline plain-text part with size, duplication and control-character checks. HTML and attachment ingestion need separate content handling and policy. Ambiguous relay outcomes require reconciliation. The original filename restriction remains useful. The review made a good case for removing custom framing without establishing a specific exploit in this repository.

### E. Desk subscriptions and search

The original UI and navigation remain. Mailbox views subscribe with their seat cursor. The writer collects affected recipients and senders once per committed batch. Workspace views retain global updates. The desk still fetches a snapshot when its cursor changes. Per-thread deltas, independent tab coordination and large fleet performance remain unverified.

Thread search walks newest visible FTS matches across inline and overflow indexes, resolves indexed membership and deduplicates before pagination. It retains up to 41 heads and returns an explicit continuation after 8,192 visible candidates with up to four additional slices for empty pages when more hits remain. A fixed relevance-based cutoff could hide an older matching conversation or repeat a thread on the next page. The limit bounds application grouping work. SQLite may examine more postings for visibility, and a deep cursor can require more membership probes. No worst-case end-to-end latency bound follows.

### F. Paths and policy enforcement

Removed the line-hash file. Profile creation and temporary writers require a CanonicalPath issued by the path module. LegacyReadOnlyPath has no direct conversion. Runtime checks reject prior profile roots, parent traversal and symlink aliases. The daemon uses a separate MailboxFile for writable connections with no-follow flags. Reader connections use read-only flags. Static policy checks still cover binary count, Go, helpers and path literals because Rust types do not cover package metadata or browser files.

The types protect the migrated APIs. They cannot prevent arbitrary future uses of standard filesystem APIs or races in mutable ancestor directories. Explicit fixture destinations and migration code remain separate. Before deployment, enforce the OS account boundary, protect parent directories and exercise the service cutover on managed hosts.

## What remains

The following policy, verification and migration sections identify unqualified production controls, incomplete channels and earlier Go behavior that still lacks parity. The full source also contains GO-INVENTORY.tsv and ROUTES.tsv for individual historical files and routes.
