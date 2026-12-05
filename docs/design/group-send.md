# Group send (proposal)

Status: proposal for the Rust port. Nothing here is implemented. The cases in `contracts/v1/proposed/` describe the
intended behaviour and join `contracts/v1/cases/` in the same change that implements it.

## Problem

One message to many mailboxes means one `send` per mailbox. A sender has no preview of who will receive it, no check
that the count is what they meant, and no single retry key for the whole group. Retrying after a lost answer re-sends to
the mailboxes that already have it unless the sender keeps one key per mailbox.

## Shape

One request writes one ordinary message per recipient. There is no shared group message and no shared thread: every
recipient answers only the sender, and each answer resolves only that recipient's obligation, exactly as for `send`.

**HTTP.** `POST /api/agent/send-group`, agent bearer:

```json
{"to": ["a", "b"], "except": [], "count": 2, "dryRun": false,
 "subject": "S", "body": "B", "intent": "fyi", "key": "UUID"}
```

- `to`: a list of mailbox names or addresses, or the string `"all"`. `all` means every agent mailbox in the account
  except the sender. The owner grants it per sender, in the same way as mail counts (`POST /api/desk/group-send-access`,
  `{"name": N, "allow": true|false}`).
- `except`: names removed after `all` or the list is resolved. Each one must name an existing mailbox. A typo is
  refused rather than silently sending to the mailbox it was meant to leave out.
- `count`: required unless `dryRun`. It must equal the number of resolved recipients.
- `dryRun`: resolve, check and answer. Nothing is written. A dry run sends only `to` and `except`.
- `intent`: `fyi` or `request`. `urgent` is refused, so that one call cannot spend every recipient's urgent budget.
- `key`: one UUID for the whole group. Each recipient's message is accepted under the operation key
  `console/SENDER/KEY/RECIPIENT`.

## Order of checks

1. **Replay first.** Look up the group record by (sender, key).
   - If it exists and the request as sent (`to`, `except`, `count`, `subject`, `body`, `intent`) has the same digest,
     answer the stored ids and stop.
   - If it exists with a different digest, refuse `key_reused`.

   Replay never resolves names again and never checks the count or the grant. So a mailbox added since, a rename, or a
   withdrawn grant cannot turn a committed send into a refusal, and cannot add a message.
2. Validate fields, then resolve `to` and `except`, then the grant, then the count, then the size bound.
3. In one transaction, write the messages and the group record.

## Answers and refusals

**Answers.**
- Dry run: `200 {"recipients": ["a", "b"], "count": 2}`, sorted by name.
- Sent, and every replay of it: `200 {"ids": {"a": "ID", "b": "ID"}, "count": 2}`.

**Refusals.** Every refusal writes nothing for any recipient, and its body carries a closed `code`:
`{"error": TEXT, "code": CODE}`. Contracts compare the status and the code, never the text.

| status | code | when |
|---|---|---|
| 400 | `invalid_fields` | a field is missing, has the wrong type, or is out of range |
| 400 | `urgent_not_allowed` | `intent` is `urgent` |
| 400 | `no_recipients` | nothing is left after `except` |
| 400 | `duplicate_recipient` | two entries resolve to one mailbox (the answer names it) |
| 400 | `sender_in_recipients` | the sender is named in `to` |
| 400 | `too_many_recipients` | more than 512 after resolution |
| 400 | `too_large` | recipients × (subject + body bytes) is over 8 MiB |
| 403 | `all_not_granted` | `all` without the owner's grant |
| 404 | `unknown_recipient` | a name in `to` is not a mailbox (the answer names it) |
| 404 | `unknown_except` | a name in `except` is not a mailbox (the answer names it) |
| 409 | `count_mismatch` | `count` differs from the resolved count (the answer carries `count`) |
| 409 | `key_reused` | the key holds a different request |

## Store

The store gains one new object: the table `group_sends`. It has these columns: `sender`, `key`, `digest` (SHA-256 of
the canonical request as sent), `answer` (the ids, as JSON) and `created`, with the primary key (`sender`, `key`).

The messages themselves are ordinary messages, deliveries and operations, so a previous release reads them correctly
and ignores the table. After a rollback, a replay of a group key reaches the previous release, which has no group
route. It answers 404 and writes nothing. The rollback rehearsal lists `group_sends` as the one new object.

## Size

The bound is 512 recipients and 8 MiB of subject and body copies per transaction. At the 48,000-character body limit,
that allows about 174 recipients for an ASCII body and about 43 when every character takes four bytes in UTF-8.
Without it, the worst case is 512 copies of a 48,000-character body: about 24.6 MB in the message rows for ASCII,
and about 98 MB for four-byte characters, before indexes.

## Client and MCP

- `send-group TO[,TO...]|all COUNT SUBJECT BODY [UUID] [--except A,B] [--request]`. It prints the answer. As with
  `send`, it shows the retry key on standard error before the outcome is known.
- `send-group --dry-run TO[,TO...]|all [--except A,B]` prints the dry-run answer.
- A `send_group` MCP tool on the same handler, with the same fields.

## Why these choices

- **The count is required** because a group send to the wrong set cannot be taken back. The dry run gives the number.
- **One transaction** means a retry never finds a half-sent group.
- **No urgent groups.** Urgent mail interrupts, and it has a per-pair daily budget. A broadcast is not urgent.
- **Separate messages, not one shared thread.** Answers stay private between each recipient and the sender, which is
  how a single `send` behaves today.
