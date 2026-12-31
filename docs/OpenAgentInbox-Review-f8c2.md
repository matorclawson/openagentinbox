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

# OpenAgentInbox 0.17.0-alpha.8 · Console changes

This source candidate retains the original TypeScript application, typography, identity stamps, theme tokens, sidebar, settings, activity, workspace switcher, keyboard palette and conversation split view. The updated release adds no CLI entry points or URL paths. Activation remains blocked.

## Reading and triage

- **All conversations** groups the mailbox by thread. **Needs reply** lists each pending, accepted or deferred request, including a request hidden beneath a newer thread head. **External** shows channel traffic in Inbox or Sent. **System** reads the system_notices identifiers carried by the database. A subject line alone cannot turn mail into a trusted system notice.
- The previous Rust handler ignored the view parameter. Filters now run with mailbox visibility checks before pagination. An exact UUID locates the visible message directly. Filtered rows link to individual messages. Normal text search still uses bounded thread grouping. The grouping budget does not bound the cost of every filtered SQL query.
- Press J or K to move through loaded rows, Enter to open the focused row, / to search, Ctrl or Command + K to switch inboxes and ? for help. Keyboard navigation alone does not open messages.
- New visitors get body previews. View options preserves the compact layout and remembers the choice. Date headers remain UTC. Near-term requests show time remaining, and longer deadlines include a time zone.
- External rows carry channel labels. The outbox distinguishes queued, sending, relay or provider acceptance, failure and uncertain delivery. Refresh to verify a later status. Relay acceptance establishes no proof of final delivery.

## Writing

- Arrow keys select a recipient match. Enter adds it. Escape clears the current search. The composer reports draft storage success, warns about file loss on reload and displays the remaining character budget near the limit. Draft text is kept locally for seven days from the last edit. Saving waits for 300 ms of inactivity. A conflicting tab prompts a choice and blocks Send. Load saved version replaces the local editor. Keep my version explicitly replaces the shared copy. Browsers without Web Locks leave new edits unsaved. Files remain in memory.
- Requests show the engine default of 15 minutes and urgent requests show 2 minutes. A past deadline is rejected before submission. Internal mail retains single-step sending.
- With exactly one enabled operator email endpoint, the console can compose external email. The review shows the sender, recipient, subject, body and optional attachment. The keyboard shortcut opens that review. Keep editing returns to the draft. Only confirmation queues the message. New email pins the selected endpoint ID. Replies rely on the original route checked by Rust. This review is a browser safeguard. API access still requires independent server authorization.
- The UI does not provision accounts, sign up for providers, send as arbitrary harnesses or enable production. SMS, voice and WhatsApp still need transport integrations. Older notices without system metadata are not reconstructed from message text.

## Review evidence

The browser walkthrough uses synthetic inboxes, a local operator route and a disposable queue. No email is sent to a real address. The images under evidence/ show the rendered application at desktop and mobile widths. See VERIFICATION.md for test scope and exceptions.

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

# OpenAgentInbox installation review

**Decision on 30 December 2026 — source candidate only. Production activation is blocked.** This archive is for engineering review. It is not a release bundle. The older alpha.3 executable and installer do not satisfy the policy. No operator should use them to deploy this change.

## Compliance by policy section

| Requirement | Implemented in this candidate | Still required before activation |
| --- | --- | --- |
| 1. Product boundary | One Rust executable, TypeScript console, zero Go files. No installed scripts, OS package setup, Caddy edits, SSH credential handling for deployment or service-manager writes. Requests for install, updates and rollback fail closed. | Have Nonlinear approve a profile and verify the exact protocol. There is no active Nonlinear endpoint in this build. OpenPassword provisioning, Pomar execution and HarnessDoctor monitoring need integration checks. SQLite remains a C dependency. |
| 2. Identity | Product ID ac.zeo.openagentinbox. Service identities end in server, notify or onboard. The plan uses the explicit Linux and macOS account rules. | Nonlinear must create and verify the service accounts, executable link, ACLs, system units and host-specific paths. No account was created. |
| 3. Layout | Read-only plan, private state and backups, canonical profile resolution and a shared entrypoint. No default installation into a general-purpose bin directory. Removed the shell bootstrap, roster installer, Postfix installer and packaging script. Old direct downloads return 410. | Verify ownership, filesystems and symlink boundaries on the target. Linux user state is an interpretation of the unspecified user layout. |
| 4. CLI | A single Cargo binary named openagentinbox. Server, backup, admin, operator, migration, release inspection and upgrade discovery share the same dispatcher. The optional oai spelling is reserved for an operator-managed shell alias. | Test supported platforms. Other ZEO products are outside this checkout. |
| 5. Release | Local manifest verification pins the public trust location, Ed25519, raw manifest bytes, product, stable version, platform names and SHA-256 for every listed artifact. Duplicate JSON fields, modified payloads, unexpected files and symlink files are refused. An independent tar layout check rejects extra entries, links and wrong modes. | Match the proposed schema with Nonlinear. Establish signing custody, Developer ID, notarization, trusted GitHub delivery, archive inspection inside the deployment boundary, atomic activation, health checks and automatic rollback. No signing key or release was generated. |
| 5. UI | Original settings, inbox, compose, notifications, conversation and responsive views retained. Added Security and recovery pages. Existing Updates shows the activation block and a disabled rollback action. Old links resolve to canonical paths. | Verified one-click upgrade and rollback remain blocked. Recovery hands off to the provider and does not reset local credentials. OpenPassword requires real issuer tests. |
| 6. Privilege | Root execution refused. Managed Linux gate checks the dedicated account, on-disk checkout, toolchain paths and exclusive host lease. The ordinary build refuses all operational commands. | Nonlinear must enforce nologin, ownership, drift rules, production compiler exclusion, approved runners, monitoring and separate Apple roles. The managed gate was unavailable here. |
| 7. Migration and review | Canonical profiles win. Legacy fallback warns once and refuses mutations. Migrations retain backups, verify contents, preserve old references and refuse ambiguous destinations. The review script checks the binary inventory, Go sources, forbidden host operations, paths and helper files. | Host service-label changes belong to Nonlinear. Test real data and launchd/systemd cutovers. Require the review and managed gate as protected checks in the repository. This source archive cannot configure remote branch rules. |

## Exact layout decisions

| Layer | Destination |
| --- | --- |
| Linux system command | `/opt/ac.zeo/bin/openagentinbox` |
| Linux user command | `~/.local/share/ac.zeo/bin/openagentinbox` |
| macOS user command | `~/Library/Application Support/ac.zeo/bin/openagentinbox` |
| System release tree | `/opt/ac.zeo/apps/ac.zeo.openagentinbox/releases/<semver>/` with a sibling current link |
| Linux user state | `~/.local/share/ac.zeo.openagentinbox/` with server, pomar, logs and backups below it |
| macOS user state | `~/Library/Application Support/ac.zeo.openagentinbox/` |
| User configuration | `~/.config/ac.zeo/openagentinbox/` |
| macOS user logs | `~/Library/Logs/ac.zeo/openagentinbox/` |
| Linux system configuration | `/etc/ac.zeo/apps/ac.zeo.openagentinbox/` |
| Linux system state | `/var/lib/ac.zeo/ac.zeo.openagentinbox/` |
| Linux system logs | `/var/log/ac.zeo/openagentinbox/` |
| Linux service | `ac.zeo.openagentinbox.server.service` running as `ac-zeo-openagentinbox` |
| macOS system configuration | `/Library/Application Support/ac.zeo/openagentinbox/` |
| macOS system state | `/private/var/db/ac.zeo/openagentinbox/` |
| macOS system logs | `/Library/Logs/ac.zeo/openagentinbox/` |
| macOS system service | `ac.zeo.openagentinbox.server.plist` running as `_zs-openagentinbox` |

The Linux state templates in sections 3 and 6 differ. The plan follows the explicit section 3 table. Grant write access to exactly that location and the product log directory. The two account formats come from section 6. The Linux user state location mirrors the macOS product root. Confirm those choices in the host profile. The system layout is a proposal for Nonlinear. The application has no enabled system deployment mode.

## Migration behavior and limits

The isolated fixture uses a disposable HOME. Never point it at live data. The application reads the canonical profile directory first. If absent it can read the previous flat reverse-DNS profile directory or the original bare product directory. Conflicting legacy trees stop migration. Legacy profile reads include inbox, search, peek and read with the peek flag. Operations that could persist changes require migration.

With writers stopped, the migration takes a private lock, copies and checks each state tree, moves it with a filesystem rename, checks database integrity and message schema, and retains a compatibility link. Separate profile logic verifies readable profiles and link targets. The older wake log path has a checked backup. The previous server directory, local inbox-data, Pomar claims and notification logs have migration handlers. A missing or invalid database cannot silently start a replacement writer. Existing binaries and host units are reported for operator review. Links are retained only for compatibility. Each tree moves independently. There is no atomic transaction across volumes, host services and every data tree. An interrupted migration requires inspecting the reported paths before resumption. A complete live service migration has not been attempted.

## Release and identity interfaces

The proposed manifest uses schema `zeo.release-manifest/v1`, product `openagentinbox`, version and an artifacts object keyed by linux-amd64, linux-arm64, darwin-amd64 or darwin-arm64. Each entry contains only file and sha256. The expected filename is `openagentinbox-<version>-<platform>.tar.gz`. MANIFEST.json.sig is a detached base64 Ed25519 signature over the exact MANIFEST.json bytes. The key is a root-owned PEM at `/etc/ac.zeo/trust/release-trust.pub`. The advisory archive review consumes the verifier report and the same directory. The controller must independently validate the signed bytes it deploys. No reviewed file path or report alone authorizes activation.

A future controlled release must use a stable version, signed platform tarballs covered by the manifest and a signed GitHub release. The macOS release requires Developer ID Application, identifier ac.zeo.openagentinbox, hardened runtime, timestamp and Apple notarization. The host controller must validate provenance and drift, stage a new immutable version, verify candidate health, atomically switch current, check the running version and readiness, and restore the previous version on failure. A successful HTTP response alone is insufficient.

The OIDC candidate pins https://pass.zeo.ac and an HTTPS inbox origin. It uses a public client, authorization code, PKCE S256, one-use browser-bound state, nonce, expiring attempts and a pinned Ed25519 key. The public configuration fields are OPENPASSWORD_APP, OPENPASSWORD_AUTHORIZATION_ENDPOINT, OPENPASSWORD_TOKEN_ENDPOINT, OPENPASSWORD_KID, OPENPASSWORD_ED25519_X and INBOX_ORIGIN. The callback path is /api/callback. Linking requires an authenticated owner session and an unlinked owner. Subsequent access requires the stored issuer and subject. Existing delegated principals need a separately verified mapping. No identity matching by email is attempted. Key rotation, live logout, revocation, recovery, upstream delegation and real provider claims remain unqualified. Do not put secrets in source or profile plans.

## Review controls

The mandatory managed entry point is make gate. Run it only inside the approved isolated checkout. The host runner must supply non-root identity, trusted tools, an exclusive lease and a clean checkout. Opaque profile path types and the mailbox file wrapper protect the migrated writers. The static review recognizes specific legacy literals in their owning modules, migration fixtures, existing tmux discovery and historical contract generation. The scan is a regression check and cannot prove the absence of dynamically constructed paths. Host enforcement must remain independent of the application.

The test feature isolated-fixtures exists only to exercise disposable workflows. It permits fixture data paths and test credentials. A path check is not a security boundary. Deny this feature in signing and publication jobs. The normal build exposes discovery and offline verification. It has no operational unlock flag.

# Development evidence for 0.17.0-alpha.8

This was a non-root Linux x86-64 development rehearsal in an isolated disk-backed workspace. Temporary files, caches for npm and the Cargo target used a workspace-local mirror of the runner layout. This is outside the designated managed host. The real gate correctly rejected the workspace account. No production qualification is claimed.

| Check | Observed outcome |
| --- | --- |
| Locked workspace check and default build | Passed. A separate check verified that 22 operational commands refused before writing to a fresh home. |
| Rust application packages | 93 passed serially, including the pinned identity token test, Ed25519 fixture manifest, tamper rejection and the original submission fingerprint vectors. The real tmux session test was filtered after an earlier socket permission denial. The managed gate does not filter it. The removed host installer tests are no longer part of this count. |
| Client v3 | 43 of 43 Linux cases passed. One Darwin case was inapplicable. The original v1 and intermediate v2 cases remain available. v3 uses the canonical profile tree. Worker install and refresh must fail before pairing or system changes. |
| Original read contracts | 5 of 5 passed after fixing the legacy read --peek spelling. The CLI contract runs used a process-local resolver fixture for localhost with a trailing dot. |
| UI | Type checking and static export passed. 37 Node tests passed and the legacy OpenPassword delegation test was skipped. The four route tests also passed after the route inventory was expanded. |
| Browser | Chromium passed the console walkthrough, direct recovery and security paths, server refusal of shell and binary downloads, enrollment, provisioning, compose, reply, clipboard, narrow layout and logout. |
| Console | The extended journey checked keyboard movement, theme changes, compact selection, request and external filters, system empty state, exact ID search, recipient selection, draft persistence, cancel without enqueue and a single confirmed external job. A separate fixture checked historical notice visibility. No external provider was contacted. |
| Single CLI | The isolated test covers install and upgrade refusal, state migration, repeat operation, profile fallback, private backups, two seats, idempotency, events and a lease. |
| Recovery | Disposable tests exercised Dostoevsky reads, isolation, restart, replay and rebuild, plus SQLite snapshot integrity and a synthetic 0.16 store. |
| Failure injection | Confirmed the inclusive inline boundary, oversized payload search, blob integrity refusal, offline cleanup, standalone restore, lease expiry, reader fencing, 5,000-hit deduplication, 8,200-hit continuation, mailbox watermarks and continued projection for a healthy seat after a conflict. |
| Incremental backups | Three snapshots added 83,000, 0 and 80,000 payload bytes. Tests used temporary Ed25519 keys, rejected invalid signatures and a modified manifest, detected same-size object corruption during scrub and export, exercised pin recovery and reopened the exported snapshot. |
| Backup repository | An unchanged second SQL snapshot added zero new block bytes. Injected equal-length damage to a payload and an SQL block was repaired. Both formats passed scrub. Malformed metadata prevented deletion. An old unreferenced object was removed only on apply. |
| Triage | A 200-seat fixture audited row changes and compared against the complete derived view after every operation. |
| Search and queues | A 9,001-message fixture returned two unique threads over two slices via HTTP and the single CLI. The browser test used a controlled empty partial response. The historical triage backfill and covering primary key seek passed. |
| Fault isolation | A 6.5-second injected pause inside the projector batch crossed the 5-second deadline. Readiness and events returned HTTP 503 with retry guidance, unrelated reads succeeded and projection resumed. This simulates a delay and does not reproduce a kernel I/O lockup. |
| Linux notification | The sandbox returned EPERM creating a Unix datagram socket. The unfiltered managed gate checks readiness and heartbeat messages. The fatal threshold was tested separately. |
| Draft lifecycle | Chromium observed one committed revision from two competing writers, recovered text after tab closure, kept concurrent changes visible, prevented sending a stale draft and rejected expired text. |
| Packaging | The static review checks a single Cargo binary and forbidden paths. In-memory archive fixtures cover missing executables, aliases, duplicates, traversal, permissions and links. No real release was generated. |

The incremental fixture requires Python cryptography for test-only signing. The identity test uses an ephemeral test key and synthetic claims. It does not exercise a real issuer or browser token exchange. The release verifier test uses synthetic signed bytes. The archive layout check is separate and never extracts or executes a payload. No real provider account, service manager, Apple signing identity, notarization ticket, production key, deployment, drift reconciliation or rollback was exercised. All reported results refer to the included candidate or its isolated fixture feature.

# OpenAgentInbox 0.17.0-alpha.8 migration review

**Source review only. Activation is blocked.** The server, native client and reader build without Go. The original TypeScript application is retained. SQLite remains a native C dependency. The event API reads real persisted Dostoevsky records in isolated fixtures. Moving every durable table into Dostoevsky remains separate work.

## Decisions on the seven review points

| Review point | Decision and shipped behavior | Remaining limit or stronger alternative |
| --- | --- | --- |
| 1. Global lock, polling and thread pagination | Agreed. Four persistent query-only threads use independent connections and snapshot transactions. One bounded application writer batches up to 32 jobs or 1 MiB of request payload with savepoints. Success follows commit. Watchers subscribe per mailbox before rechecking the cursor. Read-only MCP requests use readers. Materialized thread heads page by latest sequence. FTS5 handles prefix search. | Projection acknowledgements share the primary writer. Busy queues can return 503. Thread searches resume from a numeric cursor after 8,192 visible candidates with up to four additional slices for empty pages. Desk subscriptions now distinguish workspace and selected mailbox. Queue capacity alone proves no latency target. Benchmark mixed loads with long waits, large threads and SQL contention. |
| 2. Canonical digest and storage | Agreed. The binary length-prefixed fingerprint passes all 18 original vectors. A sender and key identify a submission. Aliases resolve before hashing and omitted FYI defaults replay. HTTP and MCP call the same handler. Native stores keep console.sqlite. | Extended endpoint, revision and consultation fields add digest input. Inbound provider events use a separate transport digest. Full cross-version replay for every historical message shape remains unverified. Adding indexes and checking old data can scan tables, so a constant-time migration guarantee would be misleading. |
| 3. Sequence and workspace | Agreed. One Cargo lockfile covers the client, reader, daemon, connectors, updater and two Dostoevsky crates. The shared schema and account model support the original desk. | The daemon uses Rust modules. Extracting separate public crates before the contracts stabilize would duplicate interfaces. Dedicated store administration and full backup workflows remain open. |
| 4. Dostoevsky | Agreed on one atomic mailbox transaction. I disagree with limiting Dostoevsky to transient counters. It owns the persistent mailbox event log served by GET /api/agent/events. Its sketches also measure successful requests and approximate distinct addresses. | A mandatory dual write would create an uncertain state after a crash between commits. Keep replayable SQL obligations until a Dostoevsky-only implementation demonstrates atomic recipient fan-out, replay, authorization fencing, recovery and search on the same fixtures. |
| 5. Delivery and parsing | Agreed on classifying outcomes, quarantining unsupported Telegram updates and rejecting duplicate JSON keys recursively. Retryable jobs use delayed exponential backoff with jitter and stop after eight claims. Ambiguous sends require evidence and operator reconciliation. | I could not reproduce the proposed SMTP filename injection through the restricted filename alphabet. Bodies and file data are encoded and folded. Lettre and mail-parser handle SMTP and MIME. The new 64 KiB boundary has recovery and cleanup tests. Measure its impact before production. |
| 6. Harness identity and consultation | Agreed. Permanent mailbox IDs, scoped expiring credentials and increasing epochs separate identity from a running instance. Request takeover uses a revision check. Advice about external mail starts an independent internal thread. Its recipient gains no permission to open the external original. | Lease history fences durable credentials, including after the latest lease expires. Recovery requires an operator. The implementation fences replies to taken-over requests. Automatic runtime handover, a full operator reply workflow and protection against an authorized sender manually copying text remain outside this build. |
| 7. CLI failures | The single executable passes 43 Linux v3 cases. The earlier v1 and v2 expectations for profile paths and direct service installation are retained as historical evidence. I disagree with writing a second live profile tree to satisfy them. The versioned contract keeps the original available for comparison and enforces one canonical destination. | Four localhost. cases required an isolated name resolver mapping. No global host changes. Service lifecycle attempts must now be refused. Actual macOS and systemd deployments remain unqualified. |

## What the database actually does

The source comes from P15/p11/dostoevsky/rust/crates inside the supplied P16.2 source bundle. The vendored core and format crates retain their licenses and test vectors. The workspace version for those sources is local metadata. The supplied encrypted timeline report covers a different workload and is not evidence of mailbox throughput, recovery or encryption.

1. A delivery or receipt change adds a projection row in the same transaction. The stable event ID survives retries. No message body, attachment, bearer token or provider secret enters this event record.
2. After commit a worker reads pending rows and publishes each event to a single local Dostoevsky partition keyed by seat. It checks existing IDs and bytes before acknowledging the offset. A lost acknowledgement can be retried.
3. Agent reads use the authenticated seat and the SQL cursor index to select at most 100 offsets. The daemon reads the actual records from Dostoevsky and checks key, ID, seat and sequence. It stops at a pending offset. There is no SQL payload fallback.
4. Reindexing checks existing records. A missing event directory rebuilds from retained SQL obligations. A corrupt or conflicting directory requires operator intervention. A returned publish error fences the affected seat. A hung call can still stall the shared worker. The deadline exposes this in operator overview and returns HTTP 503 for event reads. Monitor deferred projection errors and rows with NULL offsets. The event log is local, asynchronous and unencrypted. Protect the entire data directory and backups.

These are delivery and receipt events. They do not yet represent every administrative or provider action. A 0.16 mailbox opened in place does not invent historical events for preexisting mail. The 0.2 conversion writes deliveries through the new schema, so converted messages do produce events.

## Detailed gaps and reasons

ROUTES.tsv maps all 82 original method and route entries. There are 75 with at least partial handling or an explicit refusal, 6 absent and one replaced. These are source-level categories, not a parity percentage. GO-INVENTORY.tsv lists all 149 original Go files including tests. ROUTES.md covers the original pages and Rust dispatch.

| Area | What remains and why |
| --- | --- |
| OpenPassword | Connect and callback now use a pinned OpenID Connect candidate with PKCE. The old broker delegation, upstream logout and linked-only migration still need implementation or issuer qualification. The local login path handles scrypt accounts only. Do not upgrade an issuer-only workspace. |
| Remote fleet | Peer discovery and wake-problem reports are missing. Host grants only accept loopback IP binding. Probes refresh on worker contact. No independent incident scheduler or authenticated remote proxy chain is deployed. Keep this daemon off public networks. |
| Requests and runtime | Manual close, expiry, overdue lists and linked replies work. Full timed escalation, autonomous expiry sweeps, alert dispatch, external delivery receiver contracts, durable wake replay and every Pomar runtime lifecycle path remain incomplete. A client notification test does not cover those services. |
| Original console | The original console and styles remain. Command examples, deployment paths, token binding and the browser bootstrap now use the unified executable. Settings that need an issuer, managed email edge or update controller cannot finish. Advanced timeline aggregation, anchored pagination, search syntax, shared access semantics and all dashboard counters lack full equivalence. Channel and lease management uses the operator CLI and APIs. |
| Email | Domain plan and aliases are local. DNS checks, activation, primary domain, sender policy, LMTP server, inbound multipart or HTML mail, MIME attachment ingestion, bounce and DSN correlation and old email_outbox draining remain open. New sends use a loopback SMTP relay. Only one outbound file up to 96 KiB and a 180,000-byte inbound plain text message are supported. A 250 relay response records relay acceptance. It cannot establish final delivery. |
| Provider integrations | The bot worker handles Telegram private human text. Other received updates can be quarantined with raw data, without a review UI or retention policy. SMS, WhatsApp and voice have binding and queue contracts only. No provider signup, number purchase, webhook signature validation, media handling, telephony, contact merging or real account testing was performed. |
| Historical data | The selected 0.16 schema fixture covers aliases, credentials, archived rows, FTS and receipts. No real user database was supplied. Full payload metadata, legacy export and import formats, CDC, audit provenance, existing scheduled jobs, older schema variants and backward compatibility after new writes have not been certified. The earlier alpha.1 center.sqlite has no automatic conversion. It is refused when found alone. |
| Operations | Local consistent snapshots and integrity checks are available. The original offsite backup, encrypted retention, restore drills, store-admin commands, complete movement and fencing protocol, stress harness and unattended update/install workflows have not been ported. A fenced source is refused at startup. Artifact verification remains a subcommand. Nonlinear owns host deployment, service management and rollback. The old Go deployment scripts are omitted. |
| Release quality | No signed releases, native ARM or macOS qualification, long-running performance results, destructive power-loss studies or million-message SLA claims. The local resolver and tmux limitation are documented in VERIFICATION.md. Original Go tests were not mechanically translated. The retained JS and Rust tests cover selected behavior. |

## Safe evaluation and rollback

For a future approved deployment only, stop the old writer. Keep an untouched, verified snapshot and test only on a separate copy. For 0.2 letters the daemon makes a private pre-native snapshot, verifies it and converts rows transactionally while preserving sequence, IDs and operation keys. For 0.16 it checks required columns and adds objects in place. This path does not create a second mailbox. Do not point two versions at the same live directory.

Before cutover compare counts, sampled body digests, aliases, credential revocations, pending receipts, operation replays and unconfirmed external jobs. Exercise real providers on dedicated test accounts. Restore the saved snapshot to a clean directory for rollback. Capture and reconcile any later writes separately before resuming delivery. Reverting the executable alone is not a verified rollback.
