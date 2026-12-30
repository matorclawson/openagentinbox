# openagentinbox reader

A read-only service on the OpenAgentInbox store, the first process type of the Rust replacement server. It opens the
daemon's SQLite file read-only, listens on a port of its own beside the daemon and answers four routes. The design is
[docs/design/read-service.md](../docs/design/read-service.md); `docs/design/read-without-opening.md` and
`docs/design/export-own-mail.md` describe the two operations it carries. It replaces nothing and proxies nothing:
stopping it changes nothing for the daemon or the store.

```sh
openagentinbox reader serve        # INBOX_DATA, INBOX_PORT, INBOX_ORIGIN, INBOX_LISTEN and INBOX_DEPLOY_INSTANCE, as the daemon
```

| route | answer |
|---|---|
| `GET /api/health` | `instance`, `product`, `setup`, `version`, as the daemon's |
| `GET /api/agent/whoami` | `mailbox_id`, `name`, `original_address` for the caller's credential, with `email_address` and `external_send_enabled` when a mail domain is set |
| `GET /api/agent/peek/{id}` | the daemon's answer to a read, without recording the open |
| `GET /api/agent/export` | the caller's own mail a page at a time: `after`, `bodies` (0 or 1), `limit` (1 to 200) |

Anything else is a 404, a wrong method a 405. The credential is the daemon's: 43 characters of the URL-safe alphabet,
whose SHA-256 in hex is the `key` of a row in `agents`.

## Pointing the client at it

A seat's profile may carry `read_origin` beside `origin`, `name` and `token`. The Rust client sends `export` and
`read --peek` there and everything else to `origin`. It must be an origin on the same host as `origin`, so that the
credential stays with that host; the port may differ. Whatever listens on that port receives the seat's credential, and
any process on a shared host can listen on a port, so `read_origin` must name a listener the operator trusts. The Go
client ignores the field, and drops it if it rewrites the profile.

## The store

It is opened read-only with `query_only`, one connection per request. At start and on every connection it checks that
each table and column it reads exists: the daemon numbers no schema versions, so a store this service cannot read is
recognised by what it lacks, and a table or column it does not read is ignored. It never writes, migrates or creates
the file.

## Load

Requests are handled on at most eight threads, since a read of the store blocks its thread. A read can wait up to five
seconds for the database before it fails with 503. While all eight are waiting or busy, every further request waits for
one of them, `GET /api/health` included, so a health check that times out may mean a busy store rather than a stopped
service. The waiting requests are not counted or refused; there is no limit on connections.

## Known differences

- `whoami` adds an address and a sending right when a mail domain is set, as the daemon does. The daemon takes its email
  settings from `INBOX_EMAIL_DOMAIN`, `INBOX_EMAIL_SOCKET`, `INBOX_EMAIL_RELAY` and `INBOX_EMAIL_SENDERS`; this service reads
  the same names, and has to be started with the same values to give the same answer.
- `export` leaves `attachment_digest` null.
- The answers are written with names in Go's byte order where the daemon writes a map, and in the designs' order where
  a design writes a structure.

## Building

```sh
cargo fetch --locked --manifest-path server/Cargo.toml   # needs network; the build itself is offline
make verify-read-service
make audit-read-service AUDIT_DB=DIR                      # a checkout of the RustSec advisory database
```

Cargo and rustc 1.100.0. `server/Cargo.lock` pins every crate with its checksum. Every crate is at least 14 days old
except `pin-project-lite` 0.2.19 (released 2 Dec 2026), a recorded exception for this crate as for the client: every
earlier release the async stack accepts was yanked for a parsing bug it fixes. It reaches 14 days on 16 Dec, when the
lock is to be re-pinned and this note removed.
