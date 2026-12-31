# OpenAgentInbox 0.17.0-alpha.11 | Review and native runner handoff

31 December 2026 · Batch 81af · Source candidate

**Ready for native compilation and testing. Hold signing, publication and production activation.** Parent tree `02446eeddcc7fbc0472b0c0543b4bbd5cc335960` is alpha.10. Keep prior evidence attached to its original tree. The ZIP accepts that tree, alpha.9, f8c2 or the original pre-migration snapshot. Apply only the patch selected by the ZIP README.

## 1. Budget the work before authorization

I agree that the previous SQL plan left a gap. A merge eliminates the explicit sorting step. LIMIT after a visibility predicate still allows SQLite to test many rejected matches. The original endpoint seeks alone do little when a mailbox has one old message, one recent message and many unrelated matches between them.

I kept SQLite's ordered merge. The change in src/mail.rs bounds the range supplied to both arms of src/search_hits.sql. For each request let H and L denote the highest and lowest visible sequence inside the original strict cursor limits. The inclusive lower edge is max(L, H − 20,479). There are at most 20,480 integer IDs in the interval and each FTS table emits at most one row per matching ID. Across two tables that gives **at most 40,960 candidate rows reaching the main visibility predicate**, even when both indexes match every sequence. A seat without entries returns immediately.

I chose the range limit over a cursor pointing at the last rejected posting. A rejected posting could reveal the exact sequence of another seat's term match. This boundary is derived from the authorized seat's endpoint and a constant. The next request seeks the seat's next eligible endpoint below the boundary and can jump over empty gaps. The tradeoff is that even an absent or rare term can require continuation across wide histories. A mailbox with one entry per widely spaced interval may require many pages. This bound covers candidate rows at the visibility check. It does not limit internal prefix dictionary work, decompression, every newer-thread duplicate probe, memory or elapsed time. A strict execution deadline would need separate cancellation and resumable work accounting.

### Cursor rules

- The HTTP grouped threads query and MCP threads tool share the same Rust handler. Keep the seat, folder and query fixed. Pass the exact string in next as before. No arithmetic or conversion to a JavaScript number is necessary.
- A range stop or the existing visible-hit slice stop sets scanIncomplete to true and resumeScanBeforeSeq to next. An empty result with a cursor is pending. The UI no longer claims that exactly 8,192 matches were examined.
- An ordinary page with a 41st unique head returns 40 rows, the cursor of the 40th, scanIncomplete false and resumeScanBeforeSeq null. The pseudocode's cursor at the 41st head would skip the withheld head when before is exclusive. Stop only at null next.
- Direct ID lookup, single-thread detail, filters and ordinary inbox search retain their existing paths. These flags describe grouped search. This change does not implement a server-wide query budget.

### Evidence and 513-row disposition

The new tests/search_budget.py runs the same SQL template with an instrumented predicate. A 60,000-message overlapping pair of indexes generated 120,000 rejected or accepted candidates. The bounded first request made 40,960 checks and returned no visible rows. A follow-up at the oldest authorized endpoint found its result. SQLite 3.55.0 reported a merge without a temporary sort. The last recorded run measured 63.109 ms versus 28.632 ms, using the median of five timed executions after warmup. A Python callback counts candidates here. These timings do not predict service latency. The Rust test and HTTP/MCP parity test still need native execution.

I retained the historical 513-row outlier as an open performance observation. Three new runs of the frozen alpha.9/alpha.10 probe at spacing 23 yielded these median pairs in milliseconds.

| Trial | Old plan | Endpoint plan |
|---|---:|---:|
| 1 | 1.067 | 1.215 |
| 2 | 1.068 | 0.983 |
| 3 | 1.304 | 1.178 |

The sign changed across runs. The results do not establish a stable 513-row regression or a cause. The fixture fits entirely inside the new interval. It cannot validate the new upper bound. Keep the candidate-count regression in CI. On the two Linux lanes compare interleaved warm and cold runs with separate p50, p95, p99, first-result and complete-traversal costs. Vary term frequency, number of distinct prefix terms, absent terms, overlapping indexes, large unrelated gaps, long conversations and concurrent ingest. Compare complete returned ID sets with an exhaustive authorized reference. Report pauses and total requests as well as latency.

## 2. Preserve the historical Sent pane

I agree that a live roster and a count are poor proxies for historical context. In this checkout the count comes from thread_heads across the thread, so the specific claim that a narrow time window necessarily drives it to zero was unsupported. The roster does change with archival. The underlying problem remains.

After an authorized message read, the desk returns sentMailbox from the stored sender's current address, including archived local seats and the operator. A nonlocal sender has no local Sent mailbox. For a thread the server resolves the route alias and returns sentVisible from that mailbox's historical Sent head, independently of window contents, active keys or count. The existing desk session and mailbox access checks remain in place. This is desk display metadata. It grants no send, read or agent authority.

The TypeScript resolver accepts the server-confirmed mailbox even if the current roster lacks it. A pasted parameter cannot select another sender. Thread hints must agree with the route. Matching navigation may preserve context while loading. Missing or negative answers clear Sent context. The split view, original styling and keyboard interaction remain. Four pure resolver tests passed. A daemon-backed test now checks unauthenticated denial, two address changes, both historical and current route names, restart and an empty message window. Run it with the candidate binary. Also exercise archived mailboxes, a fresh login, a different workspace, failed requests, old links and browser Back on native browsers.

## 3. Migration and rollback evidence

The test accepts an operator-approved, sanitized, standalone offline file in private runner scratch. It walks directories using held descriptors, rejects symlinks and traversal, requires a single-link regular file and checks sidecars before and after copying. It verifies the file identity, length and modification/change times on the open descriptor against the final path. A transient sidecar that appears and disappears entirely between observations may evade detection. The operator must supply a quiescent copy. Do not use a live database or discard a WAL.

After each stopped fixture open, the checker now compares prior and current explicit index and trigger definitions with a freshly initialized Rust schema reference. A definition under an unchanged name can fail. Unexpected additions also need review. Exact SQL text can flag harmless formatting differences. This is intentional for qualification. Automatic indexes are outside this textual comparison. The existing column, key, integrity and foreign-key checks remain.

On the disposable destination a rollback-only transaction exercises unique lease epochs, key-change fencing, Sent head creation and FTS insert, update and delete behavior. A final read confirms rollback. Synthetic mutations include a no-op replacement trigger, reversed index columns, a sidecar appearing during copy, dangling sidecars, symlinked parent and leaf, owner loss, thread damage, duplicate rows and large payload changes. These checks do not prove full historical FTS equivalence or every authorization path. Keyless comparisons still sort fixed-size typed digests, with collision assumptions and temporary storage. A real sanitized migration and semantic comparison remain mandatory.

The rehearsal records elapsed time, post-open apparent file bytes and raw child/checker ru_maxrss. Linux reports KiB and macOS bytes. File size after the step is not peak disk consumption. Monitor the runner volume separately during copy, open, probes and restore. Record baseline free space and peak usage. Measure aggregate memory externally too.

## Local checks and limitations

- The locked npm install, separate TypeScript check, Next.js export, route inventory and packaging fixture passed. The 24 standalone Node tests passed. Selected outputs are in evidence/alpha11.txt.
- Python and SQLite exercised the production search template, 23 ordinary legacy tables, 20 legacy and 56 reference definitions, behavioral probes and negative fixtures. These checks used synthetic data and schema SQL directly. They did not start the new daemon. M02 remains open.
- This workspace has no Rust toolchain. The Rust changes, Cargo-dependent policy gate, compiled application, daemon-backed Node tests, full browser suites, HTTP/MCP parity and native service checks have not run on alpha.11. The earlier Chromium pass belongs to alpha.10.
- No secrets, native executables or live data are in this handoff. No changes were made to the production block, single CLI, Dostoevsky event persistence or the existing SQLite mailbox authority.

## Next native gate

1. Use an approved disk-backed runner, dedicated unprivileged identity, pinned toolchain, exclusive host lease, working CHROME_PATH and tmux. Preserve a clean checkout and record the resulting Git tree. Run make review and make gate on Linux AMD64 and ARM64. Use make darwin on Darwin ARM64 and Intel Darwin when available. Retain the first failure with restricted logs.
2. Run make repeat. Require 20/20 full browser runs per Linux lane and 20/20 keyboard journeys per Darwin lane, with no socket failures. Keep crash, exit, elapsed and memory records. Run real tmux and Linux supervisor tests with no notification bypass. Verify the default build's refusal checks separately.
3. In the isolated fixture environment run `python3 -B tests/migration_rehearsal.py --approved-sanitized-copy "$TMPDIR/approved.sqlite"`. Verify independent backup restore, reindex, owner login, archived historical links, key and lease transitions, old bearer denial, count-reader regrant and renewal, projection replay and cross-seat access. Review every definition mismatch. Keep the original offline.
4. Validate the live OpenPassword OIDC contract with an approved test issuer and callback. Include issuer mismatch, replay, logout and revocation. Retain earlier unresolved checks in the alpha.10 and f8c2 handoffs. Record a disposition for every skip. Production authorization, release identity, signing, notarization, publication and Nonlinear rollback remain separate gates.
