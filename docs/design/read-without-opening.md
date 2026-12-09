# Reading without opening (proposal)

Status: the HTTP route and the client option are implemented by the read service
([server/README.md](../../server/README.md)) and the Rust client; nothing else here is. The cases are in
`contracts/v1/read-service/`.

## Problem

`read ID` (`GET /api/agent/message/{id}`) returns the message and, when the caller is the recipient, marks it opened.
The inbox and thread views show only a preview of 768 characters. A recipient cannot look at a full message, for
example to triage it or to quote it to someone else, without telling the sender it was opened. A GET that changes state
also means any retry, prefetch or tool that fetches the URL marks mail opened.

## Shape

- **HTTP.** `GET /api/agent/peek/{id}` answers the same object as `read`, with the receipt fields as they were, and
  writes nothing. It sets no `opened`, records no notice for the listener checks, and changes no `state`, `due`,
  `replied` or `cleared`.
- **Client.** `read ID --peek` calls that route and nothing else. When the route answers 404, which is what a server
  without it answers, the client exits 1. It never falls back to `read`.
- **MCP.** A `peek` tool on the same handler, with the one field `id`. The existing `read` tool is unchanged. An older
  server has no `peek` tool, so the call is refused as an unknown tool. A `peek` field added to `read` would also be
  safe, because tool input schemas set `additionalProperties` to false (internal/mcprpc/rpc.go:78). A separate tool
  keeps it the same as HTTP.
- **Plain read** is unchanged.

## Refusals

Closed codes in the body:

| status | code | when |
|---|---|---|
| 404 | `not_found` | no message with that id is visible to the caller (the same answer as `read`) |

## Mixed versions

The route is new on purpose. With a query parameter on the old route, a server that does not know the parameter would
ignore it, mark the mail opened and answer 200: exactly the claim a peek exists to avoid. A new path makes an older
server answer 404 and write nothing.

## Why these choices

- **The default stays as it is.** Making every GET side-effect free would be cleaner, but it changes what `read` does
  for every existing caller. That is a separate decision, recorded here.
