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
- `(author_seat, record_ref)` is the idempotency key. A resend with the same body is the same message.
- The body is at most 262144 bytes, below the daemon's `MaxMessageBytes` (1 MiB). A `sow` carries one revision, never a
  whole file, and its `revision` must increase for the same `record_ref`.
- A failing schema is refused at the one handler shared by HTTP and MCP, with the closed code `invalid_message`.

## Export

No new export route and no new authority. `ledger-export` reads its own received mail through
[the own-mail export](export-own-mail.md). Each item gains the top-level fields `kind`, `schema_version`, `record_ref`
and `body_sha256`; an untyped message shows `kind: "note"`. Attachments stay a digest. The sync service holds the
exporter token (mode 0600 under its host's `ZEO_ROOT`) and re-validates every `repo` and `path` itself.

## Not decided

The home of the neutral contract cases for the refusals, and whether `note` volume gets a per-seat cap.
