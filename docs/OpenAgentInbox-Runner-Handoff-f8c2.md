# OpenAgentInbox · Engineering handoff and release qualification

**30 December 2026 · 0.17.0-alpha.8 · Batch f8c2 · Source only**

**Decision — GO for isolated engineering tests. HOLD for release signing, publication and deployment.** Two different builds exist. The default executable refuses operations. The fixture executable enables them for disposable testing only. Neither is a production server. Signing either one does not create the missing production mode.

This document covers the migration from the supplied Go implementation through alpha.8. It is organized by behavior because the archive contains source and test records, without a verified commit-by-commit history. Paths are relative to the source root. No credentials, live mailboxes or private keys are needed for the offline tests.

| Reader | Start here | Expected return |
| --- | --- | --- |
| Operator and architect | Parts I and II | Decide the launch scope, data authority, release version and acceptance thresholds. |
| Linux and Darwin runners | Part III, sections 1–4 | Four independent native reports, including blockers and skipped checks. |
| QA, storage and integration owners | Part III, section 5 | Reproducible results, defect reports and recovery evidence. |
| Release engineer and signer | Part III, sections 6–7 | A signed handoff only after all applicable holds are cleared. |
| Reviewer | Appendices A–D | Individual test names, original routes, Go inventory and candidate path map. |

**Quick navigation** · [Work completed](#work) · [Open work](#pending) · [Runner matrix](#matrix) · [Execution](#execution) · [Acceptance checklist](#checks) · [Signing](#signing) · [Return template](#return) · [Test inventory](#inventory) · [Contracts](#contracts) · [Migration](#migration) · [Routes](#routes)

## Input identity

| Item | Value |
| --- | --- |
| Source archive | `OpenAgentInbox-Source-alpha8-f8c2.zip` |
| Archive SHA-256 | `eccb4f5193d856b29b9b0a32e490fdb1872d4b8ba4e784d9bcdde65036afa7ba` |
| Archive integrity | 469 source and evidence entries verified against SHA256SUMS, plus the inventory itself. ZIP CRC checks passed. |
| Cargo.lock SHA-256 | `6e0c8a6aaa7bec5d66ef3a498f1bf0e2e25c524e1ffaa3fa256597c28c43b7dd` |
| web/package-lock.json SHA-256 | `7402a2c9aebc87eac94cdc5cfcbd64ab0fd9b1227b772d26e8307702021b84cb` |
| SHA256SUMS SHA-256 | `c5bcc4b8d9db8e25d2134d7a703aa0274ad8ce89ccb1b38b951ca1471343472a` |

Use the archive hash to identify the reviewed bytes. Authenticate the handoff independently. A checksum inside the same unsigned ZIP cannot establish authorship. Record any local patches as a new candidate with a new digest. Never attach results from altered sources to the original digest.

<a id="work"></a>

# Part I · Work completed

## 1. Product and migration boundary

The target is a communications center where a harness keeps a durable inbox across runtime changes. Internal requests, conversations and receipts share one account model. An operator can map a channel address to a seat. People should eventually reach that seat from their existing email, messaging or telephone accounts. An address binding alone does not make a network transport available.

I catalogued the original Go tree, mapped its HTTP methods to Rust handlers and preserved compatibility fixtures. The original inventory totals 149 files across 88 implementation files, 54 tests and seven dependency files. The candidate contains zero Go source files. It has one explicit Cargo binary and a retained TypeScript web application. Python and JavaScript scripts support development and checks only. There is no claim of one-for-one test translation.

**Rust boundary.** The engine, native CLI, reader, updater verification and connector logic are in Rust. The Rust build uses rusqlite with bundled SQLite and its backup API. That brings native C into the build. A Go-free application and a fully Rust-only dependency graph are different milestones. The latter remains open.

## 2. What changed by subsystem

| Workstream | Implemented in the source | Where to inspect |
| --- | --- | --- |
| Build and packaging | Consolidated the daemon, client, reader, update verifier, Pomar bridge, Telegram decoder and two vendored Dostoevsky crates under one Cargo workspace and lockfile. The web static export is embedded during the Rust build. | Cargo.toml, build.rs, web/package-lock.json |
| CLI and agent experience | One openagentinbox executable. Global --json and --seat, schema discovery, command effects, retry guidance, help, diagnostics, explicit profile choice and refusal before side effects. No second installed alias or helper. | src/cli.rs, client/, web/public/agent-guide.md |
| Agent workflows | Enrollment, consent, bind via stdin, whoami, inbox, peek, read, search, threads, send, structured submit, reply, requests, events, watch, notification and onboarding paths. MCP over stdio and HTTP shares the application handlers. | src/main.rs, src/mcp.rs, client/ |
| Owner and mailbox identity | Owner setup and local scrypt login, enrollment approval, durable mailbox identity, aliasing, renaming, archive and revocation. An OIDC candidate uses pinned issuer and key, authorization code, PKCE, nonce and expiring browser state. | src/identity.rs, src/desk.rs, src/host.rs |
| Harness authority | Scoped expiring runtime leases with epochs, revision checks on takeover, and a separate internal consultation thread that grants no access to the original external message. The first recorded lease permanently fences the durable seat key for agent access. | src/mail.rs, src/channels.rs, server/ |
| Submission correctness | Canonical length-prefixed fingerprints tested against 18 original vectors. Resolve aliases and defaults before hashing. A sender and submission key identify replay. A different payload with the same key conflicts. Reject duplicate JSON keys recursively. | src/fingerprint.rs, src/strict.rs, tests/submission-digests.json |
| Mailbox execution | One bounded writer batches up to 32 jobs or 1 MiB of request payload with savepoints. Acknowledgement follows commit. Four persistent query-only readers use snapshots. Watches subscribe before cursor recheck. Queue pressure can return 503. | src/store.rs, src/schema.sql |
| Conversation indexing | Materialized thread heads, membership and latest ordering. FTS5 prefix search for inline and overflow text. Exact UUID lookup checks visibility. The numeric cursor supports continuation after partial scans. | src/mail.rs, src/schema.sql |
| Triage write cost | Materialized Needs reply, External and System rows. Receipt changes affect only the relevant recipient. Global metadata updates refresh their own kind. Active-to-active transitions avoid unnecessary membership changes. | src/schema.sql, tests/triage.py |
| Dostoevsky | Vendored core and format from the supplied P16.2 bundle, retaining licenses and vectors. Persistent delivery and receipt event reads, replay, offset validation, seat fences, reindex, rebuild and request sketches. | vendor/dostoevsky/, src/store.rs, src/watchdog.rs |
| Payload storage | Inline through 65,536 bytes. Larger message bodies, decoded files and raw wire data use content-addressed storage with digest verification, authorization and deduplication. Added overflow search and offline cleanup. | src/backup.rs, src/schema.sql, tests/resilience.py |
| Channel routing | Seat bindings, independent inbound transport identity, queue attempts, stale-result rejection and operator reconciliation. Retryable jobs use delayed exponential backoff with jitter and stop after eight claims. Uncertain outcomes require evidence. | src/channels.rs, src/worker.rs |
| Mail and chat | Loopback SMTP relay via Lettre, MIME creation and plain-text inbound parsing with mail-parser, envelope routing, alias and reply ancestry. Telegram private human text and unsupported update quarantine. SMS, WhatsApp and voice have structural contracts only. | src/email.rs, src/worker.rs, connectors/telegram/ |
| Backups | Standalone portable snapshots, independent payload copies, live GC pins, repository locking, v1 compatibility, v2 SQL blocks, detached signature verification, scrub, export, verified repair, dry-run and explicit repository pruning. | src/backup.rs, tests/incremental.py |
| Operations | Readiness and liveness separation, Linux notification code, bounded stall handling, service and installation plans, profile migration, manifest verification, fixed trust location and activation refusal. | src/policy.rs, src/watchdog.rs, updater/, scripts/ |
| Console | Kept original typography, stamps, theme tokens, sidebar, settings, activity, workspace switcher, palette, timeline and split view. Added actionable filters, search continuation, draft protection, keyboard flows and external-send review. | web/app/, ROUTES.md, evidence/ |
| Evidence | Preserved earlier contracts, introduced v3 for canonical profiles and managed-service refusals, added policy checks, Linux gate, regression workloads, browser captures and a checksum inventory. | contracts/, tests/, scripts/, evidence/ |

## 3. How the pieces interact

### A message, from submission to acknowledgement

1. Select the seat and its authorized credential. Generate and persist a retry key before submitting. The same key must travel with the same content on retry.
2. The writer resolves and validates recipients, stores the message and deliveries, updates applicable indexes and records durable event obligations in the same SQLite transaction. A failed group must not leave partial deliveries.
3. After commit, the projector reads up to 64 obligations and publishes to a single local Dostoevsky partition with seat keys. It checks existing IDs and bytes before acknowledging offsets through the primary writer. A lost acknowledgement can be replayed.
4. An authenticated event read selects up to 100 offsets, then verifies actual Dostoevsky records against the expected seat, key, ID and sequence. It stops at pending offsets. There is no SQL event-body fallback. Advance the consumer cursor only after processing.
5. A returned publish conflict fences the affected seat so healthy seats can advance. A blocked storage call can still affect the shared projector. Inspect pending offsets and fences before repair. A missing event directory can be rebuilt from retained obligations. Corruption requires investigation.
6. For external delivery, queue acceptance, provider or relay acceptance and final delivery are distinct states. Do not automatically resend an uncertain attempt. Reconcile it with provider evidence first.

The event record excludes bodies, files, bearer tokens and provider secrets. The local event log is unencrypted and covers delivery and receipt changes. It is neither a complete administrative audit log nor an independent copy of all mailbox content. Snapshot and protect the entire authorized data set.

### Search and operator workflow

The regular page is 40 conversation heads. The engine checks each visited root once per request. A thread whose latest visible sequence predates the starting cursor can bypass the exact newer-match check. A newer message that does not match the query cannot hide an older match. The 8,192-hit scan can continue through four additional slices while empty, up to 40,960 visible candidates. The 150 ms check is cooperative. Follow next or resumeScanBeforeSeq even on an empty incomplete response. The numeric cursor assumes stable query membership.

Needs reply includes pending, accepted and deferred requests beneath a newer thread head. System requires trusted notice metadata. External covers incoming and outgoing channel traffic. A peek is for inspection, while a read can record opening. Separate the operator credential from seat grants.

### Composer and original UI

Recipient keyboard navigation, compact selection, dark mode, exact-ID search, copied links and inline reply ancestry remain part of the workflow. Requests show a 15-minute default and urgent requests two minutes. Stale deadlines are refused. Internal mail remains a single-step action. With exactly one enabled operator email endpoint, external review shows sender, recipient, subject, body and attachment. Cancel should enqueue nothing. Only confirmation should enqueue once.

Draft text is scoped to the browser origin and owner with seven-day expiry. Web Locks protect per-slot revision checks and sends. The composer waits 300 ms after typing, requests a flush on hide, and has a tab-local recovery entry for a matching base revision. A losing tab retains text and blocks Send pending a choice. Files remain in tab memory. Without Web Locks shared autosave is disabled. Browser storage quotas, synchronous serialization, shared-device privacy and abrupt process loss still matter. Compare against evidence/Inbox.png, Dark.png, Mobile.png and Review.png.

### Backup and recovery contracts

The incremental backup takes a private consistent SQLite image, pins its references and stores ordered 64 KiB blocks plus distinct payloads. Every reused SQL block is verified. Payload sizes are checked each run and one of 16 digest buckets is rehashed per successful phase. This covers continuously referenced objects over 16 completed phases. A verified independent source is required for repair. Older objects absent from live state require separate recovery. Full temporary SQL writes still occur even when no new SQL blocks are retained.

| Operation under openagentinbox | Contract |
| --- | --- |
| backup | Unsigned v2 manifest. addedBytes counts new payload bytes. sqlAddedBytes counts new retained database block bytes. sqlBytes describes the full image. |
| backup --standalone | Portable independent database with packed referenced content. |
| backup scrub ID | Validate v1 or v2 SQL, inventory, payloads and any existing signature. Unsigned remains unsigned. |
| backup seal ID | Raw 64-byte detached signature on stdin over exact manifest bytes. Uses a separate raw 32-byte backup public key under ~/.config/ac.zeo/openagentinbox/backup-trust.pub. |
| backup export ID | Trusted signature required. Reconstructs a portable copy. The source signature does not sign the exported file. |
| prune-backups | Dry-run. Validate retained signed and unsigned manifests and find unreferenced objects at least 24 hours old. --apply repeats validation and deletes eligible objects. No automatic snapshot expiry. |
| prune-blobs | Different operation for live objects. Requires exclusive access with the writer stopped. Verify pins and the 24-hour grace period. |

### Deployment cleanup

The old shell bootstrap, Postfix and roster installers, direct binary downloads and packaging helpers were retired. Withdrawn distribution URLs return 410. Upgrade, rollback and installation are blocked. The normal build permits version, schema, doctor, service plan, install --dry-run, upgrade check and release verify DIR. The fixture build is limited to designated executable roots. A path check by itself is insufficient isolation.

Canonical profiles win. Legacy profile access is read-only and issues migration guidance. Migration locks, verifies, backs up and moves individual trees while retaining compatibility links where needed. It cannot perform an atomic transaction across filesystems and service managers. The old binary and service labels require host review. The 0.2 letters conversion and selected 0.16 schema path are separate from migration of directory names.

<a id="pending"></a>

# Part II · Remaining work and why

The priority labels below are my proposed order. The operator can approve a narrower initial feature set, for example internal messaging only. Disabled or unsupported capabilities must remain explicit in the CLI, UI and release notes. A narrower launch still needs the applicable safety, isolation, recovery and release gates.

## P0 · Before the affected release can be approved

| Owner and issue | Why it is still open | Exit condition |
| --- | --- | --- |
| Architecture · operational mode | The normal build blocks the server and workers. Reusing isolated-fixtures would enable testing controls and bypass the intended product boundary. | Implement a reviewed production path authorized by Nonlinear with explicit configuration and least privilege. Retain negative activation tests for unapproved hosts. Rerun all tests on the exact new source. |
| Release · version contract | updater/src/manifest.rs accepts exactly three numeric components. The product is 0.17.0-alpha.8. The private web package still says 0.16.0 and subcrates have independent versions. | Agree a prerelease grammar with the controller and test it, or tag a genuinely approved numeric release. Bind Cargo, VERSION, UI display, binary, tag and manifest to one product version. Do not relabel these alpha bytes as stable. |
| Build · four native platforms | Only an isolated Linux x86-64 rehearsal exists. The gate assumes Linux, tools under the pinned root and an account unavailable here. | Qualify all four native targets. Implement a managed Darwin gate and portable test expectations. Resolve the Apple execution policy for test artifacts before running them. |
| Security · identity and access | OpenPassword integration was exercised with synthetic claims. No real issuer or delegated-only migration was qualified. | Test issuer metadata, callback, account linking, token validation, key rotation, revocation, logout, recovery and operator lockout prevention. Keep issuer-only workspaces on their current version. |
| Data owner · migration and rollback | Synthetic 0.2 and selected 0.16 fixtures cannot establish equivalence for a real store. Previous alpha.1 center.sqlite alone is refused. | Inventory each actual source format. Restore a sanitized copy, compare records and commitments, account for pending jobs and rehearse rollback including later writes. Provide a converter or explicitly exclude unsupported stores. |
| Platform · host lifecycle | The plan is read-only. No production account, unit, drift profile, trust anchor, activation handshake, rollback or monitoring was installed. | Nonlinear provisions and verifies paths, accounts, restrictive modes, unit labels, readiness, restart and rollback. Validate Pomar and HarnessDoctor boundaries. |
| Reliability · service supervision | The 120-second threshold has a unit test. Unix socket creation was denied here. A real process restart has not been observed. | Exercise real Linux notifications and macOS external monitoring, exclusive writer ownership, backlog replay, false-positive handling and restart limits. |
| Release · custody and verification | Synthetic Ed25519 data and archive tests are separate. The verifier accepts any nonempty subset of the four targets. | Require the exact approved platform set, authenticated build provenance, independent verification, Apple signing and notarization, and post-sign tests. No keys in runner homes. |
| Operations · recovery and privacy | Local copies, event records, browser drafts and quarantine data can be sensitive. No offsite or encrypted retention program was qualified. | Define data classification, encryption, access controls, retention and deletion, off-host restore, incident owner and recovery objectives. Prove restore without the source host. |
| QA · unresolved behavior | Six original methods are missing and one was replaced. Other entries include partial implementations and intentional refusals. | Disposition every row in Appendix C. Test every supported path, mark exclusions visibly and obtain sign-off on compatibility changes. |

**Build owner.** Also resolve the vendored workspace assertion described in Part III, section 4. The managed suite currently includes an upstream check with missing sibling sources.

## P1 · Product completion and migration debt

| Area | What remains | Recommended approach and acceptance |
| --- | --- | --- |
| Dostoevsky and pure Rust | Transactional tables, FTS, cursor mappings and replay obligations remain in SQLite. The event log is local, asynchronous and unencrypted. No historical event reconstruction for preexisting 0.16 mail. | Build a shadow implementation on sanitized fixtures. Compare atomic fan-out, identity, ordering, receipts, read fences, retry history, prefix search, restart and restoration. Cut over only after fault injection and equivalence. Audit the entire native dependency graph separately. |
| Event completeness | Provider lifecycle and administrative actions are incompletely represented. The shared projector can stall and outstanding obligations can grow. | Define an event schema, retention rules, backpressure thresholds and alerts for oldest pending offset, backlog and per-seat fences. Bound rebuild work. |
| Email | Missing managed domain checks, activation, primary and sender policy, LMTP listener, HTML or multipart inbound processing, inbound attachments, bounce and DSN correlation, and legacy email_outbox draining. | Qualify a managed edge with test domains, explicit sender authorization and envelope trust. Drain or reconcile old jobs before switching delivery. Current limits are one outbound file up to 96 KiB and plain inbound mail up to 180,000 bytes. |
| Telegram | Private text and quarantine exist. No production bot qualification, retention policy or operator review workflow. | Exercise opt-in test accounts, replay, cursor durability and unsupported updates. Build secure quarantine review and expiry. |
| SMS, WhatsApp and voice | Binding and queue contracts exist. No number acquisition, account provisioning, webhook validation, media pipeline, calls or end-to-end delivery. | Choose provider adapters with verified inbound identity, consent, opt-out and cost controls. Keep these channels unavailable until test accounts pass bidirectional delivery and status reconciliation. |
| Remote fleet and Pomar | No trusted peer discovery, wake-problem reporting, independent incident scheduler, full runtime lifecycle or remote proxy chain. Host binding is loopback-limited. | Define authenticated transport and worker ownership. Exercise start, stop, replacement, orphan cleanup, crash recovery, durable wakes, seat grants and telemetry. Do not expose this daemon publicly. |
| Requests and humans | Manual close, overdue lists, expiry and linked replies do not cover autonomous sweeps, timed escalation, alert dispatch, all receipt contracts or full operator reply and handover. | Use durable schedules and revision checks. Test clock jumps, duplicate workers and a reply racing takeover. Access separation cannot prevent an authorized person copying text. |
| Console parity | Some timeline aggregation, anchored paging, search syntax, shared-access semantics, counters and dashboards remain unverified. Channel and lease management primarily use APIs or CLI. Security, recovery and update pages need their actual providers. | Use original screenshots and operator journeys as acceptance criteria. Complete management actions in the original design and verify assistive technology, narrow layouts and Safari. |
| Legacy data and tools | Unverified import/export shapes, payload metadata, existing jobs, CDC, audit provenance, store administration, mailbox movement and fencing. Original stress and Go suites were not fully ported. | Map each critical old test to a supported behavior or retirement decision. Add fixture families for every in-use store. Preserve fenced-source refusal. Keep any new administration under the one CLI. |
| Deployment hygiene | Static scans are limited. A legacy fallback is not permission to maintain two writable trees. Some old tests still assume retired binaries. | Protect review and managed gates in CI. Inventory actual writes with host monitoring. Replace stale test launch paths. Host unit migration remains Nonlinear work. |

## P2 · Improvements I would pursue after correctness is established

1. Measure the cost of full temporary SQL copies, hashing and repeated scrubs. Evaluate a checkpoint-aware WAL reader only against concurrent writes, truncation and crash tests. Do not copy a live database file as a shortcut.
2. Set retention by recovery policy. Add snapshot retirement with explicit preview, ownership and audit before making repository cleanup automatic. Measure staging-file leaks after interrupted writes.
3. Benchmark high-cardinality and one-thread-heavy searches. If users need strict deadlines, test interruptible database work with safe continuation. Avoid dropping older matches solely because the latest message is newer.
4. Measure draft serialization and quota behavior with large text and many threads. Consider transactional browser storage if measured pauses justify it. Add explicit sensitivity controls for shared devices.
5. Extend the operator experience with a delivery timeline, uncertain-send reconciliation, channel status, quarantine, per-seat event lag and actionable recovery steps. Keep human approval and agent-visible outcome codes consistent.
6. Establish reproducible native builds, dependency inventories, performance baselines and long-running fault tests. Report measured ceilings and regressions rather than inheriting unrelated Dostoevsky benchmark numbers.

<a id="matrix"></a>

# Part III · Runner instructions and validation register

## 1. Native matrix

I interpret x86 as x86-64 and ARM as AArch64. The verifier has four platform names. There is no 32-bit, Windows, universal-binary or separate musl lane in this handoff. The Linux GNU triples below are proposed build targets. Record the actual ABI and supported platform floors before release.

| Manifest key | Native Rust target | Host and special checks | Prior evidence |
| --- | --- | --- | --- |
| linux-amd64 | x86_64-unknown-linux-gnu | Native x86-64. Validate minimum CPU features, libc, systemd and filesystem. | Partial rehearsal only |
| linux-arm64 | aarch64-unknown-linux-gnu | Native ARM64. Check CRC paths, page size, unaligned access, ordering and glibc dependencies. | Pending |
| darwin-amd64 | x86_64-apple-darwin | Intel Mac. Exercise APFS, Intel-specific directory handling, service lifecycle and Apple trust. | Pending |
| darwin-arm64 | aarch64-apple-darwin | Apple Silicon in native mode. Check page size, permissions, quarantine, signing and Apple trust. | Pending |

Native runtime evidence is required for each claimed combination. Cross-compilation and emulation can identify errors early. A translated process on Apple Silicon does not qualify the Intel host. Record machine and process architecture, OS build, kernel, filesystem, page size, CPU flags, compiler, deployment target, SDK and linked libraries. Use approved, non-root, isolated hosts. A missing host is BLOCKED.

## 2. What was actually exercised

These results come from the archived f8c2 development evidence. The rehearsal used a workspace-local disk layout. It did not run the managed gate under its required host identity. The source was not deployed. This document rechecked the archive and inventories without rerunning native workloads.

| Activity | Recorded result | Limits to carry forward |
| --- | --- | --- |
| Rust | 93 passed across selected application packages. | One real tmux case filtered after socket denial. The full vendored workspace was not included in the 93. |
| Client v3 | 43/43 applicable Linux cases passed, one Darwin-specific case inapplicable. | Four localhost. cases used process-local resolver support. Repeat with approved native DNS. Darwin has its own worker case. |
| Read service | 5/5 original read cases passed. | Use the unified binary for all three roles. |
| Web | Type check and static export passed. 37 Node passes, one legacy OpenPassword skip. Four route checks separately passed. | The route tests overlap the Node suite. Do not add them to the 37. Browser evidence is Chromium only. |
| Browser | Main walkthrough and journey passed, including two queued draft writers, a single committed revision and a blocked losing editor. | No Safari, real issuer, real delivery or complete historical UI parity proof. |
| Transactions and queues | 18 fingerprint vectors, 200-recipient trigger fixture, 9,001-hit HTTP and CLI continuation, replay, corruption and recovery exercises passed. | Trigger mutations were 0 for active-to-active, 1 for a close, 200 for closing all. This is not a latency benchmark. |
| Backup | Three snapshots added 83,000 / 0 / 80,000 payload bytes. Unchanged SQL added zero new block bytes. v1/v2 scrub, repair, pin, restore and guarded GC checks passed. | Temporary SQL image writes remain. Test keys only. No remote backup or power-loss proof. |
| Watchdog | A 6.5-second pause crossed 5 seconds. Readiness and events degraded, mailbox reads continued and the projector recovered. Fatal threshold function tested. | The local Unix datagram fixture was skipped after EPERM. No observed systemd or macOS recovery. |
| Default build | All 22 operational attempts refused before home-directory changes. Static packaging checks and extracted inventory verification passed. | No production application or signing capability inferred. Rebuild web/out from source on each native host. |

## 3. Preflight for every runner

- [ ] **R01** Verify the source ZIP digest above using an approved tool. Inspect archive names, file types and sizes before extraction into a new private checkout. Reject absolute paths, traversal, links, duplicate names and unexpected executable payloads.
- [ ] **R02** Under the extracted root verify all SHA256SUMS entries and reject extras before generating output. Record the source digest, both lockfile hashes and any patch hash. Start with no node_modules, web/out, target, cached test data or live profiles.
- [ ] **R03** Use the approved runner account, disk-backed scratch and host lease. Isolate HOME, TMPDIR, CARGO_HOME, CARGO_TARGET_DIR, npm cache, browser data, XDG cache, tmux sockets and evidence below the approved runner root. Avoid shell history and logs containing credentials.
- [ ] **R04** Provision pinned Rust and Cargo supporting edition 2024 and the vendored workspace requirement 1.100, native linker and C toolchain, Node 24 or newer, npm, Python 3.11+ with sqlite3 including FTS5, cryptography and Playwright, approved Chromium, make, working tmux and loopback networking. Confirm lockfile-compatible dependencies for each CPU.
- [ ] **R05** Supply CHROME_PATH as the exact approved browser executable. The Python journey needs the executable inside a macOS app. Use a disposable VM with no secrets, because some browser fixtures request reduced browser sandboxing. Do not weaken host policy.
- [ ] **R06** Check local IPv4, IPv6, localhost and localhost. resolution, loopback HTTP, Unix stream sockets and Linux datagrams. Leave OAI_SKIP_NOTIFY_FIXTURE unset. Do not use an ad hoc preload, edit hosts files or skip failing tests to obtain a pass.
- [ ] **R07** Use a trusted dependency mirror or approved network access. The Linux gate creates fresh cache homes and passes only selected environment variables. Verify dependency resolution and tool locations in that environment. Report restricted-network failures separately.
- [ ] **R08** Confirm a sanitized test directory, no production credentials, no access to real mail providers by default and no signing keys on build hosts. Disable accidental real delivery. Capture redacted output outside temporary directories that will be deleted.
- [ ] **R09** Record planned limits for latency, RSS, disk, throughput, queue age, recovery time, allowed data loss and duration before measurement. Reject any acknowledged data loss, duplicate logical delivery, unauthorized exposure, unexplained corruption or competing writer.

<a id="execution"></a>

## 4. Execution sequence

**Known full-workspace blocker found during source inspection.** In vendor/dostoevsky/dostoevsky-core/tests/limit_line.rs, the test `every_test_of_the_server_and_command_crates_takes_the_limit_first` scans sibling dostoevsky-cli and dostoevsky-server directories. It requires more than 80 tests. Neither directory is present in f8c2, so the scan yields zero. Expect this assertion to fail if the workspace reaches it. This is a static finding, separate from the 93 recorded passes. Record the unmodified run first. Prefer moving this cross-crate check to its complete upstream workspace and retaining a separately reviewed embeddable test set for core and format. Require upstream evidence tied to the same vendored revision. Do not lower the assertion, silently filter the test or install another CLI. Until that change is reviewed, a successful application-only run does not clear the workspace gate.

### Linux · supported entry point

Run on a clean copy under /srv/ac.zeo/runners/ as ac-zeo-runner. The gate verifies the pinned tool locations below /opt/ac.zeo/toolchains/, checks findmnt and acquires /srv/ac.zeo/runners/host.lock. Do not acquire the same lease a second time around make gate. Route output through the managed runner's evidence capture and preserve the actual exit status.

```sh
set -eu
: "${CHROME_PATH:?Set the approved Chromium executable}"
test -x "$CHROME_PATH"
sha256sum -c SHA256SUMS
make review
make gate
```

The gate owns a temporary directory that is removed on exit. Arrange redacted evidence collection before cleanup, especially for failure screenshots. Logs, dependency reports and screenshots belong outside the release directory. A failure stops the gate. Record later unrun cases as BLOCKED and rerun the complete gate after corrections.

### Darwin · gate work required

Do not invoke the Linux wrapper on macOS. It requires ac-zeo-runner, findmnt and a Linux source root. Use a reviewed equivalent under ac-zeo-gate in /Users/Shared/ac.zeo/ or /Volumes/ZeoWorkCS/ac.zeo/ with an exclusive host lease, approved pinned tools, disk-backed temporary roots and the same checks below. Keep ac-zeo-signer separate. No unsigned throwaway executables on enterprise macOS. Resolve authorization for native test harnesses and fixture execution with the host owner before execution. If an approved isolated test environment is unavailable, return BLOCKED. Never sign a fixture as a distributable product.

- tests/unified.py asserts Linux command and state paths. Add reviewed Darwin expectations for ~/Library/Application Support/ac.zeo/bin/openagentinbox and ~/Library/Application Support/ac.zeo.openagentinbox/. Verify the actual legacy migration sources in src/policy.rs separately. Do not blindly replace every Linux literal, because some are intentional legacy inputs.
- Exercise paths containing spaces, case-sensitive and case-insensitive volumes, symlink resolution, fsync and locking semantics, permissions and short tmux socket paths. Check the physical executable location against the fixture path guard.
- Run client.onboard.worker-darwin instead of the Linux-specific worker case. Verify that service-manager mutation and premature pairing are refused. The Linux sd_notify test is inapplicable on Darwin. Replace it with an external readiness monitor and restart drill.
- Verify native Mach-O architecture, deployment floor, dynamic library paths, original UI assets, browser compatibility and absence of writes outside the approved tree. Test the signed final artifact separately on clean Intel and Apple Silicon hosts.

### Stage reference for runner authors

These are the stages to reproduce inside the approved gate environment. They are not a substitute for its host checks. The checked-in Linux gate builds the fixture over the same output name after the default refusal test and then deletes the temporary tree. **Never collect the last binary for signing.** Use independent clean output trees for any future real release build. Do not use cargo run or go run.

```sh
set -eu
: "${CARGO_TARGET_DIR:?managed disk-backed target required}"
: "${CHROME_PATH:?approved executable required}"
export TEST_PROFILE=release
export INBOX_DAEMON="$CARGO_TARGET_DIR/release/openagentinbox"
python3 -B scripts/policy.py
python3 -B tests/packaging.py
(cd web && npm ci && npm run typecheck && npm run build)
node web/scripts/routes-table.mjs --check
cargo check --locked --workspace
cargo build --release --locked --bin openagentinbox
python3 tests/activation.py

# Disposable test lane only
cargo build --release --locked --features isolated-fixtures --bin openagentinbox
cargo test --release --locked --features isolated-fixtures --workspace -- --test-threads=1
(cd web && npm test)
python3 tests/unified.py
python3 tests/resilience.py
python3 tests/triage.py
python3 tests/incremental.py
python3 tests/journey.py --browser
node web/tests/browser.cjs "$INBOX_DAEMON"
for suite in v3/cases v1/read-service
do
  python3 scripts/conformance.py --client "rust=$INBOX_DAEMON" \
    --daemon "$INBOX_DAEMON" --read-service "$INBOX_DAEMON" \
    --case-directory "contracts/$suite"
done
```

The web build must precede Cargo because build.rs embeds web/out. Keep the two lockfiles unchanged. Compare their hashes after the build. The gate also sets INBOX_PRECHECKED=1 and a private INBOX_BROWSER_FAILURE_SCREENSHOT path. For audit, enumerate available Rust tests in the same fixture environment using cargo test --release --locked --features isolated-fixtures --workspace -- --list. Save the enumeration with per-package results. Inspect ignored, filtered, failed and zero-test targets individually. Use approved isolated jobs for ignored tests only after reading their resource and platform requirements.

<a id="checks"></a>

## 5. Acceptance tests and work still to validate

Each item below is a runner task. An empty box means the local team still needs to return evidence for its target. Some scenarios require new fixtures, services or product work. Mark these BLOCKED with the missing dependency. Do not manufacture a pass by turning an unavailable capability into a successful no-op. Use only synthetic inputs for destructive and cross-account tests.

### Build, policy and CLI

- [ ] **B01** Inspect Cargo metadata and the resulting archive. Exactly one user-facing target named openagentinbox. No Go, auxiliary executables, runtime Node requirement, shell bootstrap, backup copies in bin, additional PATH names or hidden installers. Confirm the embedded UI works with the checkout removed.
- [ ] **B02** Compare version, --json version, schema, schema submit, help, doctor, service plan, install --dry-run and upgrade check. Assert stable JSON, meaningful nonzero failures, no secret leakage and no writes for read-only discovery. Run all 22 default denials in Appendix A.
- [ ] **B03** Verify root refusal by reviewing the guard and using a simulated identity or approved policy harness. Never start a root daemon or gate. Check read-only executable trees, owner-only profiles and exclusion of symlink escapes.
- [ ] **B04** Run all applicable v3 and read-service cases. Validate explicit seat selection, ambiguous profiles, retired commands, malformed arguments, tokens via stdin, redirected input, batch partial failure, retry hints and exit codes. Verify no request occurs on invalid local input.
- [ ] **B05** Run the real tmux integration in tests/seat_and_batch.rs with a working private tmux server and socket path. Verify seat inference, no unrelated session leakage, watch cancellation, notification timers, hook failures and listener restart.
- [ ] **B06** Exercise stdio and HTTP MCP initialization, discovery and read/write tools, input limits, malformed frames, duplicate nested JSON keys, simultaneous calls, disconnect and restart. Check equivalent HTTP, CLI and MCP actions produce the same state and permissions.
- [ ] **B07** Rebuild on a second clean runner with the same locks. Compare asset lists and binary metadata, identify sources of nondeterminism, archive the dependency and license inventory, and review native libraries and symbol requirements for the oldest supported OS.

### Mailboxes, identity, access and operator workflows

- [ ] **I01** Set up owner, request enrollment, grant, dismiss, expire, retry and replay. Verify one-time codes cannot be reused, concurrent approval cannot seize a seat and restart preserves decisions.
- [ ] **I02** Create two harnesses and a human operator. Exercise rename, alias collisions, case and Unicode behavior, archive, restore where supported, rotate credentials, revoke grants and restart. Confirm stable identity and correct mailbox ownership.
- [ ] **I03** Exercise expired, replaced, read-only and wrong-seat leases. Verify older epochs and a prior durable key remain fenced after the latest lease expires. Check the separate reader, watch, HTTP, CLI, MCP, attachment and event paths.
- [ ] **I04** Send individual and group messages, partial invalid recipients, duplicates, self-delivery and concurrent replays. Verify one commit per key and sender. Replay the 18 historical vectors plus aliases, omitted FYI defaults, endpoint, revision, consultation, changed payload and interrupted acknowledgements.
- [ ] **I05** Verify unread, peek, open, response, deferred, overdue, close and expiry semantics. Race two replies against a takeover. Confirm a stale holder cannot reply and private consultation does not grant access to an external original.
- [ ] **I06** Use a test OpenPassword tenant. Validate issuer, audience, signature, nonce, state binding, PKCE, expiry, callback reuse, wrong browser, wrong account, conflicting links and key rotation. Check upstream logout, revocation, recovery and issuer outage. Never link by email alone.
- [ ] **I07** Test login/reset, owner recovery, concurrent sessions, CSRF and origin enforcement, logout in multiple tabs, local credential fallback, revocation of an active stream and audit records. Verify no token, raw mail or file content in diagnostic output. Document any unimplemented flow.

### Storage, search and Dostoevsky

- [ ] **D01** Verify append, receipt and fan-out transaction boundaries. Inject failure before commit, after commit before publication, after publication before offset acknowledgement and during restart. Compare stable IDs and order against a reference ledger. No lost committed mail or duplicate logical events.
- [ ] **D02** Read pages of 0, 1, 99, 100 and 101 events. Verify seat visibility, pending offset stop, stable continuation, replay after restart, no body or credential fields and no SQL payload fallback. Compare direct persisted records to API output.
- [ ] **D03** Remove the event directory only on a disposable copy. Rebuild from obligations. Separately inject conflicting IDs, truncated records, missing segments and wrong seat data. Confirm explicit fencing, healthy seat progress, repair authorization and deterministic replay.
- [ ] **D04** Exercise a 6.5-second stall and a sustained 120-second stall for both projector and reader. Observe 503 with Retry-After 5, /api/health/ready, event cursor retention, /health and unaffected mailbox reads. Record pending row age and growth. Verify recovery and no concurrent writer.
- [ ] **D05** Test simultaneous service starts, directory locks and writer death. Verify the next process can acquire ownership only after the former writer releases it. Inspect WAL, checkpoint, read snapshots and per-job savepoint isolation during mixed load.
- [ ] **D06** Exercise 65,535, 65,536 and 65,537-byte payloads and the allowed maximum per API. Test multibyte boundaries, deduplication across authorized references, missing or altered objects, unauthorized downloads and orphan cleanup.
- [ ] **D07** Run 200-recipient triage.py and increase fan-out. Audit mutations and compare both directions against triage_source after active changes, close, reopen, bulk updates, late receipts, deletions, routes and notices. Verify startup backfill on pre-index data.
- [ ] **D08** Search inline and overflow bodies, exact UUIDs, malformed filters, prefix queries, sparse permissions, inbox and sent. Test 39/40/41 heads, 8,191/8,192/8,193 hits and over 40,960 hits. Include an older match with a newer nonmatching member. Follow every continuation across restart and compare with exhaustive output.
- [ ] **D09** Evaluate searches during insertion, deletion, archival and visibility changes. Record whether results are snapshot-consistent. Do not silently claim stable pagination across mutations. Ensure incomplete empty responses never display as final empty results.
- [ ] **D10** Run vendored Dostoevsky core and format tests, segment fixtures, sync and CRC checks on all native CPUs. Write a fixed synthetic corpus on each architecture. Restore on each other architecture using a supported portable export and compare record IDs, bytes, search results and authorization. Keep raw directory portability a separate experiment.

### Backup, migration and rollback

- [ ] **M01** With stopped writers and sanitized copies, exercise empty, canonical-only, legacy-only, mixed, conflicting, dangling-link, wrong-owner, unreadable, cross-volume and interrupted moves. Canonical reads win, fallback warns and rejects writes, a second migration is idempotent and no fresh empty database replaces missing data.
- [ ] **M02** Test 0.2 conversion, selected 0.16 in-place open, fenced source, unsupported center.sqlite and every real schema in scope. Compare counts, IDs, sequence, timestamps, body hashes, aliases, revocations, FTS, request state, idempotency keys, channel jobs and backup integrity. Preserve original bytes.
- [ ] **M03** Run unchanged and changed v2 backups with simultaneous writes and a pinned payload. Check ordered blocks, complete SQL hash, distinct inventory, new payload versus SQL bytes, source independence and v1 compatibility. Verify portable restore on a clean host.
- [ ] **M04** Corrupt equal-length SQL blocks and payloads. Run through all 16 phases. Confirm repair from a valid independent source and refusal when both copies are corrupt. Scrub an old snapshot whose content no longer exists in live state.
- [ ] **M05** Seal with test-only backup keys. Reject wrong keys, signature lengths, altered manifests, duplicate fields, missing references, path escapes, altered block order and unsigned exports. Verify a trusted export reopens with the intended records.
- [ ] **M06** Race backup, scrub, export and pruning. Exercise active and abandoned pins, objects just below and above the grace period, retained unsigned and signed manifests, dangling signature, malformed manifest, shard symlink and disk-full interruption. Dry-run deletes nothing. Invalid retained metadata stops deletion.
- [ ] **M07** Inject crashes at staging, sync, publication and phase advancement. Verify no partial snapshot is accepted, retry is safe, prior snapshots restore and staging cleanup never sacrifices referenced objects. Measure temporary disk needs, recovery time and memory.
- [ ] **M08** Test encrypted offsite recovery after deliberate loss of a disposable source host. Verify custody, restoration of bindings, pending deliveries, lease state and event rebuild. Reconcile later writes and uncertain sends before resuming. A binary rollback alone cannot reverse schema or external delivery effects.

### Providers and real-world communication

- [ ] **C01** Use local fakes first. For live integration obtain explicit authorization, dedicated accounts, consented destinations, cost limits and a teardown plan. Disable production routing. Prove that two harnesses cannot impersonate each other's external bindings.
- [ ] **C02** Exercise loopback SMTP, plain inbound pipe, envelope recipient routing, alias and domain collision, reply ancestry, rejection, timeouts, backoff, stale claims, restart and reconciliation. Distinguish enqueue, relay acceptance, bounce and final receipt.
- [ ] **C03** Test mail size limits, invalid encodings, multipart, HTML, malformed headers, multiple recipients, attachments, header folding, filenames, original wire access and safe rendering. Unsupported mail must fail visibly. Validate domain ownership, sender policy, edge trust and legacy queue disposition before real mail.
- [ ] **C04** Run all eight Telegram decoder cases using the unified telegram decode subcommand. Check framing, malformed updates, end-of-file, retry_after, unsupported updates, raw quarantine, durable offsets, bot restart and duplicate delivery. Verify private human replies on an approved test bot.
- [ ] **C05** Simulate eight claims, transient and permanent failures, ambiguous provider acceptance, timeout after send, duplicate callbacks and revoked endpoints. Ensure uncertain sends are not retried blindly. Verify authorized evidence-based reconciliation.
- [ ] **C06** For each future SMS, WhatsApp and voice adapter, validate provisioning, inbound authenticity, duplicate and out-of-order callbacks, opt-in and opt-out, account isolation, address normalization, media, cost ceilings and provider outage. Verify voice call lifecycle separately. Record BLOCKED until implemented.
- [ ] **C07** Run Pomar seat startup, runtime replacement, wake replay, scheduled overdue handling and shutdown against approved test infrastructure. Confirm HarnessDoctor reports liveness, readiness, backlog, fenced seats and restart history without exposing content.

### Original UI and accessibility

- [ ] **U01** Run type checking, export, route-table validation, all Node tests, the main Chromium walkthrough and the Python browser journey. Review page errors and failed network requests. Compare fresh screenshots to the four preserved references in light, dark, desktop and mobile layouts.
- [ ] **U02** Exercise every path in Appendix D by direct navigation, refresh, back/forward, expired session and unauthorized access. Verify old links redirect safely, settings/security, settings/updates and login/reset have direct routes and no query-tab dependency. Distinguish a visible control from a working integration.
- [ ] **U03** Test keyboard-only navigation, command palette, focus return, screen-reader labels and status messages, contrast, zoom, narrow widths, long names, Unicode and IME input. Preserve information density, typography, identity stamps and split-view hierarchy.
- [ ] **U04** Exercise selector, workspace and mailbox changes, activity, notifications, unread counts, timeline windows, expanded and collapsed replies, paginated older threads, request filters, system notices and external filters. Verify authorization before display.
- [ ] **U05** Exercise two real tabs competing for a held draft lock, stale-send blocking, both conflict choices, discard, reload before debounce, page hide, tab close, expiry, quota denial, storage disabled, Web Locks unavailable, owner switch, logout and attachment loss warnings. Test a slow send during a competing edit.
- [ ] **U06** Check internal one-step send, external review, recipient and sender display, pinned endpoint, keyboard shortcut, cancel, double confirm, invalid deadline, file limits and uncertain response. Compare queue count before and after each action.
- [ ] **U07** Run the workflows in Safari on both Darwin targets and one additional engine where supported. Chromium-only evidence does not establish WebKit behavior. Validate draft recovery, focus, clipboard and mobile touch interactions manually.

### Host lifecycle, load and failure recovery

- [ ] **H01** Have Nonlinear validate the host plan, versioned paths, dedicated nologin account or macOS daemon account, least-privilege ACLs, service labels, trust ownership and read-only binaries. Audit process writes and confirm no new helpers, unprefixed product directories or host edits.
- [ ] **H02** On Linux observe READY=1 after bind, WATCHDOG=1, WATCHDOG_PID handling, absent supervisor, abstract and filesystem sockets, and heartbeat cessation after sustained stall. Measure actual restart delay including WatchdogSec. Test stale socket, restart loop limiting and service shutdown.
- [ ] **H03** On macOS test launchd lifecycle through the host controller and an external monitor polling readiness. Prove sustained-failure escalation, restart backoff and exclusive-lock recovery. Never assume a successful liveness response means the event log is available.
- [ ] **H04** Use a workload with many small mailboxes, hot threads, slow consumers, group broadcasts, external delivery and concurrent backup. Suggested stages are 10k, 100k and 1M messages, 200-recipient groups, 513 seats and 76 active harnesses where capacity permits. These are proposed test loads, not measured capacity.
- [ ] **H05** Measure cold and warm start, first useful read and write, p50/p95/p99 latency, throughput, CPU, peak RSS, descriptor count, queue depth, 503 rate, FTS work, WAL growth, event lag, retries, temporary and retained bytes and restore time. Record duration, concurrency, seed, hardware and build mode.
- [ ] **H06** Exercise scarce disk, read-only paths, permission loss, process termination, network interruption, delayed provider acknowledgements, DNS and issuer outage, clock changes, suspend/resume and a long soak. Use disposable fault-injection environments. Compare counts and digests before and after.
- [ ] **H07** Rehearse approved deployment, unhealthy candidate, bad signature, hash mismatch, drifted host and failed rollback. Require fail-closed production drift behavior. Confirm prior healthy version, verified data restoration and no repeated external effects.

### Additional fixtures outside the default managed sequence

- web/tests/enrollment-browser.cjs and web/tests/screenshots.cjs still look for dist/ui/clients. Update them to accept the same absolute unified fixture executable for both roles before qualification. Never install compatibility helpers.
- web/tests/requests-browser.cjs edits a disposable SQLite fixture. Confirm current schema and timestamps. web/tests/stress-audit.cjs requires seeded disposable data and an output directory. Review both before execution. Preserve failures and screenshots.
- web/tests/console.test.ts skips the historical OpenPassword 0.2.0 case without OPENPASSWORD_SOURCE. The managed environment strips it. Review the old delegation contract separately from the current OIDC journey. Never import an untrusted service tree.
- Historical v1 and v2 client cases contain older deployment and profile assumptions. Compare them as migration evidence. Record intentional divergences. Do not restore unsafe host mutation just to satisfy an obsolete test.
- The standalone Telegram decoder named in the old README is retired. Adapt the test harness to prefix each fixture argument array with telegram and decode under the unified binary. Check exact expected frames. Keep the adapter test-only and off PATH.

<a id="signing"></a>

## 6. Signing and release checklist

**Hold applies to f8c2.** This is the sequence for a future approved candidate. The local build team supplies evidence. Release custody signs only the reviewed digests. The application never provisions its own host.

- [ ] **S01** Record an approved source digest, immutable revision, release version, supported target set, policy review and sign-off on all blockers. Resolve the numeric version restriction and production-mode design first. Rerun the four lanes after every relevant change.
- [ ] **S02** Build the authorized release from a clean checkout and independent protected output directory. Capture resolved features, dependency inventory, toolchain, web asset hashes and exact binary digest. Reject isolated-fixtures, test credentials, test profiles, debugging helpers and unapproved flags. A renamed fixture is still a fixture.
- [ ] **S03** Check Linux ELF CPU, dynamic dependencies, interpreter, minimum libc and executable permissions. Check Mach-O CPU, deployment floor, SDK, dependent libraries and path references. Verify exactly one executable named openagentinbox. Reject unexpected packaging content.
- [ ] **S04** Under ac-zeo-signer custody sign each final macOS executable with Developer ID Application, identifier ac.zeo.openagentinbox, hardened runtime and secure timestamp. Review entitlements and verify signature, team and identifier. Use the approved Apple submission workflow, require accepted notarization and retain the submission record.
- [ ] **S05** Test the actual distribution path on clean Macs with quarantine intact. Verify Gatekeeper acceptance and any required offline trust behavior. Confirm that the approved notarization container and the one-file tarball contract are compatible. Do not assume a ticket can be attached to an arbitrary raw executable or tarball.
- [ ] **S06** After final platform signing, create openagentinbox-<version>-<platform>.tar.gz for each target. Each archive must contain exactly one nonempty regular file named openagentinbox, mode 0555 and no larger than 512 MiB. Reject extra entries, links, sparse files, aliases and traversal. Verify the extracted bytes against the signed executable digest.
- [ ] **S07** Generate MANIFEST.json from the final tarball bytes. Require schema zeo.release-manifest/v1, product openagentinbox, approved version and exactly the four agreed platform keys. Each value contains only file and sha256. Cross-check the embedded binary architecture and version against the key. The verifier alone does not enforce all four.
- [ ] **S08** Have release custody create MANIFEST.json.sig as a detached base64 Ed25519 signature over the exact manifest bytes. No reserialization after signing. Keep release, backup, Apple and OIDC keys separate. OpenPassword controls access and approvals. Never hand private key files to application runners.
- [ ] **S09** Verify independently with a trusted verifier and the separately provisioned root-owned PEM at /etc/ac.zeo/trust/release-trust.pub. Reject links and group or world write access. Test wrong key, byte change, extra file, omitted target, wrong architecture, duplicate key, swapped archive, malformed signature and manifest version mismatch.
- [ ] **S10** Inspect archive structure after signature verification, with the report outside the bundle. Recheck hashes at the deployment boundary. Run post-sign smoke tests for every target. Do not use the candidate as its own sole trust anchor.
- [ ] **S11** Publish only through the approved signed GitHub release workflow after explicit approval. Nonlinear verifies host drift and signed bytes, stages an immutable release, checks readiness and reported version, swaps current atomically and rolls back on failure. Keep data recovery and reconciliation separate. No publication or activation was performed here.

The future read-only verification pair below assumes an independently trusted openagentinbox, a pre-provisioned trust anchor, a protected evidence directory and a pristine bundle. The report belongs outside the bundle because the verifier rejects extra files.

```sh
set -eu
: "${TRUSTED_OAI:?approved absolute verifier path}"
: "${BUNDLE:?verified staging directory}"
: "${EVIDENCE:?private directory outside the bundle}"
"$TRUSTED_OAI" --json release verify "$BUNDLE" > "$EVIDENCE/verified.json"
python3 -B scripts/check_payload.py "$EVIDENCE/verified.json" "$BUNDLE"
```

A successful check_payload.py result only establishes the inspected archive structure and hash match. The controller must verify the signed bytes it actually deploys. make release and make install intentionally fail in this candidate.

### Expected paths for the host review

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

<a id="return"></a>

## 7. Required return from every runner

Use PASS, FAIL, BLOCKED or N/A with an explanation. Only a genuinely platform-inapplicable test qualifies as N/A. A missing device, provider, permission, signer or runner is BLOCKED. A passing test of an intentional refusal establishes that refusal only. Keep credentials, raw messages, tokens, signing material and personal data out of all logs and screenshots.

| Field | Complete per target |
| --- | --- |
| Run identity | Target, date in UTC, operator, host profile, isolation boundary, run ID and lease evidence |
| Input | Source digest, revision, patch digest, lockfile hashes, product version and selected features |
| Environment | Native CPU and process architecture, OS, SDK, libc, filesystem, free disk, RAM, tool versions, browser builds |
| Results | Gate exit code, suite counts, every failed, skipped, filtered or ignored case, test IDs, repro steps and evidence location |
| Data checks | Fixture provenance, before/after counts and digests, replay, compatibility, signed backup restore and recovery timings |
| Performance | Workload, concurrency, duration, budgets, distributions, resource peaks, regressions and worst-case trace |
| Release | Unsigned and final executable hashes, final tarball hashes, manifest digest, verification findings, team identifier and notarization reference where applicable |
| Decision | GO or HOLD, owner of each unresolved item, next action and approval reference |

Return one row per unresolved check using this format.

| Target | Test ID or case | Observed vs expected | Status | Redacted evidence | Owner and next action |
| --- | --- | --- | --- | --- | --- |
| | | | | | |

**Final decision rule.** Hold if any required check is failed, blocked, unexplained, missing or tied to different bytes. Signed artifacts must have independent provenance and must pass their own smoke tests. The operator approves the release scope. A green development run cannot authorize deployment.

<a id="inventory"></a>

# Appendix A · Recorded tests and individual commands

This is an inventory of the archived logs and test definitions. It is not a fresh execution. The names below are verbatim where practical. Enumerate the full workspace on each target to add platform-dependent and vendored tests.

## A1. Default denial cases

Every invocation below must fail with the activation block before touching the disposable home. Doctor must report activation false.

- `openagentinbox install`
- `openagentinbox init`
- `openagentinbox server`
- `openagentinbox serve`
- `openagentinbox reader serve`
- `openagentinbox service install`
- `openagentinbox upgrade apply 1.2.3`
- `openagentinbox upgrade rollback`
- `openagentinbox migrate-paths`
- `openagentinbox worker telegram`
- `openagentinbox notify serve`
- `openagentinbox release apply`
- `openagentinbox backup`
- `openagentinbox backup --standalone`
- `openagentinbox backup export a`
- `openagentinbox backup scrub a`
- `openagentinbox backup seal a`
- `openagentinbox pomar`
- `openagentinbox prune-blobs`
- `openagentinbox prune-backups`
- `openagentinbox prune-backups --apply`
- `openagentinbox reindex-events`

## A2. Rust application tests

93 passes. The omitted test was `the_tmux_session_names_the_seat_and_nothing_else_does`. Retain this case in the managed run.

1. `batch::tests::a_batch_is_read_whole_or_refused`
2. `batch::tests::a_field_the_server_would_refuse_refuses_the_batch`
3. `http::tests::bytes_after_the_last_member_are_refused`
4. `http::tests::every_member_of_an_answer_is_read`
5. `json::tests::leading_ids`
6. `json::tests::members_and_fields`
7. `json::tests::names_fold_as_go_folds_them`
8. `json::tests::validity_follows_go`
9. `json::tests::writing_matches_go`
10. `notify::tests::a_heartbeat_keeps_a_supervised_agent_connected`
11. `notify::tests::a_lock_is_free_again_although_a_forked_child_still_has_the_descriptor`
12. `notify::tests::a_seat_is_named_by_its_short_form_before_and_after_the_move`
13. `notify::tests::durations`
14. `notify::tests::notices_are_held_as_the_preferences_say`
15. `notify::tests::only_listed_exit_statuses_are_refusals`
16. `notify::tests::session_uuids`
17. `notify::tests::state_round_trip`
18. `onboard::tests::a_seat_with_an_unsafe_name_is_refused_before_anything_else`
19. `onboard::tests::a_status_line_is_one_json_object`
20. `onboard::tests::an_invalid_origin_or_a_missing_host_profile_fails_at_once`
21. `onboard::tests::no_seats_is_an_empty_list_and_a_wrong_shape_is_refused`
22. `onboard::tests::the_work_answer_is_read_without_regard_to_case`
23. `paths::tests::a_check_that_fails_to_run_undoes_the_move`
24. `paths::tests::a_directory_that_was_there_is_not_taken`
25. `paths::tests::a_relative_link_out_of_the_directory_stops_the_move`
26. `paths::tests::migrating_keeps_both_names_on_the_same_files_and_can_be_repeated`
27. `paths::tests::the_new_place_is_read_first_and_the_old_one_until_it_exists`
28. `paths::tests::the_older_wake_logs_move_once_and_writers_still_reach_them`
29. `paths::write_targets_reject_legacy_ancestors_and_links`
30. `seat::tests::a_pane_that_two_sessions_hold_names_neither_in_either_order`
31. `seat::tests::the_nearest_pane_above_the_process_names_the_session`
32. `supervise::tests::a_changed_spec_stops_the_task_and_starts_its_replacement_only_after_it_ended`
33. `supervise::tests::a_file_that_others_can_write_is_refused`
34. `supervise::tests::a_good_supervise_report_has_no_disconnected_and_a_config_error_makes_it_bad`
35. `supervise::tests::a_panic_ends_one_run_not_the_task`
36. `supervise::tests::a_profile_is_left_idle_with_a_reason`
37. `supervise::tests::a_profile_is_watched_when_one_tmux_session_carries_its_name`
38. `supervise::tests::a_status_file_round_trips_and_omits_what_is_empty`
39. `supervise::tests::a_status_is_written_whole_and_replaced`
40. `supervise::tests::a_wake_command_replaces_tmux_and_a_changed_token_changes_the_spec`
41. `supervise::tests::an_unwanted_task_is_stopped_and_dropped`
42. `supervise::tests::brief_is_one_short_line_on_a_character_boundary`
43. `supervise::tests::serve_defaults_and_refusals`
44. `supervise::tests::serve_finds_profiles_runs_them_reports_the_idle_and_stops`
45. `supervise::tests::stop_all_aborts_what_does_not_drain`
46. `supervise::tests::supervise_needs_something_to_watch_and_a_wake_command`
47. `supervise::tests::supervise_refuses_repeats_bad_names_unknown_fields_and_trailing_data`
48. `supervise::tests::the_serve_report_counts_what_it_watches_and_lists_what_it_does_not`
49. `supervise::tests::the_supervise_report_names_what_is_not_connected`
50. `supervise::tests::the_supervisor_runs_each_agent_reports_status_holds_alone_and_stops`
51. `supervise::tests::two_profiles_for_one_session_name_are_both_idle_until_one_is_skipped`
52. `text::tests::a_unix_time_is_written_as_go_writes_rfc3339`
53. `text::tests::origins`
54. `text::tests::the_same_host_may_differ_in_port_only`
55. `text::tests::times`
56. `tmux::tests::a_box_that_could_be_read_two_ways_is_not_recognized`
57. `tmux::tests::a_busy_marker_does_not_count_as_delivery_while_the_notice_is_in_the_box`
58. `tmux::tests::a_faint_suggestion_is_not_typed_text`
59. `tmux::tests::a_notice_left_on_the_prompt_line_is_seen`
60. `tmux::tests::a_notice_typed_and_not_taken_is_left_and_reported_unless_the_box_is_seen_empty`
61. `tmux::tests::a_session_that_does_not_exist_is_no_session_and_sessions_are_listed_per_socket`
62. `tmux::tests::agy_is_typed_into_only_when_idle_and_empty`
63. `tmux::tests::an_aborted_wake_that_typed_says_its_notice_may_be_left`
64. `tmux::tests::claude_box_empty_ours_and_theirs`
65. `tmux::tests::codex_box`
66. `tmux::tests::go_cases_an_empty_prompt_is_typed_at`
67. `tmux::tests::go_cases_nothing_is_pressed_once_the_screen_has_changed`
68. `tmux::tests::go_cases_nothing_is_typed_into_a_pane_that_cannot_take_it`
69. `tmux::tests::go_cases_the_notice_is_typed_once_and_then_only_enter_is_pressed`
70. `tmux::tests::go_cases_the_whole_input_box_is_read`
71. `tmux::tests::prompt_lines`
72. `tmux::tests::refusals_read_the_foot_of_the_screen`
73. `tmux::tests::the_count_does_not_make_another_notice`
74. `tmux::tests::wake_types_at_an_empty_prompt_and_nothing_into_a_busy_one`
75. `tmux::tests::wake_types_once_and_then_only_presses_enter`
76. `a_policy_allows_only_what_it_names`
77. `config::tests::origins`
78. `export::tests::queries`
79. `export::tests::times`
80. `identity::tests::addresses`
81. `json::tests::quoting_matches_go`
82. `server::tests::a_waiting_read_does_not_stall_other_requests`
83. `store::read_service_honors_leases_and_legacy_databases`
84. `store::tests::a_store_without_the_tables_is_refused`
85. `store::tests::hashes_and_credentials`
86. `manifest::tests::signed_bundle_rejects_tamper_and_extras`
87. `email::mime_boundary`
88. `fingerprint::all_go_vectors`
89. `identity::tests::pinned_identity_rejects_replay_and_wrong_audience`
90. `mail::grouped_search_resumes_without_duplicate_threads`
91. `watchdog::slow_is_not_fatal`
92. `migration_refuses_and_names_both_places`
93. `a_batch_sends_each_line_and_reports_the_one_refused`

## A3. Node test names

1. mailbox identity survives rename, collision, credential handoff and restart
2. setup, idempotent conversations, agent isolation, revocation and restart
3. **Skipped here** · OpenPassword 0.2.0 consent, exchange, browser binding and upstream logout
4. self enrollment needs owner consent, survives retries and cannot seize a seat
5. 0.2.x upgrade preserves the owner, agent key, retry identity, pagination and recovery copy
6. MCP uses the enrolled identity, the HTTP mailbox and the same retry key
7. recipient detail records a first open, linked replies close the request atomically
8. performance diagnostics count successful operations and keep concurrent opens idempotent
9. a composed request shares one delivery ID and deadline across inboxes
10. a taken port is never mistaken for the daemon under test
11. a daemon that cannot be run is an ordinary failed start
12. a daemon that never answers and ignores the stop signal is killed
13. full ordinary queue, one handshake for 76 agents, scoped wake and atomic review
14. activity and listener evidence cover every listed mailbox beyond 512
15. fuzzy search needs every character in order and ranks direct matches first
16. a seat that stopped checking in shows Offline, not its last mode
17. a snapshot is fetched again within 30 seconds, or sooner when something in it expires
18. names may be separated by commas, spaces or new lines
19. a repeated name counts once
20. names the server would refuse are reported, not sent
21. busy seat survives listener restart and receives one coalesced wake; hooks respect focus and mute
22. paired host reconciles a mixed 73-seat roster using direct owner authority
23. owner-issued code pairs exactly one CLI and revocation removes its outstanding tickets
24. reviewed list revokes 50 old credentials together and preserves history and replacements
25. ROUTES.md is what the route registrations say, and names files that exist
26. every page the console links to or tests for is a listed one
27. earlier links become permalinks and keep what else they carried
28. the build writes each page, also from a checkout whose path has a space
29. module identities normalize root without changing sibling or path case
30. loader queries reject raw roots and nested escapes without rejecting subsequent loader paths
31. webpack hook assigns path-independent IDs and rejects unknown and duplicate IDs
32. a server without an updater is told apart from one that is restarting
33. an offer and a failed check are read
34. an upgrade ends on the updater's outcome, not on the version that is answering
35. a request made elsewhere is followed by the version the updater runs
36. a commit and a date are shown only when they are ones
37. the upgrade history is read, and an entry that says too little is left out
38. a checksum and a notes link are shown only when they are ones

## A4. Integration and browser assertions recorded in the evidence

### Default policy and packaging · evidence/activation.txt

- default build blocks all 22 tested operational entry points before side effects
- one regular 0555 executable, no duplicates, aliases, traversal, writable files or links
- single Cargo binary, host boundary, installation path and Go checks

### Unified CLI · evidence/unified.txt

- no host changes, no self-install or upgrade
- checked database migration, backup and second run
- operator, enrollment, submit replay and conflict, peek, search, events, lease
- canonical backup and withdrawn distribution endpoints
- legacy read-only fallback, profile migration and repeat run

### Resilience · evidence/resilience.txt

- expired lease cannot reactivate a durable seat key
- 65536 inclusive boundary, 65537 overflow, replay, visibility and overflow FTS
- large mail body, attachment and raw wire deduplicated across authorized reads
- historical notice, external text filter, UUID visibility and invalid filter rejection
- conflict fences only beta, gamma advances, beta successors stay unacknowledged
- explicit repair, safe offline sweep, corrupt object refusal and standalone snapshot restore

### Triage writes · evidence/triage.txt

- 200 recipients, 0 writes on active state change, 1 per close/reopen, 200 bulk, exact view parity

### Backup, stall and search · evidence/incremental.txt

- stalled projection yields 503, overview reports degraded, inbox reads continue, projector recovers
- v1/v2 scrub, SQL deduplication, chunk and payload repair, guarded backup GC
- incremental payload bytes 83000 / 0 / 80000, detached signature, corruption and independent export
- active pin protection, abandoned pin recovery and restore from sealed increment
- single CLI resumes the HTTP search cursor
- HTTP 9,001 matching messages, two unique heads across slices, sparse triage backfill and index seek

### Agent and browser journey · evidence/journey.txt

- MCP via Rust stdio client
- Dostoevsky publish/read and isolation
- lease fencing, strict JSON, thread heads and FTS
- canonical defaults and takeover fencing
- CLI, auth, requests, group rollback, concurrent replay, watch, threads
- separate consultation and external delivery refusal
- channel routing, trust, replay, stale attempt rejection, reconciliation
- SMTP and inbound email pipe with envelope routing, retry and reply ancestry
- keyboard, requests, system, external, ID lookup, draft, review, cancel and single queue entry
- browser
- Dostoevsky restart and projection replay
- rebuild after removing event directory
- snapshot, restart, revocation, archive and grant invalidation
- synthetic 0.16 in-place open, renamed identity, original credential, FTS and receipt

### Browser walkthrough · evidence/browser.txt

- simultaneous queued writers, one revision, losing editor retained
- cross-tab draft recovery, conflict detection, closed-tab recovery and expiry
- empty partial search continues with the server cursor
- Browser onboarding, provisioning, compose, agent reply, conversation, message detail, mobile width and sign-out

## A5. Vendored Dostoevsky tests to enumerate on native runners

Static scan of f8c2 found 194 explicit test function declarations across 52 Rust files under vendor/dostoevsky/. The names below do not establish runtime coverage. Features, target conditions and generated cases can change discovery. Compare with Cargo test listing for the exact artifacts. Resolve the limit_line.rs issue in section 4.

| File relative to vendor/dostoevsky/ | Names found in source |
| --- | --- |
| dostoevsky-core/src/errors.rs | `the_kinds_match_the_version_one_driver_codes`, `the_first_kind_in_the_driver_order_is_reported` |
| dostoevsky-core/src/gohttp.rs | `an_error_is_plain_text_and_keeps_the_other_headers`, `bytes_are_the_same_or_not` |
| dostoevsky-core/src/goos.rs | `a_directory_that_is_there_is_not_made_again`, `missing_directories_are_made_from_the_top_down_for_this_user_alone`, `a_file_is_no_directory_and_a_directory_made_meanwhile_is_one`, `a_listing_is_the_standard_library_s_sorted`, `a_listing_that_cannot_be_opened_says_so`, `a_close_that_fails_is_not_an_error_of_the_listing`, `a_tree_is_removed_and_a_link_in_it_is_not_followed`, `a_directory_is_entered_as_one_and_not_through_a_link`, `a_link_put_where_a_directory_was_is_not_entered` |
| dostoevsky-core/src/id_index.rs | `equal_fingerprints_chain_newest_first` |
| dostoevsky-core/src/journal.rs | `paths_are_cleaned_as_go_cleans_them`, `owner_close_releases_locks_with_duplicated_descriptors`, `a_file_that_ends_before_its_size_is_an_error_not_a_torn_tail` |
| dostoevsky-core/src/node.rs | `a_lookup_by_id_reads_the_record_it_returns_and_no_other`, `the_end_of_the_log_is_asked_and_a_change_is_told`, `a_waiting_read_sleeps_until_a_change_the_deadline_or_a_cancellation`, `a_cancellation_wakes_its_own_sleeper_and_no_other`, `a_context_below_another_ends_with_it_and_alone`, `a_deadline_and_a_record_still_end_a_wait` |
| dostoevsky-core/src/notify.rs | `a_signal_reaches_the_subscribers_of_its_key_and_the_limit_counts_them` |
| dostoevsky-core/src/peers.rs | `peer`, `the_handler_answers_as_go_s`, `a_request_and_a_reply_are_go_s_bytes`, `a_peer_s_url_is_kept_or_refused_as_in_go`, `a_mesh_needs_a_token_and_a_url_for_every_other_node` |
| dostoevsky-core/src/publish_queue.rs | `a_group_is_one_write_unless_a_call_in_it_must_be_refused_alone` |
| dostoevsky-core/src/seam.rs | `the_contract_as_the_go_package_keeps_it` |
| dostoevsky-core/src/seglayer.rs | `ordered_filter_views_share_bytes_and_invalidate_on_change` |
| dostoevsky-core/src/seglayer/directory.rs | `equal_hashes_span_pages_and_damage_fails_closed`, `background_carry_preserves_suffix`, `route_blocks_check_every_page` |
| dostoevsky-core/src/seglayer/directory/checkpoint.rs | `directory_checkpoint_checks_lazy_negative_pages` |
| dostoevsky-core/src/seglayer/packed.rs | `aligned_blocks_bound_read_ahead_and_preserve_oversized_records` |
| dostoevsky-core/src/seglayer_full_tests.rs | `a_full_length_segment_never_changes_its_size_and_keeps_what_was_appended`, `a_write_torn_in_any_of_its_sectors_opens_to_the_whole_frames_before_the_first_gap`, `what_was_reported_as_written_and_is_not_there_is_refused`, `a_trailing_mark_is_one_write_behind_until_it_is_moved`, `a_write_that_stops_between_its_sync_and_its_mark_is_kept`, `a_roll_cuts_the_old_segment_to_its_data_and_opening_finishes_a_cut_that_stopped`, `a_write_that_has_no_room_is_refused_before_anything_is_written`, `a_roll_takes_the_file_that_was_made_ahead_and_does_without_one_that_is_not_ready`, `closing_the_log_waits_for_the_thread_that_makes_a_file_ahead_and_leaves_no_file`, `a_file_ahead_that_the_thread_did_not_make_is_left_alone`, `a_store_opened_again_keeps_its_file_made_ahead_when_the_log_before_makes_one_too`, `a_mark_inside_a_retention_checkpoint_that_is_not_complete_is_refused`, `child_appends_to_a_full_length_log_with_a_kill_point`, `a_process_killed_at_any_point_of_a_write_leaves_a_full_length_log_that_opens`, `a_store_says_its_format_in_a_file_and_opening_goes_by_it`, `a_version_3_log_is_migrated_where_it_lies_and_a_migration_that_stopped_goes_on` |
| dostoevsky-core/src/seglayer_tests.rs | `child_appends_with_a_kill_point`, `a_process_killed_at_a_segment_point_leaves_a_log_that_opens`, `opening_removes_leftovers_and_refuses_a_gap`, `only_a_refused_name_is_a_reason_to_skip`, `a_segment_that_may_not_be_retired_keeps_every_file`, `the_first_lookup_of_an_id_reads_the_sealed_filters_together`, `a_read_far_from_the_last_one_loads_no_index_but_that_of_its_segment`, `an_identity_hint_is_named_by_one_pattern_alone`, `a_filter_is_trusted_by_its_identity_hint_only_while_the_hint_names_its_segment`, `a_read_after_a_start_loads_only_the_index_of_its_segment`, `a_version_1_hint_still_serves_its_filter_and_is_written_again_with_the_offsets`, `a_hint_that_cannot_be_trusted_costs_one_index_load_and_is_written_again`, `lookups_retention_and_opening_see_every_segment_with_hints`, `directory_covers_all_runs_after_reopen_and_retirement`, `directory_checkpoint_reuses_files_and_rejects_damage` |
| dostoevsky-core/src/seglayer_vector_tests.rs | `the_segment_layer_matches_go` |
| dostoevsky-core/src/segmented_node.rs | `sealed_zstd_preserves_external_ids_and_fails_closed`, `sealed_lz4_preserves_external_ids_and_fails_closed`, `checked_batch_pins_files_through_retirement_without_id_lookups` |
| dostoevsky-core/src/segmented_node/read_routes.rs | `singleton_publication_shares_frozen_chunks`, `corrupt_sparse_slice_uses_the_trusted_anchor`, `mixed_routes_survive_eviction_and_partial_misses`, `scattered_route_pressure` |
| dostoevsky-core/src/sketch/hll.rs | `hyper_log_log`, `what_is_refused_is_refused_in_gos_words`, `known_cardinalities`, `repeated_and_skewed_keys`, `merged_workers`, `low_precision_bound`, `a_power_of_two_is_exact` |
| dostoevsky-core/src/sketch/hot_topics.rs | `hot_topics`, `dimensions_are_checked`, `recall`, `a_million_names`, `the_ranking_is_by_score_and_then_by_name` |
| dostoevsky-core/src/sketch/latency.rs | `bounds_and_merge`, `limits`, `zero_and_empty`, `bucket_boundaries`, `long_tail`, `merged_counts_every_batch` |
| dostoevsky-core/src/sync.rs | `a_failed_step_names_the_operation_and_the_path`, `a_close_is_reported_after_what_came_before_it`, `an_open_file_is_synced_and_closed` |
| dostoevsky-core/src/sync_path_tests.rs | `the_copy_of_removed_bytes_syncs_the_directory_it_was_made_in`, `clearing_an_abandoned_start_syncs_the_data_directory`, `the_empty_path_stays_empty` |
| dostoevsky-core/src/workflow_log_tests.rs | `the_witness_and_the_log_are_go_s` |
| dostoevsky-core/tests/directories.rs | `the_standard_library_lists_makes_and_removes_directories_only_in_goos`, `the_reading_leaves_out_tests_and_comments` |
| dostoevsky-core/tests/foreign_text.rs | `an_export_writes_one_replacement_for_each_invalid_byte`, `an_export_from_a_foreign_store_is_go_s` |
| dostoevsky-core/tests/go_vectors.rs | `the_admission_sketch_and_the_location_index_match_go`, `the_log_state_and_the_replayer_match_go`, `journal_entries_read_and_write_as_in_go` |
| dostoevsky-core/tests/joined_paths.rs | `a_store_is_opened_where_the_cleaned_path_leads`, `a_workflow_log_is_opened_where_the_cleaned_path_leads`, `a_repair_changes_the_journal_the_cleaned_path_leads_to` |
| dostoevsky-core/tests/journal.rs | `appends_are_read_back_and_recovered`, `a_journal_with_frames_refuses_writes_until_it_is_recovered`, `read_gives_the_decoder_s_reason_alone`, `one_process_holds_a_directory_at_a_time`, `a_directory_with_a_temporary_journal_and_no_journal_is_refused`, `a_failed_write_or_sync_stops_the_journal_until_it_is_opened_again`, `a_directory_that_cannot_be_synced_is_not_opened`, `child_appends_with_a_kill_point`, `a_process_killed_at_a_journal_point_leaves_a_journal_that_opens` |
| dostoevsky-core/tests/journal_vectors.rs | `the_journal_matches_go` |
| dostoevsky-core/tests/json_error_vectors.rs | `json_errors_have_go_s_words` |
| dostoevsky-core/tests/kill_point.rs | `child_reaches_the_kill_point`, `a_kill_point_writes_its_line_and_the_process_dies_by_sigkill` |
| dostoevsky-core/tests/limit.rs | `a_child_that_lasts`, `a_test_that_does_not_end`, `a_test_past_its_limit_is_named_its_child_is_ended_and_the_run_ends_with_124`, `a_handle_whose_child_was_waited_for_does_nothing_to_a_later_child` |
| dostoevsky-core/tests/limit_line.rs | `every_test_of_the_server_and_command_crates_takes_the_limit_first`, `every_test_of_the_node_takes_the_limit_first_or_right_after_its_turn`, `a_test_without_the_line_is_found_and_one_with_it_is_not` |
| dostoevsky-core/tests/node.rs | `callers_in_parallel_each_get_their_own_offset`, `a_reader_waits_for_its_record_and_for_nothing_else`, `the_cap_refuses_publishes_first_and_commits_after_a_reserve`, `segmented_retention_retires_only_what_every_reader_is_past`, `a_failed_range_publication_or_directory_sync_stops_the_store_until_it_is_opened_again`, `a_failed_append_stops_a_store_of_either_format`, `a_directory_is_opened_by_one_node_in_one_format_with_one_layout`, `fold_and_pipe_run_until_their_context_ends`, `legacy_retention_rewrites_the_journal_and_releases_the_old_file`, `retention_writes_back_a_time_at_the_year_edge_in_the_zone_it_was_read_with`, `a_backup_is_whole_or_absent_and_a_damaged_segment_is_found` |
| dostoevsky-core/tests/path_errors.rs | `errors_of_the_operating_system_name_the_operation_and_the_path`, `remove_is_go_s`, `a_file_where_a_directory_must_be_is_no_directory`, `a_range_that_cannot_be_staged_names_its_staging_file` |
| dostoevsky-core/tests/relative_destination.rs | `a_backup_and_a_migration_to_a_parent_relative_destination_go_there` |
| dostoevsky-core/tests/repair_vectors.rs | `inspection_repair_and_upgrade_match_go` |
| dostoevsky-core/tests/retention_vectors.rs | `a_scratch_directory_that_is_already_there_is_left_alone`, `legacy_retention_writes_the_journal_go_writes` |
| dostoevsky-core/tests/segment_format_restart.rs | `a_store_over_several_segments_gives_back_everything_after_a_cold_start_in_both_formats` |
| dostoevsky-core/tests/sketch_vectors.rs | `hyper_log_log_is_gos`, `bytes_that_are_no_sketch_are_refused_as_go_refuses_them`, `the_latency_histogram_is_gos`, `a_full_histogram_refuses_as_go_s_does`, `a_ranking_shorter_than_the_bucket_is_gos`, `a_near_tie_leaves_one_of_two_names`, `hot_topics_are_gos` |
| dostoevsky-core/tests/synced_directory.rs | `a_node_opens_through_a_path_whose_spelling_leads_nowhere`, `a_workflow_log_opens_through_a_path_whose_spelling_leads_nowhere` |
| dostoevsky-core/tests/workflow_log.rs | `a_store_from_before_the_witness_is_adopted_and_then_only_the_workflow_log_opens_it` |
| dostoevsky-format/src/base64.rs | `known_vectors_round_trip`, `refuses_what_go_refuses_and_skips_newlines` |
| dostoevsky-format/src/crc32c.rs | `the_table_and_the_processor_agree_and_chain` |
| dostoevsky-format/src/frame3.rs | `every_single_bit_flip_is_detected`, `truncation_at_every_length_is_a_short_frame`, `a_fence_is_a_frame_with_no_body`, `sealing_checks_that_a_header_is_there`, `the_zero_time_is_the_smallest_value` |
| dostoevsky-format/src/gobind.rs | `retained_bytes_replace_shorter_values` |
| dostoevsky-format/src/gojson.rs | `strings_match_the_go_encoder`, `reads_and_refuses_exactly_what_the_go_decoder_does`, `invalid_utf8_is_written_raw_and_both_forms_read_the_same`, `reads_what_go_reads`, `refuses_what_go_refuses`, `a_stream_waits_for_the_rest`, `writes_values_as_go_does` |
| dostoevsky-format/src/goquote.rs | `bytes_that_are_not_text`, `the_forms_by_name` |
| dostoevsky-format/src/sha256.rs | `accelerated_matches_replay`, `a_digest_taken_in_pieces_is_the_digest_of_the_whole`, `standard_vectors`, `lengths_around_the_block_size` |
| dostoevsky-format/tests/go_vectors.rs | `crc32c_matches_go`, `frames_match_go`, `checkpoints_match_go`, `a_refused_checkpoint_leaves_the_buffer_as_it_was`, `times_match_go`, `base64_matches_go`, `quoting_matches_go`, `the_frame_time_field_matches_go`, `the_record_scanner_matches_go`, `the_id_table_and_filter_match_go`, `the_segment_index_matches_go` |

<a id="contracts"></a>

# Appendix B · Contract inventory

All case IDs are relative to the named contract directories. The archived v3 run passed every applicable case. Client v1 and v2 are earlier versions of the corpus. The proposed cases are design inputs. Their presence is not a pass.

## Current client · contracts/v3/cases/ · 44

| Case | Applicable OS or action |
| --- | --- |
| `client.admin.archive` | both |
| `client.admin.refusals` | both |
| `client.cli.refused-before-any-request` | both |
| `client.cli.secrets-never-arguments` | both |
| `client.cli.version-and-help` | both |
| `client.host.info` | both |
| `client.host.login-interrupted` | both |
| `client.host.login-refused` | both |
| `client.host.login` | both |
| `client.host.tickets` | both |
| `client.identity.bind` | both |
| `client.identity.verify-and-use-name` | both |
| `client.join.names-and-origins` | both |
| `client.join.paired-client-proof` | both |
| `client.join.private-profile-created-once` | both |
| `client.join.roster-ticket` | both |
| `client.mail.attachment` | both |
| `client.mail.failed-answers` | both |
| `client.mail.generated-retry-key` | both |
| `client.mail.reading-routes` | both |
| `client.mail.request-action` | both |
| `client.mail.retry-across-switch` | both |
| `client.mail.revoked-recipient-daemon` | both |
| `client.mail.sending` | both |
| `client.mcp.compact-answers` | both |
| `client.mcp.forwarding` | both |
| `client.mcp.frame-limit` | both |
| `client.mcp.invalid-frame` | both |
| `client.mcp.server-failures` | both |
| `client.notify.hook-timers` | both |
| `client.notify.hook` | both |
| `client.notify.preferences` | both |
| `client.notify.run-and-wiring` | both |
| `client.notify.serve-running` | both |
| `client.notify.serve-service` | linux |
| `client.notify.start-now` | both |
| `client.onboard.one-pass` | both |
| `client.onboard.refused` | both |
| `client.onboard.watch-and-probe` | both |
| `client.onboard.worker-darwin` | darwin |
| `client.onboard.worker-linux` | linux |
| `client.profile.refused-and-untouched` | both |
| `client.profile.selection` | both |
| `client.watch.cursor-resumes` | both |

## Reader · contracts/v1/read-service/ · 5

| Case | Applicable OS or action |
| --- | --- |
| `client.mail.export-daemon` | both |
| `client.mail.export` | both |
| `client.mail.read-origin` | both |
| `client.mail.read-peek-daemon` | both |
| `client.mail.read-peek` | both |

## Telegram decoder outside the default gate · contracts/v1/connectors/telegram/cases/ · 8

| Case | Applicable OS or action |
| --- | --- |
| `connector.telegram-decoder-limits` | Separate review |
| `connector.telegram-envelope-errors-are-safe` | Separate review |
| `connector.telegram-finite-decimals` | Separate review |
| `connector.telegram-frame-limits` | Separate review |
| `connector.telegram-page-preserves-native-rows` | Separate review |
| `connector.telegram-page-rejects-invalid-confirmation-boundary` | Separate review |
| `connector.telegram-preserves-escaped-provider-text` | Separate review |
| `connector.telegram-quarantine-does-not-hide-following-rows` | Separate review |

## Proposed contracts outside the default gate · contracts/v1/proposed/ · 11

| Case | Applicable OS or action |
| --- | --- |
| `client.mail.clear-daemon` | Separate review |
| `client.mail.clear-refused` | Separate review |
| `client.mail.clear` | Separate review |
| `client.mail.group-dry-run` | Separate review |
| `client.mail.group-refused` | Separate review |
| `client.mail.group-send-daemon` | Separate review |
| `client.mail.group-send` | Separate review |
| `messages/message-cases` | Separate review |
| `messages/oai-message-v1.schema` | Separate review |
| `messages/send-cases` | Separate review |
| `messages/send.input-schema` | Separate review |

<a id="migration"></a>

# Appendix C · Migration traceability

The legacy route inventory below is an audit list, not a coverage percentage. For each supported row compare method, authorization, successful and invalid inputs, JSON shape, HTTP status, persistence, idempotency and UI handling. Explicitly test 410 where an installer or binary download was retired. For missing or replaced rows preserve a disposition and owner.

## C1. Original methods · 75 partial, six missing, one replacement

| Original method and path | Disposition | Evidence or limitation |
| --- | --- | --- |
| `GET /api/agent/peer` | Missing | No trusted proxy peer discovery or wake problem reporting |
| `POST /api/agent/wake-problem` | Missing | No trusted proxy peer discovery or wake problem reporting |
| `POST /api/desk/email/domains/{domain}/activate` | Missing | No DNS verification, activation or managed sender policy |
| `POST /api/desk/email/domains/{domain}/check` | Missing | No DNS verification, activation or managed sender policy |
| `POST /api/desk/email/domains/{domain}/primary` | Missing | No DNS verification, activation or managed sender policy |
| `POST /api/desk/email/sender` | Missing | No DNS verification, activation or managed sender policy |
| `/mcp` | Ported subset | src/mcp.rs, nine v1 tools plus optional extensions |
| `GET /.well-known/openagentinbox.json` | Ported subset | Nonlinear provisioning and API discovery only |
| `GET /api/agent/alerts` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `GET /api/agent/authorization` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `GET /api/agent/email-original/{id}` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `GET /api/agent/inbox` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `GET /api/agent/mail-counts` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `GET /api/agent/message/{id}` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `GET /api/agent/notice` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `GET /api/agent/pair/status` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `GET /api/agent/probe/{op}` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `GET /api/agent/receipt/{id}` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `GET /api/agent/threads/{root}` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `GET /api/agent/threads` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `GET /api/agent/watch` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `GET /api/agent/whoami` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `GET /api/callback` | Ported subset | src/identity.rs OIDC candidate, old delegation unsupported |
| `GET /api/desk/accounts` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `GET /api/desk/alerts` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `GET /api/desk/email-original/{id}` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `GET /api/desk/email/addresses` | Ported subset | Local plans, names or new queue only. No managed edge |
| `GET /api/desk/email/setup` | Ported subset | Local plans, names or new queue only. No managed edge |
| `GET /api/desk/email/uncertain` | Ported subset | Local plans, names or new queue only. No managed edge |
| `GET /api/desk/enrollment/{code}` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `GET /api/desk/list` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `GET /api/desk/live` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `GET /api/desk/message/{id}` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `GET /api/desk/overdue-requests` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `GET /api/desk/performance` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `GET /api/desk/receipt/{id}` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `GET /api/desk/threads/{root}` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `GET /api/desk/threads` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `GET /api/health` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `GET /api/session` | Ported subset | src/auth.rs, local owner only |
| `GET /api/updates` | Ported subset | src/main.rs reads blocked status, mutation refused |
| `GET /health` | Ported subset | Liveness only |
| `POST /api/admin/archive` | Ported subset | Local operator bearer only, no upstream delegation |
| `POST /api/admin/unarchive` | Ported subset | Local operator bearer only, no upstream delegation |
| `POST /api/agent/enroll` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `POST /api/agent/handshake` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `POST /api/agent/listener` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `POST /api/agent/onboarding/confirm` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `POST /api/agent/onboarding/problem` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `POST /api/agent/onboarding/work` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `POST /api/agent/pair/tickets` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `POST /api/agent/pair` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `POST /api/agent/probe/confirm` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `POST /api/agent/request` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `POST /api/agent/send` | Ported subset | src/main.rs and src/mail.rs, handler present, edge behavior can differ |
| `POST /api/connect` | Ported subset | src/identity.rs OIDC candidate, old delegation unsupported |
| `POST /api/desk/addresses` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `POST /api/desk/agents` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `POST /api/desk/batch` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `POST /api/desk/close-request` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `POST /api/desk/email/aliases` | Ported subset | Local plans, names or new queue only. No managed edge |
| `POST /api/desk/email/domains` | Ported subset | Local plans, names or new queue only. No managed edge |
| `POST /api/desk/enrollment` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `POST /api/desk/expire-requests` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `POST /api/desk/mail-counts-access` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `POST /api/desk/message/{id}/share` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `POST /api/desk/onboarding` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `POST /api/desk/pair/revoke` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `POST /api/desk/pair/roster` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `POST /api/desk/pair` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `POST /api/desk/request` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `POST /api/desk/revoke-batch` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `POST /api/desk/revoke` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `POST /api/desk/roster/cancel` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `POST /api/desk/roster` | Ported subset | src/host.rs and src/desk.rs, local deployment, no remote peer trust |
| `POST /api/desk/rotate` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `POST /api/desk/send` | Ported subset | src/desk.rs and shared handlers, original UI retained |
| `POST /api/login` | Ported subset | src/auth.rs, local owner only |
| `POST /api/logout` | Ported subset | src/auth.rs, local owner only |
| `POST /api/setup` | Ported subset | src/auth.rs, local owner only |
| `POST /api/updates` | Ported subset | src/main.rs reads blocked status, mutation refused |
| `POST /api/desk/email/reconcile` | Replacement | POST /api/admin/reconcile handles new queue only |

## C2. Original Go inventory by directory

| Original directory | Implementation | Test | Dependency |
| --- | --- | --- | --- |
| cmd/openagentinbox-backup | 2 | 0 | 0 |
| cmd/openagentinbox-client | 12 | 8 | 0 |
| cmd/openagentinbox-store-admin | 1 | 0 | 0 |
| cmd/openagentinbox-stress | 4 | 2 | 0 |
| cmd/openagentinboxd | 1 | 0 | 0 |
| delivery | 3 | 2 | 0 |
| internal/backupflow | 2 | 1 | 0 |
| internal/channelbinding | 1 | 1 | 0 |
| internal/channelqueue | 1 | 1 | 0 |
| internal/channelrequest | 1 | 1 | 0 |
| internal/console | 31 | 17 | 0 |
| internal/deliverystore | 25 | 17 | 0 |
| internal/deploy | 1 | 1 | 0 |
| internal/mcprpc | 1 | 1 | 0 |
| internal/offsite | 1 | 1 | 0 |
| internal/sqlitebackup | 1 | 1 | 0 |
| third_party/ephemeral | 0 | 0 | 7 |

## C3. Original Go tests to reconcile

These are test files, not individual Go test functions. For each, return a replacement Rust, TypeScript, contract or integration case ID, or an explicit reason for retirement. The complete 149-file ledger with line counts is GO-INVENTORY.tsv. Mapping by filename alone cannot certify behavior.

- [ ] `cmd/openagentinbox-client/main_test.go`
- [ ] `cmd/openagentinbox-client/mcp_test.go`
- [ ] `cmd/openagentinbox-client/notify_test.go`
- [ ] `cmd/openagentinbox-client/onboard_service_test.go`
- [ ] `cmd/openagentinbox-client/probe_test.go`
- [ ] `cmd/openagentinbox-client/serve_test.go`
- [ ] `cmd/openagentinbox-client/supervise_test.go`
- [ ] `cmd/openagentinbox-client/tmux_test.go`
- [ ] `cmd/openagentinbox-stress/corpus_test.go`
- [ ] `cmd/openagentinbox-stress/workload_test.go`
- [ ] `delivery/http_test.go`
- [ ] `delivery/receiver_test.go`
- [ ] `internal/backupflow/flow_test.go`
- [ ] `internal/channelbinding/binding_test.go`
- [ ] `internal/channelqueue/queue_test.go`
- [ ] `internal/channelrequest/request_test.go`
- [ ] `internal/console/archive_followup_test.go`
- [ ] `internal/console/archive_test.go`
- [ ] `internal/console/conversation_contract_test.go`
- [ ] `internal/console/counts_test.go`
- [ ] `internal/console/delivery_adapter_test.go`
- [ ] `internal/console/email_ancestry_contract_test.go`
- [ ] `internal/console/email_test.go`
- [ ] `internal/console/expire_notice_test.go`
- [ ] `internal/console/expire_test.go`
- [ ] `internal/console/host_test.go`
- [ ] `internal/console/mail_setup_test.go`
- [ ] `internal/console/notices_test.go`
- [ ] `internal/console/reply_answered_test.go`
- [ ] `internal/console/revoked_recipient_test.go`
- [ ] `internal/console/tracking_test.go`
- [ ] `internal/console/wake_test.go`
- [ ] `internal/console/writer_benchmark_test.go`
- [ ] `internal/deliverystore/accept_bench_test.go`
- [ ] `internal/deliverystore/attention_test.go`
- [ ] `internal/deliverystore/console_test.go`
- [ ] `internal/deliverystore/digest_contract_test.go`
- [ ] `internal/deliverystore/mail_batch_test.go`
- [ ] `internal/deliverystore/native_accept_test.go`
- [ ] `internal/deliverystore/pending_test.go`
- [ ] `internal/deliverystore/performance_test.go`
- [ ] `internal/deliverystore/prepared_delivery_test.go`
- [ ] `internal/deliverystore/prune_test.go`
- [ ] `internal/deliverystore/reliable_test.go`
- [ ] `internal/deliverystore/scaling_test.go`
- [ ] `internal/deliverystore/store_test.go`
- [ ] `internal/deliverystore/summary_test.go`
- [ ] `internal/deliverystore/unread_batch_test.go`
- [ ] `internal/deliverystore/view_test.go`
- [ ] `internal/deliverystore/watch_generation_test.go`
- [ ] `internal/deploy/deploy_test.go`
- [ ] `internal/mcprpc/rpc_test.go`
- [ ] `internal/offsite/store_test.go`
- [ ] `internal/sqlitebackup/backup_test.go`

<a id="routes"></a>

# Appendix D · Current route inventory

Paths identify the primary implementation. Axum dispatches requests through src/main.rs. ROUTES.tsv tracks legacy methods, partial support and omissions. Generated assets are omitted. Retired shell downloads and /clients/* return 410. Legacy query links redirect in the console to canonical paths.

| Path | Implementation |
| --- | --- |
| `/` | `web/app/routes.ts` |
| `/.well-known/openagentinbox.json` | `src/main.rs` |
| `/activity` | `web/app/live.tsx` |
| `/agent-guide.md` | `web/public/agent-guide.md` |
| `/agents` | `web/app/agents.tsx` |
| `/agents/new` | `web/app/agents.tsx` |
| `/api/admin/alias` | `src/channels.rs` |
| `/api/admin/archive` | `src/channels.rs` |
| `/api/admin/audit` | `src/channels.rs` |
| `/api/admin/bind` | `src/channels.rs` |
| `/api/admin/create` | `src/channels.rs` |
| `/api/admin/disable` | `src/channels.rs` |
| `/api/admin/disconnect` | `src/channels.rs` |
| `/api/admin/enable` | `src/channels.rs` |
| `/api/admin/lease` | `src/auth.rs` |
| `/api/admin/mail-counts-access` | `src/channels.rs` |
| `/api/admin/overview` | `src/channels.rs` |
| `/api/admin/reconcile` | `src/channels.rs` |
| `/api/admin/rekey` | `src/channels.rs` |
| `/api/admin/revoke` | `src/channels.rs` |
| `/api/admin/rotate` | `src/channels.rs` |
| `/api/admin/takeover` | `src/auth.rs` |
| `/api/admin/unarchive` | `src/channels.rs` |
| `/api/agent/alerts` | `src/mail.rs` |
| `/api/agent/authorization` | `src/main.rs` |
| `/api/agent/directory` | `src/mail.rs` |
| `/api/agent/email-original/{id}` | `src/mail.rs` |
| `/api/agent/enroll` | `src/desk.rs` |
| `/api/agent/events` | `src/store.rs` |
| `/api/agent/export` | `src/mail.rs` |
| `/api/agent/handshake` | `src/main.rs` |
| `/api/agent/inbox` | `src/mail.rs` |
| `/api/agent/listener` | `src/main.rs` |
| `/api/agent/mail-counts` | `src/mail.rs` |
| `/api/agent/message/{id}` | `src/mail.rs` |
| `/api/agent/notice` | `src/mail.rs` |
| `/api/agent/onboarding/confirm` | `src/host.rs` |
| `/api/agent/onboarding/problem` | `src/host.rs` |
| `/api/agent/onboarding/work` | `src/host.rs` |
| `/api/agent/pair` | `src/host.rs` |
| `/api/agent/pair/status` | `src/host.rs` |
| `/api/agent/pair/tickets` | `src/host.rs` |
| `/api/agent/peek/{id}` | `src/mail.rs` |
| `/api/agent/probe/{op}` | `src/host.rs` |
| `/api/agent/probe/confirm` | `src/host.rs` |
| `/api/agent/receipt/{id}` | `src/mail.rs` |
| `/api/agent/request` | `src/mail.rs` |
| `/api/agent/send` | `src/mail.rs` |
| `/api/agent/threads` | `src/mail.rs` |
| `/api/agent/threads/{root}` | `src/mail.rs` |
| `/api/agent/watch` | `src/mail.rs` |
| `/api/agent/whoami` | `src/mail.rs` |
| `/api/callback` | `src/identity.rs` |
| `/api/channel/claim` | `src/channels.rs` |
| `/api/channel/finish` | `src/channels.rs` |
| `/api/channel/info` | `src/channels.rs` |
| `/api/channel/receive` | `src/channels.rs` |
| `/api/channel/telegram-update` | `src/channels.rs` |
| `/api/connect` | `src/identity.rs` |
| `/api/desk/accounts` | `src/desk.rs` |
| `/api/desk/addresses` | `src/desk.rs` |
| `/api/desk/agents` | `src/desk.rs` |
| `/api/desk/alerts` | `src/desk.rs` |
| `/api/desk/batch` | `src/desk.rs` |
| `/api/desk/close-request` | `src/desk.rs` |
| `/api/desk/email-original/{id}` | `src/desk.rs` |
| `/api/desk/email/addresses` | `src/desk.rs` |
| `/api/desk/email/aliases` | `src/desk.rs` |
| `/api/desk/email/domains` | `src/desk.rs` |
| `/api/desk/email/setup` | `src/desk.rs` |
| `/api/desk/email/uncertain` | `src/desk.rs` |
| `/api/desk/enrollment` | `src/desk.rs` |
| `/api/desk/enrollment/{code}` | `src/desk.rs` |
| `/api/desk/expire-requests` | `src/desk.rs` |
| `/api/desk/list` | `src/desk.rs` |
| `/api/desk/live` | `src/desk.rs` |
| `/api/desk/mail-counts-access` | `src/desk.rs` |
| `/api/desk/message/{id}` | `src/desk.rs` |
| `/api/desk/message/{id}/share` | `src/desk.rs` |
| `/api/desk/onboarding` | `src/desk.rs` |
| `/api/desk/overdue-requests` | `src/desk.rs` |
| `/api/desk/pair` | `src/desk.rs` |
| `/api/desk/pair/revoke` | `src/desk.rs` |
| `/api/desk/pair/roster` | `src/desk.rs` |
| `/api/desk/performance` | `src/desk.rs` |
| `/api/desk/receipt/{id}` | `src/desk.rs` |
| `/api/desk/request` | `src/desk.rs` |
| `/api/desk/revoke` | `src/desk.rs` |
| `/api/desk/revoke-batch` | `src/desk.rs` |
| `/api/desk/roster` | `src/desk.rs` |
| `/api/desk/roster/cancel` | `src/desk.rs` |
| `/api/desk/rotate` | `src/desk.rs` |
| `/api/desk/send` | `src/desk.rs` |
| `/api/desk/threads` | `src/desk.rs` |
| `/api/desk/threads/{root}` | `src/desk.rs` |
| `/api/health` | `src/main.rs` |
| `/api/health/ready` | `src/main.rs` |
| `/api/login` | `src/auth.rs` |
| `/api/logout` | `src/main.rs` |
| `/api/security` | `src/main.rs` |
| `/api/session` | `src/main.rs` |
| `/api/setup` | `src/auth.rs` |
| `/api/updates` | `src/main.rs` |
| `/compose` | `web/app/composer.tsx` |
| `/email-setup.md` | `web/public/email-setup.md` |
| `/health` | `src/main.rs` |
| `/host-guide.md` | `web/public/host-guide.md` |
| `/inboxes/{seat}` | `web/app/page.tsx` |
| `/inboxes/{seat}/sent` | `web/app/page.tsx` |
| `/inboxes/{seat}/threads/{root}` | `web/app/conversation.tsx` |
| `/inboxes/{seat}/threads/{root}/timeline` | `web/app/conversation.tsx` |
| `/login/reset` | `web/app/page.tsx` |
| `/mail-setup` | `web/app/routes.ts` |
| `/mcp` | `src/main.rs` |
| `/messages/{id}` | `web/app/page.tsx` |
| `/notification-guide.md` | `web/public/notification-guide.md` |
| `/settings` | `web/app/routes.ts` |
| `/settings/about` | `web/app/settings.tsx` |
| `/settings/general` | `web/app/settings.tsx` |
| `/settings/mail` | `web/app/mail-setup.tsx` |
| `/settings/security` | `web/app/settings.tsx` |
| `/settings/updates` | `web/app/settings.tsx` |
