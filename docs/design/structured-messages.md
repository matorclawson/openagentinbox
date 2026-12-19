# Structured messages and the ledger export (proposal)

Status: designed with org-ledger-maintainer; not built. The schema is vendored at
`contracts/v1/proposed/messages/oai-message-v1.schema.json` (sha256 `dc1bf8b85ba2c8b5439b43e1b9c985faed4b535cc5848e970457b44a3c195c45`),
copied from org-ledger records commit `7d799a4d`, `projects/org-ledger/schemas/oai-export-message-v1.schema.json`.
The org-ledger copy is the draft source; once this is built, this repo's copy is the one that is enforced.

## Kinds

Six structured kinds, `sow`, `ruling`, `design`, `review-final`, `status` and `receipt`, plus `note` for everything
else. Untyped mail is a `note`.

- A structured kind is accepted only when addressed to the exporter seat `ledger-export`; a `note` goes to anyone. The
  one exception is the acknowledgement below, which travels the other way.
- The sender supplies the sender view of the schema. The daemon fills `author_seat` from the authenticated sender,
  `created_at` from its own clock, and `body_sha256` from the body; none is trusted from the request.
- `(author_seat, record_ref)` is the idempotency key; see Identity, idempotency and bytes.
- The body is at most 262144 bytes, below the daemon's `MaxMessageBytes` (1 MiB). A `sow` carries one revision, never a
  whole file, and its `revision` must increase for the same `sow_id`.
- A failing schema is refused at the one handler shared by HTTP and MCP, with the closed code `invalid_message`; a
  different body under an existing key is refused with `record_conflict`.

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
- **Order of checks.** First the caller: a current credential, the kind's grant as it stands now, and the resolved
  recipient. A revoked credential or grant is refused before any lookup, so no earlier response is ever returned to an
  unauthorized caller, and a refusal writes nothing. Then look up `(author_seat, record_ref)`. Same request digest:
  return the original response and change nothing, even when a later revision of that `sow_id` exists. A different
  digest under the key: refuse with `record_conflict`. Only for a new key is the SOW rule applied: a `revision` not
  above the highest accepted for that `sow_id` is refused as `stale_revision`.
- **Atomicity and revision order.** The authorization re-check, the lookup, the revision check and the insert are one
  store transaction that takes the store's write lock before it reads the highest revision of the `sow_id`
  (`BEGIN IMMEDIATE` in the native store). Two sends of revisions of one `sow_id` therefore serialize: the second
  reads the first's revision and is refused as `stale_revision` unless it is higher. Of concurrent sends of one key,
  one inserts and the others see the replay or the conflict. The key and the digest are persisted with the message,
  so this holds across a restart.
- **Bytes, not characters.** Two limits, both counted on the parsed UTF-8 value and not on transport framing, so HTTP
  and MCP give the same answer: the `body` string is at most 262144 bytes, and the whole canonical sender view is at
  most 278528 bytes (the body plus 16384 for the rest). Both are checked before anything is stored. Invalid UTF-8 is
  refused. The array bounds (`supersedes`, receipt logs) are fixed in the schema with `maxItems` and a byte bound per
  item; `maxLength` in the schema is a hint only.
- **Unknown kind or version.** A declared `kind` or `schema_version` the daemon does not know is refused with
  `invalid_message`, never downgraded to `note`. Only mail with no `kind` is legacy untyped mail, and it reads and
  exports as `note` as before.
- **Transport parity.** HTTP and MCP use the one handler, so every case above runs on both.

## Export

No new export route and no new authority. `ledger-export` reads its own received mail through
[the own-mail export](export-own-mail.md). Each item gains the top-level fields `kind`, `schema_version`, `record_ref`
and `body_sha256`; an untyped message shows `kind: "note"`. Attachments stay a digest. The sync service holds the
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

**Resend reaches the service.** An exact resend (same key, same digest) returns the original message and also appends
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

**Sync-side crash boundary.** The sync service owns a durable ledger, and the repository is only its destination.
- **Identity.** A record's identity is the SHA-256 of the canonical form (RFC 8785) of the object
  `{"author_seat", "record_ref", "request_digest"}`, written as 64 lowercase hex digits. The commit trailer is
  `OAI-Record: sha256:<hex>`. No author or reference is ever parsed back out of it, so no separator can collide.
- **Intent first.** Before touching a destination the service builds the commit locally, then durably writes an
  intent with the identity, the destination, the expected parent and the new commit id. The order per destination is
  intent, publish, mark intent done, advance the checkpoint, acknowledge.
- **Reconciliation does not search history.** On start the service reads its open intents and asks the destination
  whether each recorded commit id is an ancestor of the branch head, which holds however many unrelated commits
  followed. If it is, the intent is marked done and the order resumes at the checkpoint. If it is not, the service
  publishes it again.
- **One owner per identity and destination.** The ledger holds at most one intent for each `(identity, destination)`,
  enforced by a unique key, so two publishers cannot prepare separate commits for one record: the second finds the
  claim and does not build. An intent carries a lease and a fencing number. When the owner dies, a successor takes the
  intent only after the lease expires, raises the number, and before building anything reconciles every commit id the
  intent has ever recorded. Every ledger write for an intent (marking it done, replacing its commit id) must present the
  current fencing number, so a stale owner's writes are refused.
- **Compare-and-swap publish.** Publishing moves the branch from the intent's expected parent to its commit. A rejected
  update means the branch moved: the owner fetches, checks whether any commit id the intent has recorded is now an
  ancestor of the head (and if so marks the intent done and stops), then records a new commit id built on the new head
  before it publishes again. Ids are only added to the intent's list, never dropped. A stale owner that publishes late
  therefore either fails its swap or is found by the successor's check, and a record is never committed twice.
  Each destination has one checkpoint, advanced only past records whose intents are done, in record order, and never
  past a record that is not committed there. Destinations retry independently.
- **Tests.** A crash after publish; enough unrelated commits afterwards to exceed any bounded search; two
  independently prepared intents for one record; two publishers racing for one branch; an owner that dies after
  publishing and a stale owner that wakes late; a rejected update followed by a crash; a retry after reconciliation.

Which repository and path a record goes to (`mem-`, `art-` and `tools-` per organization) comes from the service's own
authorization map; its format, cutover and collision rules belong to the export service and are outside this PR.
Cases: sparring's `PR111-CONTRACT-CASES-20261219.md` and `EXPORT-SERVICE-CASES-20261219.md`.

## Not decided

The schema revision with `sow_id`, the bounded log objects and the acknowledgement's `answers` object (exactly
`author_seat`, `record_ref` and a 64-hex `request_digest`, nothing else) (requested of org-ledger, `70d92fa1`; this PR does not
claim schema enforcement until it is vendored and fixtures run on both transports), the home of the neutral cases
(sparring's candidates: `PR111-CONTRACT-CASES-20261219.md`), the grant configuration format, and whether `note` volume gets a per-seat cap.
