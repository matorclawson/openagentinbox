# Rust port inventory (21 Dec 2026)

By the maintainer, from the tree at `upstream/main` plus the bridge branch. Counts are non-test lines (`wc -l`), a size
guide and nothing more. Under ruling 66b1e76208a the server, client and bridge move to Rust with `cargo --locked`.

## Client (`cmd/openagentinbox-client`, 3186 Go lines; `client/`, 6407 Rust lines)

Ported and covered by `contracts/v1` cases: every seat command in the Go usage (mcp, whoami, authorization, onboard
[--watch], verify, use-name, bind, login, status, tickets, join, admin archive|unarchive, host-info, handshake, inbox,
sent, threads, thread, read, email-original, email-file, send, request, urgent, reply, receipt, alerts, mail-counts,
request-action, watch, notify serve and supervise, export, read --peek).

Not ported, refused by the Rust client with "not ported yet; use the Go client":
- `notify install`, `notify uninstall`, `notify refresh` (service definitions)
- `onboard ORIGIN --install-worker`

New on the bridge branch, Rust only (the Go bridge is frozen and never shipped): `bridge`.

## Server (`cmd/openagentinboxd` and `internal/*`, about 13,700 Go lines; `server/`, 1267 Rust lines)

The Rust server is `openagentinbox-read`: a read-only service on its own port over the daemon's SQLite file, four routes
(`/api/health`, `/api/agent/whoami`, `/api/agent/peek/{id}`, `/api/agent/export`). It replaces nothing and proxies nothing.
Everything else the daemon does is still Go only:

| Go package | lines | what it owns |
|---|---|---|
| `internal/console` | 6139 | the HTTP daemon: agent API (send, inbox, threads, message, receipt, watch, alerts, request, handshake, enroll, pair, onboarding, listener, wake-problem, notice, mail-counts, probe), admin API, console UI and live view, email transport and setup, tracking |
| `internal/deliverystore` | 4388 | message store, delivery, operations and heads, restore and repair |
| `internal/backupflow`, `sqlitebackup`, `offsite`, `cmd/openagentinbox-backup`, `cmd/openagentinbox-store-admin` | 1049 | backup, restore, offsite copy, store admin |
| `internal/deploy` | 365 | deployment |
| `internal/mcprpc` | 210 | MCP framing |
| `internal/channelqueue`, `channelrequest`, `channelbinding` | 248 | channel connectors |
| `cmd/openagentinbox-stress` | 1064 | stress tool |

`connectors/telegram` (592 Rust lines) is already Rust.

## What this means for planning

- The client is nearly done: two service-definition commands and the new bridge.
- The server is the large item: the write path (send with its key and operation records, delivery, threads, receipts,
  requests), the watch long poll, enrollment and admin, the console UI and email transport, and the backup tools are all
  still Go. The read service shares the store with the daemon and so does not move any of that.
- The `structured-send` work on `openagentinbox/structured-send` is Go server work and falls under the freeze after #111 and
  #112; its two open questions to the Architect (how grants are managed, whether a ruling scope for the sender's own name is
  intended) now decide whether it is ever ported.
- Suggested order for the server, for the Architect to accept or change: (1) the agent send path and delivery store with the
  daemon's operation-key behaviour, since the bridge's recovery depends on it; (2) inbox, threads, message, receipt, watch;
  (3) enroll, pair and admin; (4) the console UI and email; (5) backups. Each step is gated by `contracts/v1` cases first.
