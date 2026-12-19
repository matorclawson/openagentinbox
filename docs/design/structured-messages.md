# Structured messages and the ledger export (proposal)

Status: designed with org-ledger-maintainer; not built. The schema is vendored at
`contracts/v1/proposed/messages/oai-message-v1.schema.json` (sha256 `dc1bf8b85ba2c8b5439b43e1b9c985faed4b535cc5848e970457b44a3c195c45`),
copied from org-ledger records commit `7d799a4d`, `projects/org-ledger/schemas/oai-export-message-v1.schema.json`.
The org-ledger copy is the draft source; once this is built, this repo's copy is the one that is enforced.

## Kinds

Six structured kinds, `sow`, `ruling`, `design`, `review-final`, `status` and `receipt`, plus `note` for everything
else. Untyped mail is a `note`.

- A structured kind is accepted only when addressed to the exporter seat `ledger-export`; a `note` goes to anyone.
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

- **Sender-bound fields.** For `review-final`, `reviewer_seat` must equal the authenticated sender; for `ruling`,
  `decided_by` must equal it or the sender must hold a grant for that kind; a `receipt` is accepted only from a sender
  with a receipt grant. A mismatch is refused with `invalid_message` and writes nothing. Grants are per kind and per
  seat in the daemon's configuration, and are tested for an enrolled sender without one.
- **Unverified claims.** `vendor`, `result`, `host` and log objects in `review-final` and `receipt` are the sender's
  words. They export with `verified: false`. Only the sync service, checking a signed receipt or the Council's own
  record, may treat a PASS or an approval as true; the proposal is never a Council approval.
- **Recipients.** After canonical identity resolution (aliases, case, duplicates) a structured message has exactly one
  recipient, `ledger-export`. A mixed or duplicate list, or a second recipient, is refused. Normal send authorization
  applies first; being addressed to the exporter grants it no read of other mail and no write to any repository.
- **Repository and path.** The sync service, not the daemon, decides where a record is stored: it authorizes `repo` and
  `path` by authenticated author and kind from its own map, then checks syntax.

## Identity, idempotency and bytes

- **Stable SOW identity.** A `sow` has a `sow_id` (stable) and a `revision` (increasing). `record_ref` is
  `sow_id` plus `#` plus the revision for a `sow`. The schema needs the `sow_id` field; this is a requested change to
  the org-ledger draft.
- **Canonical bytes.** The sender view as UTF-8 JSON with keys sorted and no insignificant whitespace, plus the
  resolved recipient. The key is `(author_seat, record_ref)`. The same canonical bytes again return the original
  message; different bytes under the same key are refused with `record_conflict` and change nothing. This holds
  across concurrent sends, a replay and a restart.
- **Bytes, not characters.** The 262144 limit counts UTF-8 bytes of the whole request body, checked before anything is
  stored. Invalid UTF-8 is refused. Arrays (`supersedes`, receipt logs) have fixed bounds in the schema; `maxLength`
  in the schema is a hint only.
- **Unknown kind or version.** A declared `kind` or `schema_version` the daemon does not know is refused with
  `invalid_message`, never downgraded to `note`. Only mail with no `kind` is legacy untyped mail, and it reads and
  exports as `note` as before.
- **Transport parity.** HTTP and MCP use the one handler, so every case above runs on both.

## Export

No new export route and no new authority. `ledger-export` reads its own received mail through
[the own-mail export](export-own-mail.md). Each item gains the top-level fields `kind`, `schema_version`, `record_ref`
and `body_sha256`; an untyped message shows `kind: "note"`. Attachments stay a digest. The sync service holds the
exporter token (mode 0600 under its host's `ZEO_ROOT`) and re-validates every `repo` and `path` itself.

The export shows only the authenticated seat's own deliveries, keeps the arrival cursor, and is unchanged across a restore.

## Not decided

The home of the neutral cases for the refusals above (sparring's candidates: `PR111-CONTRACT-CASES-20261219.md`), the grant
configuration format, and whether `note` volume gets a per-seat cap.
