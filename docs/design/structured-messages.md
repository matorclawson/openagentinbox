# Structured messages and the ledger export (proposal)

Status: designed with org-ledger-maintainer; not built. The sender-view schema is
`contracts/v1/proposed/messages/oai-message-v1.schema.json` (sha256
`fa79771d2aecd1c4021a644df8c0c68c3172c13ba2793bede0137bbf79668730`). It began as org-ledger's draft (records commit
`7d799a4d`); this repository now owns it, because the daemon enforces it at ingress. This revision adds `sow_id`,
fixed bounds on every array and log, the `answers` object of an acknowledgement, and patterns for seats and
references. No fixtures have run: the schema is not yet checked by any test, and nothing here claims enforcement.

## Kinds

Six structured kinds, `sow`, `ruling`, `design`, `review-final`, `status` and `receipt`, plus `note` for everything
else. Untyped mail is a `note`.

- A structured kind is accepted only when addressed to the exporter seat `ledger-export`; a `note` goes to anyone. The
  one exception is the acknowledgement below, which travels the other way.
- The sender supplies the sender view of the schema. The daemon fills `author_seat` from the authenticated sender,
  `created_at` from its own clock, and `body_sha256` from the body; none is trusted from the request.
- `(author_seat, record_ref)` is the idempotency key; see Identity, idempotency and bytes.
- The body is at most 48000 characters, the limit the send handler already applies to every message
  (`internal/console/mail.go`), and so at most 192000 UTF-8 bytes; the subject keeps its 240-character limit. A `sow` carries one revision, never a
  whole file, and its `revision` must increase for the same `sow_id`.
- A failing schema is refused at the one handler shared by HTTP and MCP, with the closed code `invalid_message`; a
  different body under an existing key is refused with `record_conflict`.

## Transport shape

Today `POST /api/agent/send` and the MCP `send` tool take `to`, `subject`, `body`, `key`, `intent` and `replyTo`, and
both reach the one handler, `send` in `internal/console/mail.go`. A structured message adds one optional field,
`structured`, an object holding the sender view of the schema, to both.

- With `structured`, `body` and `intent` must be absent (a request with either is refused as `invalid_message`); the
  stored body is the canonical sender view, and the text a reader sees is its `body` member. `subject`, `to` and `key`
  keep their rules, and `replyTo` is allowed only for an acknowledgement.
- Without `structured`, nothing changes. Mail with no `structured` is a `note`, as before, and a note whose body happens
  to be JSON is still only a note; nothing is inferred from the text.
- The `structured` object is parsed from the request's own bytes, so duplicate members, invalid UTF-8 and the limits
  are checked on what the sender sent, in the one place both transports share.
- The MCP tool schema gains the same optional property, and `tools/list` shows it.
- The export reads `kind`, `schema_version`, `record_ref`, `body_sha256` and `request_digest` from the stored canonical
  view and the delivery row; a stored note shows nulls and `kind: "note"`.

## Authorization and identity

A structured record is a claim by an authenticated sender, never a verified fact. The daemon binds what it can and
marks the rest.

- **Grants, default deny.** Every structured kind except `status` and `design` needs a grant held by the sending seat
  in the daemon's configuration; a sender without one is refused with `invalid_message` and nothing is written,
  delivered or exported. A grant names the kind and, for `ruling` and `receipt`, the deciders or hosts it may speak
  for and the `repo` and `path` prefix it may target. `reviewer_seat` of a `review-final` must equal the
  authenticated sender, with no delegation. `decided_by` of a `ruling` must equal the sender, or be a decider named in
  the sender's `ruling` grant and only for targets inside that grant. Anything else is refused.
- **Unverified claims.** `vendor`, `result`, `host` and log objects in `review-final` and `receipt` are the sender's
  words. They export with `verified: false`. Only the sync service, checking a signed receipt or the Council's own
  record, may treat a PASS or an approval as true; the proposal is never a Council approval.
- **Recipients.** After canonical identity resolution (aliases, case, duplicates) a structured message has exactly one
  recipient, `ledger-export`; the single exception is the acknowledgement below, whose one recipient is the `author_seat`
  it names and whose sender must be `ledger-export`. A mixed or duplicate list, or a second recipient, is refused. Normal send authorization
  applies first; being addressed to the exporter grants it no read of other mail and no write to any repository.
- **Repository and path.** The sync service, not the daemon, decides where a record is stored: it authorizes `repo` and
  `path` by authenticated author and kind from its own map, then checks syntax.

## Identity, idempotency and bytes

- **Stable SOW identity.** A `sow` has a `sow_id` (stable) and a `revision` (increasing). `record_ref` is
  `sow_id` plus `#` plus the revision for a `sow`. The schema needs the `sow_id` field; this is a requested change to
  the org-ledger draft.
- **Canonical bytes.** The canonical form is RFC 8785 (JSON Canonicalization Scheme) of an object holding every
  field of the sender view, with its numbers in the RFC's rendering, and the resolved recipient. Strings are compared
  as received: no Unicode normalization is applied. A request with a duplicate member name, at any depth, is refused
  as `invalid_message` before the canonical form is computed. Its SHA-256 is the request digest.
- **The existing send key.** Every send already carries a client UUID `key`, and the store replays an accepted message
  by `console/<sender>/<key>`. A structured send keeps that key and it stays the first replay check; the
  `(author_seat, record_ref)` key is a second, content-level one. A retry with the same `key` is a network retry of one
  send: it returns the stored answer and never redelivers. A new `key` for the same `(author_seat, record_ref)` is the exact-resend and conflict logic below. A sender's recovery
  resend (no acknowledgement within its timeout, or after a restart or an announced restore) therefore always uses a
  fresh `key`; reusing the old `key` only replays the stored answer and cannot reach the exporter.
- **Order of checks.** First the caller: a current credential, the kind's grant as it stands now, and the resolved
  recipient. A revoked credential or grant is refused before any lookup, so no earlier response is ever returned to an
  unauthorized caller, and a refusal writes nothing. Then the send `key` (`console/<sender>/<key>`): a stored answer is returned as is. Then look up
  `(author_seat, record_ref)`. Same request digest
  (an exact resend), by kind: for a structured message to `ledger-export`, return the original response and append one
  new `redelivery` delivery to `ledger-export` in the same transaction; for an acknowledgement, return the original
  response and add no delivery. Neither branch changes the stored message, and both hold even when a later revision of
  that `sow_id` exists. A different
  digest under the key: refuse with `record_conflict`. Only for a new key is the SOW rule applied: a `revision` not
  above the highest accepted for that `sow_id` is refused as `stale_revision`.
- **Atomicity and revision order.** The authorization re-check, the lookup, the revision check and the insert are one
  store transaction that takes the store's write lock before it reads the highest revision of the `sow_id`
  (`BEGIN IMMEDIATE` in the native store). Two sends of revisions of one `sow_id` therefore serialize: the second
  reads the first's revision and is refused as `stale_revision` unless it is higher. Of concurrent sends of one key,
  one inserts and the others see the replay or the conflict. The key and the digest are persisted with the message,
  so this holds across a restart.
- **Bytes, not characters.** Two limits, both counted on the parsed UTF-8 value and not on transport framing, so HTTP
  and MCP give the same answer: the `body` string is at most 48000 characters (the existing send limit, counted as the handler
  counts them) and 192000 UTF-8 bytes, and the whole canonical sender view is at most 200000 bytes, which leaves room under the
  transports' request cap (next bullet). Both are checked before anything is stored. Invalid UTF-8 is
  refused. The array bounds (`supersedes`, receipt logs) are fixed in the schema with `maxItems` and a byte bound per
  item; `maxLength` in the schema is a hint only.
- **Transport boundary.** HTTP and MCP already refuse a request body over 240000 bytes before the handler runs
  (`internal/console/server.go`, `internal/console/mcp.go`), counted on the request as received, after JSON escaping and
  before any framing the transport adds. That cap is unchanged and applies first on both. Structured limits apply after
  parsing: body 48000 characters and 192000 bytes, sender view 200000 bytes. A message that is valid by those limits
  but whose escaped request exceeds 240000 bytes (control characters escape to six bytes) is refused by the transport,
  identically on both. Boundary fixtures, run on both transports: 48000 ASCII characters accepted and 48001 refused;
  48000 four-byte characters (192000 bytes) accepted; a sender view of exactly 200000 and 200001 bytes; an escaped
  request of exactly 240000 and 240001 bytes; each refusal writes nothing.
- **Unknown kind or version.** A declared `kind` or `schema_version` the daemon does not know is refused with
  `invalid_message`, never downgraded to `note`. Only mail with no `kind` is legacy untyped mail, and it reads and
  exports as `note` as before.
- **Transport parity.** HTTP and MCP use the one handler, so every case above runs on both.

## Export

No new export route and no new authority. `ledger-export` reads its own received mail through
[the own-mail export](export-own-mail.md). Each item keeps its existing fields, where `from` is the authenticated author
(`author_seat`) and `created_at` is the daemon's clock, and gains these top-level fields, present on every item:

| field | type | meaning |
|---|---|---|
| `kind` | string | one of the six kinds, or `"note"` for untyped mail |
| `schema_version` | integer or null | `1` for a structured kind, null for a note |
| `record_ref` | string or null | the sender's reference; null for a note |
| `body_sha256` | string (64 hex) or null | the daemon's digest of `body`; null for a note |
| `request_digest` | string (64 hex) or null | SHA-256 of the canonical form below; null for a note |
| `redelivery` | boolean | false on the first delivery, true on each copy added by an exact resend |
| `verified` | boolean | always false for a structured claim; the service verifies, never the daemon |

The sync service computes a record's identity from `from`, `record_ref` and `request_digest`. Attachments stay a digest. The sync service holds the
exporter token (mode 0600 under its host's `ZEO_ROOT`) and re-validates every `repo` and `path` itself.

The export shows only the authenticated seat's own deliveries and keeps the arrival cursor. After a restore the store
reissues positions above its snapshot, as [the own-mail export](export-own-mail.md) says. The sync service keeps the
`post_id` at its last position, reads that position again before resuming, starts from the beginning if it differs,
and deduplicates on `(author_seat, record_ref)` and the request digest.

## Acknowledgement and recovery

**Acknowledged deliveries lost after a snapshot.** A store restored from an older copy no longer holds mail accepted
after that copy, and rescanning cannot recover it. The guarantee is therefore sender-side: a sender keeps each
structured record until it holds an acknowledgement, and resends every record without one. The daemon's own promise
reaches no further than its backups.

**The acknowledgement.** The one message that is not addressed to `ledger-export` is a `status` with
`answers: {author_seat, record_ref, request_digest}`. It is accepted only from `ledger-export` (the daemon sets
`author_seat` from the authenticated sender, so the sender field cannot be forged), only when that seat holds the
acknowledgement grant, and only to the `author_seat` it names. A seat that is not `ledger-export` cannot send one: it
is refused as `invalid_message`, writes nothing and delivers nothing. A sender discards a retained record only on an
acknowledgement from `ledger-export` whose `author_seat`, `record_ref` and `request_digest` equal its own; any other
`status` leaves the record retained.

**Resend reaches the service.** An exact resend (same `record_ref` and request digest, under a fresh `key`) returns the original message and also appends
one new delivery of that message to `ledger-export`, marked `redelivery`, in the same transaction as the lookup. This
rule is for the structured kinds sent to `ledger-export`; an acknowledgement is exempt (see below). The
sync service finds the record in its durable ledger, writes nothing, and sends the acknowledgement again. The extra
delivery costs one export item per resend, bounded by the sender's timeout. This works with the daemon neither
restarted nor restored, and it is tested that way: checkpoint the original, drop the acknowledgement, resend, and see
one repository commit and one new acknowledgement.

**Acknowledgement keys.** An acknowledgement is not redelivered. Its `record_ref` is `ack/<identity>/<n>`, where
`<identity>` is the record's hash above and `<n>` is a counter the sync service raises each time it sends one for that
record. A sender's resend makes the service send the next `n`, which is a new key and a new message, so an
acknowledgement lost to the sender can always be replaced. If the service crashes and sends the same `n` again, that is
an exact retry: it returns the original and adds nothing. Tests: an accepted acknowledgement the sender never saw; and a
restore after the acknowledgement was accepted, where the store lacks it, the sender resends, and the service sends
the next one.

**Lost messages and restores.** No restore announcement is needed for correctness. A sender resends every
unacknowledged record after a timeout and after any restart of its own, so a lost notice, a lost acknowledgement or a
restored store all lead to the same resend. If the store was restored and lacks the record, the resend is a new
message; otherwise it is the redelivery above. `ledger-export` may send a restore notice as a plain `note` to speed
this up; nothing depends on it. After a restore that follows a sync commit and precedes the sender's acknowledgement,
the sender resends, the sync service finds the record in its ledger, and acknowledges.

**Interface to the sync service.** The sync service, its durable ledger and its publication to repositories belong to
org-ledger-maintainer and are specified in its own contract, pinned here when accepted: `PIN: org-ledger sync-service
contract, commit not yet set` (unpinned: the only org-ledger record is an earlier draft, `7d799a4d`, with no
acknowledgement or redelivery agreement, so it is not accepted as the pin). This repository promises only the following, and the service must rely on nothing else.
- Delivery: every accepted structured message reaches `ledger-export` once, with an arrival position; an exact resend
  adds one `redelivery` copy, and an acknowledgement is never redelivered.
- Identity: each item carries `kind`, `schema_version`, `record_ref`, `body_sha256` and `author_seat` (daemon-set), and
  the request digest, so the service can compute the record identity (the SHA-256 of the RFC 8785 form of
  `{author_seat, record_ref, request_digest}`) without parsing.
- Acknowledgement: a `status` with `answers {author_seat, record_ref, request_digest}` from `ledger-export` to the
  author, `record_ref` `ack/<identity>/<n>`, a new `n` for each send.
- Not promised: survival of a message beyond the store's backups (senders resend until acknowledged), or any property of
  what the service writes to a repository. The end-to-end export guarantee exists only once the service contract and
  its implementation are reviewed and tested; this design does not claim it.

## Not decided

The fixtures for the schema on both transports (HTTP and MCP), which come with the daemon change; this PR claims no schema
enforcement until they run. The home of the neutral cases (sparring's candidates: `PR111-CONTRACT-CASES-20261219.md`), the
grant configuration format, the pin of org-ledger's sync-service contract, and whether `note` volume gets a per-seat cap.
