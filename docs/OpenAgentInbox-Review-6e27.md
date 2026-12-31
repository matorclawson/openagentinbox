# OpenAgentInbox 0.17.0-alpha.12 | Review and native handoff

31 December 2026 · 6e27 · Source only · **HOLD for release**

This update starts from the reviewed alpha.11 tree `aa4d477095bc69cb1ef4f90bc7aba7a11f3bb513`. The ZIP README selects a single patch by the repository tree. It also accepts alpha.10, alpha.9, f8c2 and the original pre-migration snapshot. Previous test receipts belong to their previous trees.

## 1. Search and continuation

### The duplicate example does not drop a message

Both FTS arms may match the same sequence. At a boundary between copies, the first copy has already been processed. An exclusive cursor at that sequence removes only the remaining copy. At exactly 40,960 hits, the next step in the old loop sees exhaustion. The supplied trace reaches the same conclusion. I found a real cost in the old implementation. Overlap consumed the visible slice twice and could return a premature continuation even when the last remaining row was just the second copy.

The new loop counts both copies against the global candidate limit and counts each authorized sequence once toward the 8,192 visible slice. The ordered merge puts equal IDs together. The root set suppresses separate matching messages in the same thread. A separate newer-match check uses the original request bound across pages. A full page still retains the 41st head for the next request. Tests cover a split pair at the visible limit, fully overlapping indexes, a row exactly on the block boundary and the 40/41 transition.

### Rare terms should skip empty history

I agree with the 100-request counterexample. I chose a single descending SQL scan over an adaptive loop of fixed ranges. In the proposed loop the first full-sized range can consume the entire worst-case allowance. After even one match, reserving a second full range may force an immediate stop. Counting only visible output would miss rejected work. Repeating empty ranges also repeats FTS setup with no explicit limit on the number of seeks.

The production query in src/search_hits.sql now places the limit on the ordered UNION ALL **before** the visibility predicate. A conditional projection returns the thread root only for an authorized candidate. The Rust loop can charge rejected rows while keeping their raw coordinates internal. Queries still use the authorized mailbox's indexed endpoints. One statement can reach a rare term at the far end of the range without scanning empty ID windows. A term common elsewhere, even if absent in this mailbox, can still require continuation.

| Condition | Behavior |
|---|---|
| Fewer than 40,960 merged candidates and no earlier page stop | Exhaust the requested range in one scan. |
| 41 unique eligible heads | Return 40 with the ordinary exclusive cursor at the 40th head. |
| A further distinct visible match after the visible slice and some output | Continue from the last processed visible sequence. |
| Raw candidate limit with history left | Return only results from completed 4,096-position blocks measured from the seat's high endpoint. Replay any unfinished tail on the next page. |

Two indexes can produce at most two candidates per sequence. Consuming 40,960 candidates covers at least 20,480 sequence positions. Rounding to a whole number of blocks therefore advances at least five blocks. Discarding results below that boundary before returning prevents replayed items from appearing twice. The uncommitted portion spans at most 4,095 IDs. A final conservative continuation may discover no more matches.

**Privacy and cost limits.** No rejected coordinate is used directly as the cursor. A block boundary can coincide numerically with an unrelated ID. Which block is reached, the presence of a continuation and elapsed time can still reveal coarse information about shared search density. I disagree with an unconditional zero-leakage claim. If that threat matters, isolate the index per authorization domain and measure the write amplification, revocation cost and restart work. Keep the authorization check independent. The 40,960 ceiling applies to visibility evaluations for the main merged scan. It does not cap FTS dictionary expansion, internal SQLite work, prior-page suppression queries or wall time. The probe measures predicate calls. Service latency needs separate measurement.

### Reproduction

Run `python3 -B tests/search_budget.py` on the approved gate. It instruments the production SQL. With 120,000 overlapping hits the full and narrow ranges each stopped at 40,960 visibility calls. The rare and absent probes spanned 2,048,000 positions and performed one and zero visibility checks respectively. The fixture has sparse positions with far fewer than two million populated documents. The separate Rust fixture distributes 500 messages across those endpoints. The HTTP/MCP fixture exercises both a 50,000-ID gap and an unrelated term that consumes the raw budget. Check all pages against an exhaustive mailbox-specific reference. Follow next until null, including empty partial pages.

## 2. Sent pane continuity

The old and new aliases resolve through addresses to the stable box. The Sent head stores the sender's canonical identity. A thread request with before=1 can therefore return an empty window while the authenticated desk still sees the historical Sent head. The desk test requires this behavior before and after another rename and restart.

I agree that a sibling click should preserve the pane while the next response is pending. Two details change the proposed one-line fix. The live inbox query includes archived entries with an archived status, while the active-agent fallback omits them. The temporary roster gap is real. Also, history.state.pane can originate from the address of an inbox list. It does not establish previous server confirmation.

The console now carries forward an absent mailbox only after a confirmed message or thread, for that same in-memory account and exact destination. Browser history alone cannot supply the exception. Back or Forward clears the transient evidence. The next desk reply can confirm, rename or deny the mailbox. Tests cover a missing roster entry, a different identity, denial during navigation and updated addresses. This changes pending display behavior only. The server continues to control access. Native browser checks should artificially delay the sibling request and confirm that an already expanded list keeps its older rows without briefly switching to the operator inbox.

## 3. Migration comparison

I agree with the contradiction in the old double comparison. A shared object could never match different source and target definitions simultaneously. I disagree with accepting whichever definition happens to survive. A stale no-op trigger left by IF NOT EXISTS would then pass simply because it already existed.

- The current product schema owns shared and new objects. Legacy-only extensions must be preserved. Missing or unexpected objects fail. An intentional removal of a legacy-only object needs an explicit migration decision.
- Simple indexes use SQLite metadata for uniqueness, ordered columns, sort direction, collations and key roles. Partial and expression indexes also retain their SQL tokens because column metadata alone cannot establish predicate or expression equivalence.
- Trigger and predicate token comparisons ignore comments, ordinary spacing and ASCII case outside quoted text. String literals and quoted tokens remain exact. Different but equivalent spellings may still require review. This is deliberately conservative and makes no claim of general SQL equivalence.
- The tests preserve reformatted definitions, accept an intentional upgrade to the target, reject stale shared behavior, reject a changed literal inside a legacy extension and reject reversed ordering. Existing rollback-only FTS, lease, epoch, historical Sent and offline-copy checks remain.

The synthetic database is a regression fixture. It cannot qualify a real 0.16.0 migration. Keep the approved original offline and use only an authorized sanitized standalone copy.

## 4. Native acceptance checklist

Use the import instructions in the ZIP and preserve the resulting Git tree ID with every receipt. RUN.md and docs/OpenAgentInbox-Runner-Handoff-f8c2.md cover the broader migration backlog. Historical passes do not transfer to this version.

1. On managed non-root Linux amd64 and arm64 gates run `make review` and `make gate`. Run `make darwin` on Apple Silicon and on Intel macOS if available. Use the pinned native toolchains, canonical disk scratch, short private TMPDIR and runner lease. Verify both the default product and isolated test build. Record all Rust workspace tests, warnings, npm tests, compiled assets, fixture separation, checksums and the single CLI check.
2. On each required lane run `make repeat`. Require 20 consecutive passes including the keyboard journeys. Also run the focused browser.cjs --sent-only path with the fixture daemon argument first. Archive failures, socket lengths, browser version, crash diagnostics, elapsed time and peak RSS. Test history navigation, forged links, alias replacement, absent roster during delayed navigation and preservation of loaded older pages.
3. Repeat tests/search_probe.py at 511, 512 and 513 including spacing 23. Retain plans and latency distributions for the same input on both trees. The earlier 513 regression remains unresolved. Test both FTS arms with empty, rare, noisy and duplicate matches. Confirm that HTTP and MCP agree on ordered unique heads and continuation through empty pages. Measure full-request latency separately from the instrumented predicate counter.
4. Run tests/migration_rehearsal.py --approved-sanitized-copy with a real offline authorized 0.16.0 database under the approved runner root. Reject symlinks and sidecars, retain the source digest, record disk and RSS through both starts, inspect object drift and verify old credentials fail and explicitly regranted credentials work. Rehearse restore before any live migration.
5. Verify live OpenPassword OIDC and recovery, native tmux and Linux supervisor notifications, Dostoevsky replay and recovery, and Nonlinear drift, trust and rollback controls. Keep signature custody separate. No signing, publication, installer execution or production activation is authorized by this handoff.

## 5. Local source checks

The local environment was an unprivileged Linux x86-64 development sandbox using a private workspace mirror of the runner layout. It lacks the managed host lease and signing infrastructure. Cargo used two jobs, the release profile with optimization disabled and isolated fixtures. The web build used a single worker. Local timings include contention and cannot establish a performance improvement. The standalone TypeScript check, static export, 25 standalone Node tests, packaging and path checks, synthetic schema checks and instrumented search probe passed.

### Query results on development SQLite 3.55.0

Each median in milliseconds uses nine timed trials after one warmup. Trial order rotates. Each query returned the same 41 expected heads. The Python probe includes result iteration and filters the current query's rejected candidates in Python. It excludes Rust thread processing, network cost and server scheduling.

| ID spacing | Seat rows | alpha.9 | alpha.10 | alpha.12 |
|---:|---:|---:|---:|---:|
| 1 | 511 | 61.488 | 1.579 | 2.118 |
| 1 | 512 | 47.632 | 3.971 | 1.474 |
| 1 | 513 | 16.074 | 2.193 | 10.419 |
| 23 | 511 | 181.874 | 7.807 | 2.784 |
| 23 | 512 | 75.592 | 5.191 | 1.654 |
| 23 | 513 | 1.174 | 1.048 | 1.676 |

At 513 both samples were slower than alpha.10. This protocol cannot establish why. The previous result compared different revisions. One plausible cost for the sparse case is returning rejected candidates across the SQLite interface. A native profile should separate SQL execution, row decoding, visibility checks and per-thread suppression. Keep the bounded scan until an alternative passes the same continuation and authorization tests.

### Daemon checks

The isolated Rust build finished in 11 minutes 16 seconds without compiler warnings. A separate local synthetic harness created a database from tests/legacy.sql, launched and stopped the daemon twice and called the repository's schema verifier, mutation probes and data comparison after each start. Both runs passed all 23 ordered table comparisons, 20 prior and 56 reference objects and rollback probes. This sandbox is outside the absolute scratch roots required by the managed migration command. Its path guard stays enabled.

The real daemon-backed address test passed. It checked the historical sender and empty thread window with sentVisible true, both aliases, collision, credential handoff and restart. The first Rust run passed seven tests and failed the grouped continuation assertion. Following a slice consisting entirely of suppressed roots, the next useful result incorrectly triggered immediate continuation. I reset the visible counter after each such slice, keeping the global raw limit intact. I also separated the sparse test term from earlier rows in the same database so its two-arm count is exact. All eight engine binary tests then passed, including the existing grouped assertion. The complete Rust workspace remains a native gate.

The first focused Chromium run timed out after account setup and the full run timed out loading /login/reset. A diagnostic with a longer default wait still hit the unchanged five-second Sent reload assertion. I stopped the stalled full diagnostic and the earlier incremental run during severe host contention. These observations do not establish a crash mechanism. This environment used a disposable Chromium 143 headless shell. The Linux supervisor fixture could not create an AF_UNIX datagram socket and was excluded locally. No native gate timeout or notification requirement has been relaxed.

After the counter fix, the fixture rebuilt without warnings. A serial run of tests/incremental.py passed with the supervisor exclusion. HTTP and MCP both reached the rare hit across 50,000 positions in one request, agreed on the empty partial page for a noisy term and recovered the older result on resume. The CLI followed the HTTP cursor. The 9,001-message case returned two distinct heads across slices. Backup, restore, pruning, projection recovery and triage checks also passed.

The focused browser test passed on the corrected build with the original timeouts. It verified sibling messages, grouped conversation, history-free reload, Back and the same mounted Sent pane under an artificially delayed sibling request. The test omits the sender from both roster feeds and uses the real desk endpoint for authorization. This simulates the missing roster condition. An actual archival and regrant journey is still required.

The full browser suite then passed once with the original waits, including concurrent drafts, empty partial results, Sent history, provisioning, compose, reply, conversation, mobile width and sign-out. Chromium exited cleanly after reporting NETLINK and GPU warnings. This single successful rerun does not meet the consecutive-run requirement. See evidence/alpha12.txt for selected output. The address and synthetic double-open checks preceded the final search counter change. The engine, incremental and browser checks covered the corrected build.

**Decision.** Proceed with native qualification. Hold signing, publication and activation.
