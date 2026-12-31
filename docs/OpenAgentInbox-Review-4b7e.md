# OpenAgentInbox 0.17.0-alpha.10 | Review and runner handoff

31 December 2026 · Batch 4b7e · Source only · **HOLD for signing and activation**

The input is alpha.9 tree `e3bf4bc10dfcf1f6fc0a780d72417e0f9f1b67bb`. The ZIP README selects exactly one patch for alpha.9, f8c2 or the initial pre-migration source. Keep the prior qualification packets as historical evidence. No deployed installation, service account, host setting or live mailbox was changed.

## Decisions on the six findings

### 1. Browser process and socket failures

I removed both Linux single-process and no-zygote arguments in the JavaScript and Python launchers. The Linux fixture retains the shared-memory workaround and operates without Chromium sandboxing inside an isolated runner. Do not point it at production data. Both launchers now enable Playwright browser-process diagnostics before loading the driver. Retain stderr, process exit and renderer crash events in restricted runner logs. Process diagnostics can show private paths or browser console messages. Do not publish these logs wholesale.

I disagree with declaring the cause proven. The earlier error only establishes a closed target. We have no matching fatal assertion, system memory kill record or controlled repeated A/B showing which component exited. A signal by itself does not identify who sent it. Preserve OS or micro-VM memory records alongside browser output. A successful multiprocess run would make the new configuration preferable without proving the earlier failure mechanism.

The prior JavaScript launcher already passed fixtureEnv into chromium.launch. HOME was the fixture directory, TMPDIR was the shorter parent, and the script supplied no explicit user-data-dir. The real standalone risk is an inherited long scratch path. Both suites now reject a missing, relative or over-budget TMPDIR before launching Chromium. The portable budget is 103 bytes including a 64-byte suffix reserve. The native controller still checks the disk, account and lease. The length check alone cannot certify any host.

### 2. Sparse search and the 512/513 boundary

I agree that a correlated MATCH for every seat row can repeat expensive prefix work. The 513-row probe correctly counted up to the threshold. The issue was the sudden plan change, with up to two new MATCH evaluations per candidate below it. I removed that switch. Indexed seeks find the highest and lowest visible sequence inside the strict user cursor bounds. An empty range returns immediately. Both full-text arms now use those inclusive endpoints and the existing per-hit authorization predicate. The original cursor stays in force for thread suppression across pages.

I disagree that UNION ALL must sort all hits. EXPLAIN QUERY PLAN on SQLite 3.55.0 returned MERGE (UNION ALL) and two ordered FTS5 virtual scans for both the old large-folder SQL and the revised SQL. Neither needed a temporary ordering tree. Adding a second Rust merge would duplicate work here. The Rust regression checks the linked SQLite plan and both threshold sizes. Recheck the plan on SQLite upgrades, including any changes to the diagnostic wording. The 41-head stop, 8,192-hit slice and five-slice ceiling remain. This bounds visible candidates, while prefix expansion, unrelated postings between the endpoints and continuation probes can still cost more. A global two-cursor merge has that same limitation.

**Development experiment.** In-memory SQLite, 12,000 messages with distinct roots, 12 status terms, every third posting in the overflow index, prefix `"sta"*`. Fetch the first 41 visible rows and assert all expected sequence numbers. Include the old threshold probe or the two new endpoint seeks. One warmup and seven paired runs per cell. These medians cover SQL to first page only, excluding HTTP, message hydration and cross-page suppression. Other build work was running.

| Visible row spacing | Seat size | alpha.9 ms | alpha.10 ms |
|---|---:|---:|---:|
| Every row | 512 | 21.077 | 1.102 |
| Every row | 513 | 2.485 | 1.033 |
| Every 23rd | 512 | 33.167 | 1.258 |
| Every 23rd | 513 | 2.226 | 1.175 |

Test broader distributions and no-match cases on native hosts. If interleaving dominates, compare seat-aware postings with the storage, write and revocation costs of a second index. Authorization must remain independent.

### 3. Managed credentials

A managed seat now stores a unique non-null `managed:<uuid>` marker outside the hexadecimal digest format. Creation and managed rotation return no static bearer. First conversion still requires explicit `authMode=lease_only`. It replaces the old digest before issuing a lease, as does the next lease on an older managed seat with a digest. Renewing a marked seat leaves its marker untouched. Rotation changes the marker and fences the active lease. Revocation still uses NULL. The epoch-zero policy row remains.

This removes a real downgrade risk for a converted static credential whose original bearer may still be known. The previously discarded random token at fresh creation was a different exposure. No evidence showed a caller had it. The old digest is now absent after conversion, so the former token receives 401. A valid lease without the requested scope still receives 403. Callers should reacquire authorization on 401 and avoid retrying a forbidden operation unchanged.

**Operational consequence.** The existing key triggers remove count-reader permission, clear lease secrets, invalidate onboarding verification and advance live state. Review and regrant necessary access after conversion or the first legacy migration. There is no group_senders trigger in this tree. I did not silently rotate all historical seats on startup. Before any downgrade drill, inventory active managed seats still storing digests, explicitly renew or rotate each, and verify all markers and grants. Do not run a legacy daemon against the live data. The marker protects a reader that compares a hashed bearer to the key. It cannot guarantee general rollback compatibility or protect old backups.

### 4. Sent context and renamed seats

The shared TypeScript resolver checks active roster entries and the operator. On message links it derives the Sent mailbox from the loaded message sender and maps an original identity to its current address. A stale, duplicated or forged parameter cannot choose a different sender. A pending request can retain a validated matching navigation context to preserve older rows. A pasted hint alone cannot choose that pending pane. Threads must match the route mailbox and lose Sent context when the returned sent count is zero. The existing layout, visual styles, mobile navigation and split pane remain intact.

This is display context only. The server still authenticates the session and determines message access. Tests cover a real recipient substituted as sender, a nonexistent mailbox, duplicate parameters, external and archived senders, renamed addresses, a mismatched thread and Back after a history-free reload.

### 5. Migration rehearsal and large payloads

The comparator uses SQLite table_list to discover every ordinary table in the original file and excludes SQLite internals, virtual tables and their shadows by metadata. It requires owner, agents, messages, deliveries and operations. It also checks thread_members, thread_heads, seat_state, told and any extension tables when present. A legitimate ordinary name containing “fts” is retained. The original fixture contains 23 ordinary tables. The previous fixed list checked 15. The current fixture already creates email and archive tables whether populated or empty. Absence of those tables in real 0.16 files remains unproven. Comparison tolerates absent optional tables, while the engine can still reject schemas missing required startup structures.

For compatible primary keys the checker streams the old columns in indexed order on both sides and compares values and storage classes. It rejects missing tables, dropped columns and changed primary keys. No full payload grouping or hex expansion is necessary. For keyless, nullable-key-with-NULL or sorting plans, it compares ordered typed SHA-256 row digests with multiplicity. This fallback can spill fixed-size digests to disk and depends on digest equality. Direct comparison requires memory for the current pair of rows. The copy, integrity passes and full payload reads still cost disk and time. A keyed join alone would miss additions without a reverse check. No constant-disk claim applies to the entire rehearsal.

### 6. Runner memory

The supplied Cargo.toml has no release profile enabling fat LTO or a single codegen unit. I disagree with assigning the earlier kill to those settings or predicting fixed savings from ThinLTO. Introducing a new LTO policy would change the build under test. The native gate now limits Cargo to one concurrent job and reports elapsed time plus cumulative child maximum RSS after each command, including failures. The latter is a high-water indicator across completed children. It cannot measure aggregate simultaneous memory. Record peak VM or cgroup usage, memory events, swap pressure and host limits separately. Compare identical clean builds before changing release optimization.

## Verification on this source

Development checks ran under an unprivileged account in a Linux x86-64 workspace with disk-backed runner directories mirrored under scratch. This was outside the managed native gate. Cargo used the locked release profile with optimization level 0 and one job. TypeScript was checked separately with a bounded Node heap before the single-worker Next.js export. The first Cargo build overlapped a refreshed web export and failed on replaced hashed files. The subsequent serialized build succeeded. Run the web export to completion before compiling Rust.

| Check | Result |
|---|---|
| TypeScript, static export, route inventory, packaging and policy | Passed |
| Default activation refusal | 22/22 tested commands blocked |
| Rust application package | 6 unit tests including linked SQLite plan and continuation passed. Config conflict and batch integration checks passed. The real tmux integration failed to spawn tmux, which is absent here. |
| Node tests, serial | 40 passed, 0 failed, one historical OpenPassword test skipped without its external checkout |
| Python unified, resilience and triage | Passed including managed marker rotation, legacy upgrade, grant effects and 200-recipient parity |
| Migration | Synthetic service start and reopen passed, 23/23 direct comparisons on each open. Comparator mutation tests passed including a 1 MiB payload. No approved real snapshot was supplied. |
| Incremental backup and search | The sandbox denied an AF_UNIX datagram socket. The diagnostic rerun with OAI_SKIP_NOTIFY_FIXTURE=1 passed backup, restore, projection and 9,001-message continuation. Linux supervisor notification remains unverified. |
| Python journey | All 14 reported checks passed, including keyboard focus, recovery and Dostoevsky replay |
| JavaScript browser | Focused Sent and full suite each passed once. The full run crossed mail setup, draft conflicts, search, Sent, mobile width and logout. Browser exited with code 0 and no signal. |

The provided Chromium launcher lacked its executable. I used an isolated Chromium 143 headless fixture from the @sparticuz/chromium 143.0.4 test package, outside the repository. The first Node attempt preceded the daemon build. A short symlink to scratch also caused database opens to fail in earlier attempts. Browser fixtures now resolve the database home to a physical directory and keep socket paths short. The successful Node run used the physical directory. Chromium logged a restricted NETLINK socket warning. Test binaries, browser dependencies, raw logs, credentials and host-specific scratch are excluded from the kit.

For reproducibility, run `python3 -B tests/search_probe.py` with FTS5. This standalone probe freezes the compared SQL. Four additional trials showed variability. At spacing 23 and size 513, one run regressed from 3.917 to 5.144 ms. The other three pairs were 0.810 to 0.729, 0.918 to 0.899 and 0.751 to 0.640 ms. At 512 rows all four showed a reduction. Do not extrapolate a universal latency improvement. See evidence/alpha10.txt for selected outputs.

## Required native return

1. Verify the chosen input tree, staged tree and tracked hashes. Record the commit and clean status before and after each suite. Keep logs outside the checkout.
2. Use the approved runner identities, pinned tools, exclusive controller lease and private on-disk scratch. Supply a working absolute CHROME_PATH and tmux. Leave OAI_SKIP_NOTIFY_FIXTURE unset. No unsigned test executable belongs on an enterprise or production host.
3. On native Linux x86-64 and ARM64 run make review and make gate. On native Darwin ARM64 and x86-64 run make review and make darwin. Report a missing host as blocked. Keep the first failure and collect browser process, sandbox and memory evidence.
4. Run make repeat on each lane. Require 20 consecutive full JavaScript browser passes per Linux lane and 20 consecutive Python browser journeys per Darwin lane. Verify the socket budget, fresh copied links, account switching, sender renames, archive, cross-seat visibility and active row focus. Include real tmux and Linux notification results.
5. In the isolated fixture run `python3 -B tests/migration_rehearsal.py --approved-sanitized-copy "$TMPDIR/approved.sqlite"` on a standalone offline sanitized copy with no journal or WAL. Record free disk, peak usage and time. Independently validate operator access, indexes, receipts, thread roots, backup restoration and downgrade behavior on disposable copies. Compare heavily interleaved mailboxes, long threads and concurrent ingestion. Verify first lease, old bearer rejection, revoked seats and regrant workflows.
6. Carry forward the unresolved f8c2 and alpha.9 release checklist, including OpenPassword interoperability, real provider and recovery tests, upstream Dostoevsky coverage, production authorization, final artifact identity and Nonlinear rollback. Native signing, notarization and publication require separate approval and evidence. This kit contains no production unlock.
