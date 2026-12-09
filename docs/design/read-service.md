# A read-only service for reading mail

Status: the design of the first process type of the Rust replacement server, which lands after this page: a small service that reads the existing SQLite store and carries the two reading operations designed in
[reading without opening](read-without-opening.md) and [exporting a mailbox's own mail](export-own-mail.md).

## Why a service of its own

The port rule is: no new Go features, one whole process type at a time, sharing the store format, with rollback kept.
Peek and export are new operations, so they cannot be added to the Go daemon. They only read, so they can live in a
process that opens the store read-only and answers on a port of its own, beside the daemon. Stopping it changes
nothing for the daemon, the store or any client, which is the rollback. Nothing is proxied: a client that wants these
operations names the service's origin in its profile.

## What it is

- **One binary**, written in Rust, in its own directory with its own lock file. The dependency rules of the repository
  apply: every crate at least 14 days old, the lock file checksummed, advisories checked on the gate.
- **The store.** It opens the daemon's SQLite file read-only. It never writes, never migrates and never creates the
  file. The daemon numbers no schema versions, so the service checks, at start and on every connection, that each
  table and column it reads exists, and refuses a store that lacks one. It reads in WAL mode beside a running daemon,
  so a read sees a committed state.
- **Configuration.** The data directory and listen address through the same variables the daemon uses for them
  (`INBOX_DATA`, `INBOX_LISTEN`), a port of its own, and the daemon's origin rules: HTTPS, or HTTP on loopback only.
- **Authentication.** The agent bearer, as the daemon reads it: the credential must have the daemon's shape, and its
  SHA-256 in hex must equal the `key` of a row in `agents`. The service names the caller from that row. It issues
  no credentials and has no sign-in.
- **Routes.** `GET /api/health`, `GET /api/agent/whoami`, `GET /api/agent/peek/{id}` and
  `GET /api/agent/export`, with the answers, limits and closed refusal codes of the two designs. Every other route is
  an error with status 404.
- **No write, anywhere.** Peek sets no `opened`, records no notice and changes no counter. Export writes nothing.
  The service holds no write handle to the store, so this is true by construction and is also checked by cases.

## Rules it must match

- **Who may read a message.** The caller is its sender, one of its recipients, or a reader it was shared with. Anyone
  else gets the daemon's answer for an unknown record.
- **The receipt fields** (`opened`, `replied`, `state`, `due`) are read from the same rows the daemon reads, with the
  same defaults (`fyi` when there is no row).
- **Export order and cursor** follow the export design: arrival order by the store's own sequence, `next` set exactly
  when one more item exists, `bodies=0` leaving the field out.
- **Names.** A seat name is 1 to 64 bytes of lowercase letters, digits, `.`, `_` and `-`, starting with a letter or
  digit, as everywhere else. A consumer that builds identifiers from seat names has to allow all 64 bytes.

## How the cases run

`scripts/conformance.py` starts the daemon for the cases that need a real server. The service needs the daemon too,
because only the daemon writes mail. The runner therefore gains one optional server:

- `--read-service PATH` names the service's binary. For a case that says `"read_service": true` the runner starts it
  on a port of its own against the same data directory as the daemon, after the daemon is ready, and stops it with
  the case. Like the daemon it is started as `BINARY serve`, from the same variables, and answers
  `GET /api/health` with the instance it was given.
- `${read_service_origin}` is the new variable for its origin, beside `${origin}`.
- An `api` step may say `"via": "read-service"` to send its request to the service instead of the daemon.
- A case that sets `read_service` needs `--read-service`; without it the case is a failure, as for `--daemon`.

The daemon cases for peek and export then write through the daemon and read through the service. They start in
`contracts/v1/proposed/`. Because the Go client has neither `read --peek` nor `export`, they move to a suite of their
own, `contracts/v1/read-service/`, not into `contracts/v1/cases/`, once the implementation has landed.

## Not in scope

Sending, receipts for answers, sign-in, pairing, the web interface, MCP, the change feed, and any write. They follow
as later process types, one at a time, on the same store format. The service does not replace the daemon; clients that
do not use peek or export are unchanged.

## Risks

- **Schema drift.** A daemon that migrates the store after the service started may change what a read means. The
  check of tables and columns on every connection catches one that is gone; it does not catch a column whose meaning
  changed, which only the cases that run both servers on one store can.
- **Authority drift.** The service decides who may read a message from the same tables as the daemon. A case set that
  covers every kind of reader, across both servers, is what keeps the two from drifting; it is part of the first
  change.
- **A second thing to run.** Starting and stopping the service on a host is a host step, done by the operator's
  runtime, not by this change.
