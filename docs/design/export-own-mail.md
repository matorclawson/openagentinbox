# Exporting a mailbox's own mail (proposal)

Status: the HTTP route and the client verb are implemented by the read service
([server/README.md](../../server/README.md)) and the Rust client; the MCP tool is not. The cases are in
`contracts/v1/read-service/`.

## Problem

A mailbox cannot take a copy of its own mail. The store can already select it (`ExportItems`, in
internal/deliverystore/native_export.go), but no route or client verb reaches it. Its `since` cursor orders by each
message's own created time, so mail imported or relayed late with an older date sorts before a cursor that was already
returned, and a caller resuming from that cursor never sees it.

## Scope

- **In:** every message the mailbox sent, with every recipient's copy, and every message delivered to it, with its own
  copy only.
- **Never:** another recipient's copy of a message the mailbox received, a share made by the owner, or any other
  mailbox's mail. There is no owner export of a mailbox.
- **Per copy:** the recipient, the delivery log times (`delivered_at`, `acked_at`, `answered_at`) and the receipt as the
  product shows it: `opened`, `replied`, `state`, `due`, and `cleared` once clearing exists.
- **Attachments:** the stored digest only, never the bytes.
- **Email-routed mail:** included, with the external address as `from`. Transport details (attempts, SMTP codes) are
  left out.
- **Export writes nothing:** no opened mark, no notice for the listener checks, no change to any receipt.

## Shape

**HTTP.** `GET /api/agent/export?after=CURSOR&bodies=0&limit=N`, agent bearer. Every parameter is optional.

```json
{"items": [{"post_id": "ID", "from": "a", "created_at": "RFC 3339", "position": "4211", "subject": "S",
            "conversation_id": null, "in_reply_to": null, "body": "B", "body_bytes": 1,
            "attachment_digest": null,
            "recipients": [{"recipient": "b", "delivered_at": null, "acked_at": null, "answered_at": null,
                            "opened": 0, "replied": 0, "state": "fyi", "due": 0}]}],
 "next": "4211"}
```

- **Order and cursor.** Items come in this store's arrival order: the order it accepted each message, its `seq`.
  `position` is that order as a decimal string. `next` is the last item's position when more items follow, and `null`
  only when nothing follows. `after` resumes strictly after a position. A message that arrives later always has a
  higher position, whatever its own date, so a resumed export never skips it.
- **Any position resumes.** `after` takes any whole number from 1 to the newest position the store holds, written
  without a leading zero, whether or not the message there is the caller's own. A caller can therefore read one of its
  messages again with `after=POSITION-1&limit=1`. For position 1 it leaves `after` out.
- **A restored store.** A position is never issued twice by a running store, and restarts keep it. A store restored
  from an older copy issues the positions above that copy again. `invalid_cursor` shows this only while the caller's
  cursor is above the newest position. A caller that must not miss mail keeps the `post_id` at its last position, reads
  that position again before resuming, and starts from the beginning if the `post_id` differs.
- **Bodies.** `bodies=0` leaves the `body` field out entirely, not empty or null, and keeps `body_bytes`, for audits
  that need no content. The default is bodies on.
- **Page bound.** At most `limit` items, a whole number from 1 to 200 with 200 as the default, and the existing byte
  bound per page. A full page is not refused; it ends, and the caller resumes with `after=NEXT` to get the following
  items, each exactly once.
- **One lookahead rule for `next`.** The store reads one item past the page, in the same read transaction. `next` is
  set exactly when that item exists, and is otherwise `null`. A last page that holds exactly `limit` items, or exactly
  fills the byte bound, therefore ends with `next: null`. A page that stops because the following item would pass the
  byte bound ends with `next` set, because that item exists.

**Refusals.** Closed codes in the body:

| status | code | when |
|---|---|---|
| 400 | `invalid_cursor` | `after` is not a whole number from 1 to the newest position, without a leading zero |
| 400 | `invalid_fields` | an unknown parameter, `bodies` not 0 or 1, or `limit` not a whole number from 1 to 200 |

**Client.** `export [CURSOR] [--no-bodies] [--limit N]` prints one page. The query names only what was given, in the
order `after`, `bodies`, `limit`. A `--limit` that is not a whole number from 1 to 200 is refused before any request.
The client reads a page of up to 8 MiB: a page always holds its first item, and a 1 MiB body with every byte
escaped is six times its size.

**MCP.** An `export` tool on the same handler, with `after`, `bodies` and `limit`.

**JSON only.** Rendering, for example as Markdown, is the caller's business.

## Notes for the implementation

- `ExportItems` already applies the copy rule: all copies to their sender, the caller's own copy otherwise. What
  changes:
  - the cursor moves from created time to `seq`;
  - the receipt fields are added;
  - a full page ends with `next` instead of failing with "page required".
- **Gap in the cases.** A case with an older-dated late arrival needs mail that enters the store with an older date. No
  public route a case can drive does that today. The daemon case pins the property it can reach: a message that arrives
  after a page's `next` appears exactly once on resume. A store-seeding step in the runner, or an import route, would
  let a case pin the older-dated variant. This is listed as open.
