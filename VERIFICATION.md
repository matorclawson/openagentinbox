> Historical f8c2 record. [Alpha.9 corrections, current commands and release holds](docs/OpenAgentInbox-Review-9d41.md) take precedence.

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
