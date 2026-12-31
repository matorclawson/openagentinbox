# OpenAgentInbox 0.17.0-alpha.9 · Review and native rerun instructions

**30 December 2026 · Batch 9d41 · HOLD for signing, publication and production**

This update targets draft PR 156 at commit 4774a49debbe4e4436ea317d9aeb87c52e43e7b3, Git tree 28baa1f0f77e4200de077317dc0a08574047c6ad. The ZIP also supports the original pre-migration snapshot. Apply exactly one patch. The three follow-up ideas in the supplied records patch are incorporated here. Do not apply them again. The council records patch, private proof logs and screenshot are outside the product tree.

## Evidence from f8c2

I recalculated the SHA-256 of every artifact referenced by the four supplied proof packets. All references matched, including the eleven in revision 4. This checks consistency of the supplied bytes. It does not establish runner identity or signatures. Revision 4 supersedes the earlier reports. It records one temporarily dirty checkout caused by a screenshot. No tracked change was reported.

| Native lane | Original run | Follow-up diagnostics only |
| --- | --- | --- |
| Linux ARM64 | Failed at the cross-repository test | 306 Rust passes, one failure, one ignored. Chromium socket too long. One Sent reload failure with shorter scratch. |
| Linux AMD64 | Failed at the same test | 306 Rust passes, one failure, one ignored. Chromium socket too long in diagnostics. The original gate had not reached Chromium. |
| Darwin ARM64 | Failed at the same test in a stage script | 305 Rust passes, two failures, one ignored. tmux passed once with shorter scratch. Linux path expectation failed. Keyboard journey failed in three repeats. |
| Darwin AMD64 | No Intel host | Blocked. Emulation cannot establish native coverage. |

The submitted diagnostics reported 37 Node passes and one skip per lane. Read contracts were 5/5. Applicable v3 counts were 43/43 on each Linux host and 42/42 on Darwin. Preserve the original gate failures. These results do not qualify the revised tree.

## Decisions on the review

### 1. Test and release identity

I agree that the current test executable cannot qualify a production executable. The approved scope is source-only with activation blocked. I disagree with introducing an environment-controlled runtime unlock. A caller can choose an owner-only directory and a loopback listener. Those properties do not establish a trusted test boundary. An authorized production seal also needs agreed contents, verification, revocation, host identity and rollback rules. No such signed host contract was supplied.

The default and isolated-fixtures builds remain distinct. The gate moves the default executable into a separate directory after its refusal checks. The fixture can no longer silently replace that saved file. Neither file is a signing input. The single installed CLI remains openagentinbox. A future production candidate should be built once under a reviewed host authorization model, exercised on an isolated but genuinely provisioned test profile and then tested again after signing. Apple signing changes executable bytes. Record pre-sign and post-sign digests and the relationship between them. Claim exact digest identity only for tests on the final signed bytes. There is no third production feature in this patch.

**Trust key.** The release verifier opens the key with the existing no-follow, nonblocking regular-file helper. It checks root ownership and mode on that descriptor, then reads a bounded PEM through the same descriptor. This removes the second path lookup. The host still owns the trust directory, provisioning and rotation. I adopted the supplied 0.16.0 changelog date as a maintainer correction. It supplies no independent release evidence.

### 2. Lease-only access and recovery

I agree that testing an ordinary lease must not silently retire a durable credential. The first conversion now requires an explicit operator decision. A missing confirmation returns 409 before the transition. A newly managed seat returns its mailbox identity and mode without a durable bearer. Existing leased seats remain fenced. Operator overview exposes the mode.

| Operator action | JSON on standard input | Effect |
| --- | --- | --- |
| create | `{"name":"research","authMode":"lease_only"}` | Managed at creation. No static credential returned. |
| create | `{"name":"research"}` | Static mode for compatibility. |
| lease | `{"seat":"research","runtime":"session-01","scopes":1,"ttl":900,"authMode":"lease_only"}` | Explicit conversion if needed. Issues the next scoped credential. |

Use these actions only in the isolated fixture under openagentinbox operator. A nonauthenticating epoch-zero marker records managed enrollment with no secret, no permissions and no validity. That preserves the older reader's rule that any recorded epoch fences the static key. The first usable epoch is one. Existing historical leases require no rewrite. The agent table retains an internal key hash for the existing active-seat predicate. No corresponding usable token is returned for managed creation or rotation. Protect old reader versions that lack lease support from this data.

I disagree with reactivating a static bearer when the supervisor goes away. An expired lease should not grant a copied old token fresh access. The operator can issue a replacement lease with a higher epoch without rotating the seat key or resetting grants. A dedicated short-lived recovery grant with approval and audit is a future enhancement. There is no automatic conversion back to static mode.

### 3. Storage, projection and backups

**Dostoevsky stays in use.** SQLite still owns transactional mailbox data and FTS5. Dostoevsky stores the persistent delivery and receipt events. Keep that boundary until a replacement passes equivalent recovery, permission, search and fan-out tests. The supplied timing differences warrant investigation. Whole-suite elapsed times across dissimilar hosts cannot isolate APFS barriers or predict mailbox throughput. Profile sync counts, bytes, per-operation latency, CPU scheduling and actual publish batches on each host. A fixed maximum batch size alone gives no throughput guarantee.

I disagree with deleting acknowledged projection rows solely by age or after sealing the current backup. The projection table is also a seat-to-offset index and rebuild source. A signed SQL inventory does not demonstrate restoration of an independently checkpointed event prefix. Removing these rows now could break historical cursors and replay. Overview adds a bounded sample of the oldest 32 pending sequence and seat pairs. This exposes lag without scanning all pending rows. It does not bound total storage or isolate a stuck physical partition.

Before compaction, design a signed event checkpoint that binds the partition generation, verified event segment digests, seat cursor map and durable high-water marks to a consistent mailbox snapshot. Restore it on a clean host, replay only the suffix and compare every old cursor. Then reclaim an acknowledged prefix under retention and reader fences. A shared hung writer still needs external supervision. Do not allow a second writer on the same partition.

**No custom SQLite VFS in this revision.** A write callback receives file offsets, not a guarantee of ordered, final, once-only blocks. An image can be restarted, truncated or rewritten. Discarding earlier windows can produce stale blocks. A WAL-only reader also needs a consistent base, committed frame boundaries, generation checks and protection against reset and checkpoint races. Even an in-memory hashing pass touches the full image. Retained object writes, read bandwidth, temporary disk and peak memory are different metrics. The current verified full temporary copy remains. Prototype a random-access copy-on-write destination or a pinned WAL reader separately and prove equality under concurrent writes, crashes and low disk before replacing it.

### 4. Search

I removed the timing-dependent pagination decision. Pages use at most five slices of 8,192 visible hits. The next slice is entered only while no head has been emitted. A bounded lookahead distinguishes exhaustion. Continue with next whenever scanIncomplete is true, including empty pages. The MCP threads schema now accepts q and tells callers to follow continuation. This fixes a schema gap independent of the HTTP query handler.

For small folders the query first checks at most 513 indexed seat memberships within the requested range. At most 512 memberships selects a seat-first plan with row-ID probes against both full-text indexes. Larger folders keep the posting-first path. This threshold is a starting heuristic. The candidate budget cannot bound all global SQLite postings or elapsed time. I would measure sparse and dense distributions before paying the extra write, migration and revocation cost of seat tokens in every indexed document. Authorization remains an independent check. Test the 512/513 boundary, large unrelated traffic, changes between pages and no duplicated or lost roots.

### 5. Runner failures and corrections

| Finding | Implementation and remaining proof |
| --- | --- |
| Vendored workspace | Keep both real crates in the workspace and their lockfile coverage. The EMBEDDED marker selects an explicit two-crate layout assertion. Unexpected or partially present siblings fail. The original upstream sibling lint, including its greater-than-80 assertion, remains for a complete checkout without that marker. The node and parser tests still run. This is a scoped distribution test, not a pass of the absent upstream source lint. Require that evidence from the matching upstream tree. |
| Socket paths | Reject the proposed general-purpose temporary directory. The gate uses private short roots under /srv/ac.zeo/runners or /Users/Shared/ac.zeo. It reserves 64 bytes for socket suffixes and checks encoded length against 103. Chromium uses the gate scratch directly, separate from the browser home. tmux uses the dedicated short socket directory when set. Screenshots default to scratch. Test actual generated paths and native filesystem behavior. |
| Darwin gate | make gate detects the native host. make darwin requires macOS. The gate checks the dedicated account, recognized source root, pinned tools, disk and an exclusive host lease. Darwin uses APFS metadata and requires the outer controller lease. The unified test expects Darwin command and state paths and creates the legacy input parent independently. Native execution is pending. |
| Keyboard | The Inbox button lives inside the sidebar. The previous handler refused all sidebar targets. That is a concrete failure path when a click leaves focus there. The new handler permits the current navigation button, keeps editing, menu, switcher and dialog protections and installs before paint. The test deliberately focuses Inbox, presses j once, waits for visible row focus and emits safe diagnostics on failure. The original trace contains no active-element capture, so macOS causation is still unproven. |
| Sent pane | The previous code already stored the pane in history.state. The image establishes a wrong pane, without proving a request completion order. Sent navigation now carries sentBy as a context parameter on message and conversation permalinks. The address takes precedence over missing history and is preserved across sibling clicks. It grants no permissions. The test clears history state before reload and checks Back. Open copied links, switch accounts, and verify both authorized and unauthorized IDs. |
| Python startup | A shared launcher creates a new nonce for each start, checks product and instance on loopback, rejects redirects and foreign replies, checks child exit and cleans up failures. A port can still be taken between selection and bind. That becomes a failed run rather than an accepted foreign listener. Inherited sockets would eliminate the remaining bind window. |
| Flake qualification | make repeat runs the managed suite with 20 iterations of the affected browser test for that platform. An early failure stops the run and must be preserved. Full native repetition remains outstanding. |

### 6. Self-hosting, missing routes and versioning

Set OPENPASSWORD_ORIGIN explicitly to a canonical HTTPS origin without a trailing slash. Both endpoints must share that origin. The issuer claim, principal identity and recovery link use the configured origin. OPENPASSWORD_APP supplies the OIDC client ID and expected audience. OPENPASSWORD_AUTHORIZATION_ENDPOINT, OPENPASSWORD_TOKEN_ENDPOINT, OPENPASSWORD_KID, OPENPASSWORD_ED25519_X and INBOX_ORIGIN remain required. The pinned public key stays explicit. No issuer is silently selected. Changing issuer does not relink accounts by email.

The old Node test skips because OPENPASSWORD_SOURCE is missing, and it imports a historical delegation service. A configurable OIDC origin alone cannot satisfy an older consent, delegation and upstream logout contract. Keep the skipped result visible. Test the current protocol separately using a staged HTTPS issuer and approved callback. No private key or provider secret belongs in a repository.

The four managed DNS, activation, primary-domain and sender-policy actions are disabled by explicit setup capabilities. The original planner, settings structure and address controls remain. The backend already returned edge=false and relay=false, so the claim that every fresh workspace could click all four actions was too broad. Capability checks cover existing plans too. The six missing methods, including peer discovery and wake-problem reporting, remain unimplemented. Remote peer trust and a managed mail edge need their own authority and authorization tests.

All product Cargo packages inherit 0.17.0-alpha.9. VERSION and both npm version fields agree. The two vendored crates retain their independent identity. The policy script checks consistency. The verifier uses the semver crate for precedence including alpha.8, alpha.9, alpha.10 and stable. The artifact profile limits identifiers to 48 bytes and excludes build metadata to avoid multiple names at equal precedence. This is a constrained release profile. The update UI handles prerelease links. The verifier does not authorize upgrades or enforce host anti-rollback policy. Nonlinear must independently agree on the grammar before publication.
## Local verification of alpha.9

These are development checks on Linux x86-64 in a workspace mirror. See evidence/alpha9.txt for selected results. They carry no release authority.

- The locked offline workspace check covered all targets with isolated-fixtures. An optimized test build was killed. For local execution I reduced the product package's release optimization to zero and used one build job. Six engine tests, two update tests and three vendored line-limit tests passed. The default build refused all 22 tested operational entries.
- TypeScript and the web build passed after earlier resource failures. I capped Node memory, checked types separately and used a single build worker. The Node suite reported 37 passes and one skip for the absent OpenPassword checkout.
- Unified, resilience, triage and incremental checks passed with the local notification fixture bypass enabled. There is no new native tmux proof. The Python journey passed all 14 reported checks, including keyboard focus and Dostoevsky recovery. The synthetic migration preserved original column values across 15 tables on both opens. An approved real database remains outstanding.
- **Full browser suite remains red.** Chromium closed during longer runs, including a roster preview and navigation to /mail-setup after the continuation test. The cause remains open. The focused Sent test passed separately. It covers siblings, grouped threads, reload without history state and Back. Do not count that as a full run.

## Local runner sequence

1. Follow the ZIP README in a clean repository. Verify the resulting tree and SHA256SUMS. Record the new commit, host profile, architecture, tool versions, fixture flags, lease and working tree status. Use the f8c2 handoff for scenario details only.
2. Run native Linux x86-64 and ARM64 as ac-zeo-runner under /srv/ac.zeo/runners/ and Darwin ARM64 and Intel as ac-zeo-gate under /Users/Shared/ac.zeo/. Use pinned tools and the outer controller lease. Let the gate own host.lock. Obtain approved isolated execution on Darwin before running fixtures. Never run an unsigned fixture on an enterprise host. Leave OAI_SKIP_NOTIFY_FIXTURE unset and supply the approved CHROME_PATH.
3. Run make review, then make gate on Linux or make darwin on macOS. Keep all unmodified logs. Check native socket lengths, tmux, command paths, migration, default denials, route inventory and package contents. Preserve browser exit status, crash reports, memory pressure, navigation and focus diagnostics without mailbox content. For isolated triage run `node web/tests/browser.cjs "$INBOX_DAEMON" --sent-only` with the gate environment.
4. Run make repeat for 20 full browser iterations on each Linux lane and 20 keyboard journeys on each Darwin lane. Record each result. Require zero failures, no unexpected skips, unchanged checkout and passing full gates. Keep Intel Darwin blocked until native hardware is available.
5. In the isolated fixture environment run `python3 -B tests/migration_rehearsal.py --approved-sanitized-copy "$TMPDIR/approved.sqlite"` on a consistent, credential-free, standalone approved copy with no outstanding WAL. Keep the original offline. Complete M02 semantic, backup, restore and rollback comparisons independently. Validate current OpenPassword integration, upstream Dostoevsky tests and provider scenarios with separate authorized fixtures.
6. Return evidence with digests and any deviations. Resolve the production build, identity, deployment and recovery gates before requesting signing. No activation, publication, signing, notarization or live external delivery was attempted.
