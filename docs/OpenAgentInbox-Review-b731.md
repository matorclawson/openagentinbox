# OpenAgentInbox 0.17.0-alpha.13 · b731

31 December 2026 · Source only · **Ready for native qualification. Release on hold.**

This review starts from alpha.12 tree `eb0a3a99461310e7a8ec151225a96e6ab9dda16c`. The ZIP README selects one patch by tracked Git tree. Use the original patch for a clean copy of the pre-migration Go tree. The other five patches start from f8c2 or alpha.9 through alpha.12. The checksum index covers source and evidence. It provides no release authority.

## 1. What changed and where I disagree

### Search order and first-page work

I agree with the portability finding and reproduced it locally. SQLite 3.46.1 accepted the ordered two-way FTS5 merge and then sorted its projected output again. Seeing MERGE in the plan alone missed this second step. SQLite 3.55.0 streamed the same statement. I removed only the final outer ORDER BY. The inner descending order, LIMIT 40960 and OFFSET 0 remain. That preserves the candidate budget ahead of mailbox visibility checks. The projection contains only authorized roots or null.

The instrumented test requests the first 41 raw rows of 120,000 overlapping matches. Python steps one row ahead on both tested builds. Counts below include that lookahead.

| Python SQLite | alpha.12 outer sort | alpha.12 visibility calls | alpha.13 outer sort | alpha.13 visibility calls |
|---|---|---:|---|---:|
| 3.46.1 | Yes | 40,960 | No | 42 |
| 3.55.0 | No | 42 | No | 42 |

The revised query also produced the exact descending sequence of 40,960 rows on full and narrow scans, including both copies of each candidate. Rare and absent probes still required one statement across 2,048,000 positions. These checks measure the main candidate stream. Prefix dictionary expansion, internal FTS work and suppression of threads returned earlier have separate costs.

I disagree with three stronger conclusions.

- **Cause of the earlier 10.419 ms sample.** This experiment isolates the outer sort on one older build. It supplies no evidence that OFFSET 0 alone caused the earlier sample. The earlier Python runtime was 3.55.0. Contention is plausible. Confirming it requires scheduler and resource traces from that run. No universal SQLite version cutoff follows from testing two builds.
- **Ordering guarantee.** The inner order determines the limited set. SQL provides no general guarantee that an unordered outer projection preserves it. The implementation relies on the tested SQLite co-routine plan. The Python check verifies the complete bounded sequence, the Rust test checks each stepped candidate and the sort counter, and production fails on an observed increase or a row below the lower bound. That guard cannot prove the absence of unseen rows. Requalify every SQLite upgrade. If the plan changes, use two explicitly ordered cursors merged by Rust with the same global candidate charge and continuation semantics.
- **Cost per rejection.** No measurement here establishes 40 ns per Rust rejection. With one matching message every 23 positions and an eligible hit at the high endpoint, 41 visible results require 1 + 40 × 23 = 921 candidates, of which 880 are rejected. The new Rust test checks this directly as well as 41 dense candidates at seat sizes 511, 512 and 513. It records VM steps separately from timing. Neither this synthetic distribution nor the Python adapter establishes production p95 latency.

### Continuation and the proposed starvation case

I agree with the attachment's final correction. A counterexample was not established. With two rowid streams, 40,960 candidates occupy at least 20,480 distinct positions. Rounding down the covered distance to whole blocks of 4,096 always advances five or more blocks. The unfinished tail is replayed. A normal full page instead continues from the 40th authorized head and leaves the 41st available. Rejected positions remain internal, although timing and the presence of continuation can reveal coarse density. I kept the cursor contract.

### Rapid navigation in historical Sent

The two-click race is real. The first selection clears the loaded row while the second request is pending. The next click can now inherit confirmation for the current account object, exact path and same mailbox. An error, replacement navigation, Back or Forward, a different account or an answered denial breaks that chain. A URL alone cannot create this fallback. The server still authorizes every read.

The browser test creates three messages, omits the sender from both roster feeds, holds the next two requests and returns the newest response first. It checks the original DOM node remains mounted, the third URL and current row survive, and the reader displays the third heading after the late response. Roster omission simulates one symptom of archival. Actual archival, regrant and keyboard journeys remain native checks. The visual design is unchanged.

### Migration and quoted names

I agree that differences such as a quoted column in a partial-index predicate can produce a manual hold. I kept that behavior. A token-only comparator cannot resolve every double-quoted token against the original schema. Blindly folding quoted text risks accepting changed behavior. Simple indexes still use SQLite metadata. For opaque definitions, the mismatch now distinguishes missing, extra and changed object names while omitting the SQL and its literals. Review the stored definitions and run rollback-only behavioral probes on the approved offline copy. Introduce narrowly tested exceptions only if the real snapshot establishes a need.

The managed gate now accepts an explicit offline snapshot path. It stages the file under the private randomized job directory, checks for path aliases, links, sidecars and source drift, rehearses on a separate copy and checks the reference digest again. The synthetic staging test checks byte identity and cleanup. Missing input produces an explicit pending status. A synthetic pass cannot close M02.

## 2. Evidence and limits

Development environment on Linux x86-64, non-root workspace runner mirror, three Cargo jobs, release profile with optimization disabled, isolated fixtures and a one-worker web export after separate type checking. No managed lease or signed artifacts. The project still has one Rust CLI, the TypeScript console, a Dostoevsky event stream and SQLite transactional state with native C code. There is no claim that SQLite has been replaced.

The benchmark rotated four query variants, discarded the first rotation and recorded medians over twelve trials. The 513-row measurements below are milliseconds from a shared development host during the web build. The evidence file includes 511 and 512. Every iteration checked the ordered 41 results.

| SQLite | Spacing | alpha.9 | alpha.10 | alpha.12 | alpha.13 |
|---|---:|---:|---:|---:|---:|
| 3.46.1 | 1 | 17.517 | 3.324 | 2.668 | 5.926 |
| 3.46.1 | 23 | 3.234 | 6.469 | 37.707 | 7.244 |
| 3.55.0 | 1 | 3.451 | 1.834 | 1.995 | 1.681 |
| 3.55.0 | 23 | 5.996 | 1.760 | 7.010 | 8.075 |

The sort and the wasted authorization calls are resolved on the tested versions. Latency is mixed. In particular the sparse 3.55.0 median grew relative to both alpha.12 and alpha.10. Keep that investigation open. Repeat with pinned CPU, no parallel build, recorded host load, matching datasets, native counters and end-to-end latency distributions. Cross-version timings confound the two Python runtimes. Use paired comparisons within each runtime.

## 3. Local runner handoff

No remote jobs were dispatched. The workspace has no connected managed runner, approved 0.16.0 snapshot or release custody. Use the existing controller to select tests-04 and tests-06 by observed native Linux architecture and ENG-UK for native Apple Silicon. Verify actual host architecture, profile, pinned toolchains, non-root account, native tmux, private scratch, host lease, short socket path and browser executable. Run Intel macOS additionally where available.

From an imported clean tree, reserve a private evidence directory outside the checkout under the managed runner root. Have the controller set RECEIPTS to its absolute path and CHROME_PATH to the pinned browser. Use a fresh directory for each attempt. Capture failures before any retry. Keep the original logs private.

```bash
set -eu
umask 077
: "${RECEIPTS:?private evidence directory required}" "${CHROME_PATH:?managed browser required}"
test -z "$(git status --porcelain)"
(
  git rev-parse 'HEAD^{tree}'
  uname -sm
  python3 -c 'import sqlite3,sys; print(sys.version, sqlite3.sqlite_version)'
  rustc -V
  cargo -V
  node -v
  npm -v
  python3 -B - <<'PY'
import hashlib, pathlib
for line in pathlib.Path("SHA256SUMS").read_text().splitlines():
    digest, name = line.split("  ", 1)
    if hashlib.sha256(pathlib.Path(name).read_bytes()).hexdigest() != digest:
        raise SystemExit("source checksum mismatch " + name)
PY
) >"$RECEIPTS/identity.log" 2>&1
args=(--repeat)
if [ "$(uname -s)" = Darwin ]; then args+=(--darwin); fi
if [ -n "${APPROVED_COPY:-}" ]; then args+=(--approved-sanitized-copy "$APPROVED_COPY"); fi
status=0
python3 -B scripts/gate.py "${args[@]}" >"$RECEIPTS/gate.log" 2>&1 || status=$?
printf '%s\n' "$status" >"$RECEIPTS/exit-code"
exit "$status"
```

Use APPROVED_COPY only on the designated migration lane. Supply an absolute path to a single-link, sanitized, offline, sidecar-free file under the same approved runner root, outside the checkout. Compare its independently recorded SHA-256 to the operator-supplied M02 line. Retain disk, RSS, both opens, object comparisons, epoch and FTS probes, and restore results. Upgrading does not revoke anything by itself. An active 0.16.0 agent credential keeps working until that seat is rotated, and a seat revoked before the upgrade stays refused. Revoking in bulk and rotating each seat are manual operator steps. Separately demonstrate that a revoked legacy credential is refused, that a rotated one is refused, and that explicit regrant and recovery succeed. Keep database bytes and credentials out of the returned logs.

### Acceptance and open work

- Each Linux architecture must pass 20 consecutive full Chromium runs. Darwin must pass 20 keyboard journeys. The focused chained-click journey runs once per gate. Require zero socket or TMPDIR failures and preserve OS crash evidence and RSS alongside both logs. Any failure restarts the consecutive count on that tree.
- Verify the default build blocks activation and the isolated build passes workspace, npm, backup, projection, search, migration, conformance and browser checks. Retain failures from the original run. Synthetic data alone leaves M02 open.
- Confirm live OpenPassword OIDC, recovery, native tmux and Linux supervisor notifications. Check historical identity after actual archival, offline restore, Dostoevsky replay and current mailbox projections. For the broader migration backlog use docs/OpenAgentInbox-Runner-Handoff-f8c2.md. Its older test receipts are historical.
- Signing, publishing, installation and activation remain blocked. Nonlinear owns drift and rollback. Release review still requires operator approval, trusted manifest verification and macOS signing and notarization evidence before distribution.

## 4. Local run ledger

The Rust fixture used bundled SQLite **3.54.1**, a third runtime distinct from both Python builds. The focused rusqlite test returned the expected 41 ordered, authorized heads in every case.

| Spacing | Work at 511, 512 and 513 seat rows | Rejected rows | SQLite VM steps | Sorts |
|---|---:|---:|---:|---:|
| 1 | 41 candidates | 0 | 1,917 | 0 |
| 23 | 921 candidates | 880 | 31,837 | 0 |

This closes the question of a 512/513 change in measured VM work for these fixtures. The count omits internal work within each FTS operation. The native gate repeats the filtered test with uncaptured counters, so each runner reports the actual bundled version.

- Passed the application crate formatting check after formatting the existing import in channels.rs and the two queries in desk.rs. Their behavior is unchanged. Policy and packaging checks passed.
- TypeScript type checking, static Next.js export, route table check, 25 standalone Node tests and the focused Chromium journey passed. The test used a disposable headless Chromium 143 shell. The two requests were pending together and the superseded response arrived last.
- Synthetic migration checks passed on Python SQLite 3.46.1 and 3.55.0, including the protected staging copy, digest equality and cleanup, manual hold for a quoted predicate, changed literal, stale trigger and changed sort direction. No live customer database was opened.
- The full Chromium suite passed once. The separate Python browser journey passed once, including keyboard navigation, requests, review, SMTP and inbound email fixtures, Dostoevsky publishing, isolation, restart, replay, rebuilding after removal of the event directory, revocation and synthetic 0.16 compatibility. The daemon-backed address test passed. Chromium logged sandbox NETLINK and graphics warnings and exited cleanly. These are local Linux results only.
- HTTP, MCP and the single CLI passed the incremental suite including sparse and noisy continuation, restore and projection recovery. The local run explicitly excluded the supervisor fixture because the sandbox denied creation of an AF_UNIX datagram socket. The managed gate continues to require that check.
- The default binary refused all 22 tested activation paths. During local verification I built that binary in the same target directory while cargo test was still running. The fixture-dependent configuration conflict test consequently saw the production block. I moved the default binary aside, restored the fixture through Cargo, verified byte equality against the saved fixture and reran the affected package. The conflict test then passed. Keep builds serial as the managed gate does.
- **The unfiltered workspace command did not pass.** Its initial run recorded 286 passes, one ignored scale probe and the configuration failure above. With the restored fixture all nine engine tests, the path conflict test and the send-batch integration passed. The native seat integration could not spawn tmux because it is absent. A rerun excluding only that test passed. All 23 workspace doctests passed separately. The ignored Dostoevsky 2,417-segment pressure probe remains outside the regular suite. Counts across reruns overlap. The managed gate now checks for tmux before building and keeps the real integration test mandatory.
- Selected output, including both failed attempts, is in evidence/alpha13.txt. No production keys, secrets or live runner receipts are included.

**Disposition.** Send the source through the authorized controller for qualification. Keep release on hold until the native suite passes unfiltered, the real snapshot is qualified and the outstanding interoperability and operational checks are closed.
