# Embedded Dostoevsky in OpenAgentInbox

The application requires the github.com/rodriveracom/dostoevsky module from its public repository, at tag v0.4.0 (commit f10c9d1b3a6b). There is no vendored copy. It uses the keyed notifications, batch-reader types and sketches; it does not open a Dostoevsky journal.

## What runs in production

The existing bounded, per-inbox notification channels and SQLite batch reader use the updated module. The candidate's keyed notification implementation matches the previous source. Notifications still follow committed writes and readers still check durable state after a wake.

The console and store share one serialized SQLite writer. Authentication, address lookup, message details and inbox lists use the existing bounded reader pool, allowing them to read committed snapshots during a write.

Concurrent native, HTTP, web and MCP sends can share a SQLite commit. The first writer runs immediately. While it is writing, up to 32 additional sends with at most 1 MiB of combined body data queue for the next transaction. At most one extra batch waits behind the active batch. Overflow uses the existing SQLite writer. Each send has its own retry key, receipt callback and savepoint. Failure of a receipt rolls back that individual send. Failure to commit the containing transaction returns errors to all its callers. Wakes and successful responses follow commit. For ambiguous transport failures, retry with the original UUID.

Fetching an already opened message reads its body and receipt together. Repeated reads no longer issue a write. Concurrent first opens still record a single canonical timestamp. The operator and read-only delegates retain their existing receipt semantics.

Activity → Mail performance since restart reads an owner-only endpoint on demand. Two fixed 960-bucket histograms and one 1,024-register HyperLogLog use approximately 16 KiB of counter storage per daemon. Counts measure successful handler calls, including successful retries. The cardinality estimate measures distinct canonical recipient mailboxes addressed by these sends. An open means a successful body fetch, including a permitted operator or delegated read. The durable recipient-open receipt remains specific to the addressee. Histogram values are p95 upper bounds, in milliseconds, for handler time before HTTP serialization. Metrics reset on restart. No model or background collector participates.

The stress driver now uses the same histogram algorithm. Use the same driver for comparisons across releases. Its percentile upper bounds are clipped to the exact observed maximum.

## Durable storage boundary

Dostoevsky's journal PublishBatch can persist a prefix on an unsuccessful batch. OpenAgentInbox requires messages, deliveries, idempotency records, linked replies and deadlines to share a database transaction. SQLite provides that transaction. The new journal backup, retention, recovery and dynamic-topic features apply to deployments of the Dostoevsky journal. OpenAgentInbox continues to back up its authoritative SQLite database. Approximations are used only for telemetry.

## Moving to the Rust library

The Rust port is to use the Rust `dostoevsky` crate from the same repository, in place of the Go module. The crate is not on crates.io. There is no `v0.6.0` tag yet. A release of OpenAgentInbox that uses the crate waits until `v0.6.0` is tagged and qualified; until then `v0.6.0-alpha.2` is for development and staging only.

| Used today | In the Rust crate | What changes |
| --- | --- | --- |
| Keyed notifications | `notify::{Notifications, Subscription}` | A subscription is not a channel: it has `fired()` and `wait(timeout)`, and dropping it releases it. Code that selects on channels has to be reshaped. |
| Batch reader types | `batch::{BatchReader, Limits, Page}`, with `Record` and `Partition` in `node` | Not yet compiled against this application. |
| Sketches | `sketch::latency::LatencyHistogram`, `sketch::hll::HyperLogLog` | `observe` takes nanoseconds as `i64`. A `HyperLogLog` of precision 10 has the same bytes as in Go. |

The crate is for Unix only and needs Rust 1.89 or newer. No journal is opened, so the storage boundary above does not change. The Go daemon stays on `v0.4.0` until the Rust server replaces it.

## Verify

Run go test ./... and go vet ./... in the project root. Run the web tests with the new daemon and client assets. The release includes comparable JSONL measurements from 76 disposable inboxes with 10,000 historical messages each run. Use the stress driver's requests scenario for deadline workflows and burst for simultaneous arrivals. Production ARM64 disk latency and long-duration memory behavior need measurement on the target VPS.

### SQLite writer and memory changes in 0.10.2

The console uses committed reader snapshots for notification cursors, host probes, workspace activity and other standalone lookups. Mutations and the reads that decide them inside transactions continue to share the writer. The deadline worker checks the deadline index on a reader first and rechecks eligible rows inside its write transaction. SQLite has a suggested page-cache budget of 4 MiB for the writer and 1 MiB per reader. These settings exclude other process memory. Full sync and the existing checkpoint policy still apply. The release diagnostics include a separate opt-in writer attribution build.

### 0.10.4 dependency update

This release embeds the post-0.3.0 full handoff. Its Linux data-file sync and journal recovery changes apply to the Dostoevsky journal. Mail sends still commit atomically to SQLite with FULL sync. The notification, batch-reader and sketch sources used directly by OpenAgentInbox match those in 0.10.3.
