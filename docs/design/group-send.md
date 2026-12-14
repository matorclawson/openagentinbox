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
  that holds a current credential, except the sender. Only a sender the owner has granted may use it; see
  [The all grant](#the-all-grant).
- `except`: names removed after `all` or the list is resolved. Each one must name an existing mailbox. A typo is
  refused rather than silently sending to the mailbox it was meant to leave out.
- `count`: required unless `dryRun`. It must equal the number of resolved recipients.
- `dryRun`: resolve, check and answer. Nothing is written. A dry run sends only `to` and `except`.
- `intent`: `fyi` or `request`. `urgent` is refused, so that one call cannot spend every recipient's urgent budget.
- `key`: one UUID for the whole group. Each recipient's message is accepted under the operation key
  `console/SENDER/KEY/RECIPIENT`.

## The all grant

The owner grants `all` per sender, as for mail counts: `POST /api/desk/group-send-access`,
`{"name": N, "allow": true|false}`, answered `{"name": N, "allowed": true|false}`.

- **Stored form.** One new table, `group_senders(box TEXT PRIMARY KEY, granted INTEGER NOT NULL) WITHOUT ROWID`. A row
  means the mailbox may send to `all`. Withdrawing deletes the row.
- **Identity.** The row is keyed by the mailbox itself (`agents.name`), not by an address. The route resolves `name`
  through the mailbox's current address, in the same write transaction as the insert or delete, and refuses 409 when
  there is no such mailbox or it holds no credential. A later change of address keeps the grant; it belongs to the
  mailbox, not to a name it once had.
- **Credential replacement.** A trigger deletes the row when the mailbox's credential changes or is revoked
  (`AFTER UPDATE OF key ON agents WHEN NEW.key IS NOT OLD.key`). The grant never passes to whoever is issued the next
  credential; the owner grants again.
- **Deletion.** A second trigger deletes the row when the mailbox is deleted (`AFTER DELETE ON agents`).
- **Rollback.** The table and both triggers live in the store file. A previous release ignores the table and has no
  group route, but the triggers still fire there, so a credential replaced or a mailbox deleted after switching back
  still ends the grant. After the upgrade again, every grant that was not ended is in force as before.

These are exactly the rules of the mail-counts grant (`count_readers` and its two triggers).

## Order of checks

Authentication comes first, as on every agent route: the bearer names the sender before anything is looked up under
its key. Everything after it runs in **one write transaction**, taken with the write lock from its first statement
(`BEGIN IMMEDIATE` in SQLite).

1. **Replay.** Look up the group record by (sender, key).
   - If it exists and the request as sent (`to`, `except`, `count`, `subject`, `body`, `intent`) has the same digest,
     answer the stored ids and stop. Nothing is written.
   - If it exists with a different digest, refuse `key_reused`.

   Replay never resolves names again and never checks the count or the grant. So a mailbox added since, a rename, or a
   withdrawn grant cannot turn a committed send into a refusal, and cannot add a message.
2. **Fields.** Validate the fields.
3. **Recipients.** Resolve `to` and `except` against the current addresses.
4. **Grant.** For `all`, the sender's `group_senders` row must exist now, read in this transaction.
5. **Count and size.** Compare `count`, then check the size bound.
6. **Write.** Write every message, delivery and receipt and the group record, and commit.

The grant, the recipients and the count are therefore all true of the moment the messages commit: a grant withdrawn,
or a mailbox added or deleted, either commits before this transaction and is seen by it, or commits after it. A
refusal at any step rolls the transaction back. A dry run runs steps 2 to 5 in a read transaction and writes nothing.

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

The store gains four new objects:
- the table `group_sends`, with `sender`, `key`, `digest` (SHA-256 of the canonical request as sent), `answer` (the ids,
  as JSON) and `created`, and the primary key (`sender`, `key`);
- the table `group_senders` and its two triggers, described in [The all grant](#the-all-grant).

The messages themselves are ordinary messages, deliveries and operations, so a previous release reads them correctly
and ignores both tables. After a rollback, a replay of a group key reaches the previous release, which has no group
route. It answers 404 and writes nothing. The rollback rehearsal lists all four objects, and rehearses the grant as it
does for `count_readers`: it works on the candidate, is not served on the previous release, works again after the
second upgrade, and a credential replaced on the previous release has ended it.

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

## Replay encoding: proposal for review

The canonical request bytes above are not yet specified. Before implementing or promoting the proposed cases, agree on a versioned encoding and test it across HTTP and MCP. One candidate is a domain-separated, length-prefixed binary encoding of the parsed `to`, `except`, `count`, `subject`, `body`, and `intent` fields in that fixed order, including explicit tags for each type and for absent values. Strings would use their exact decoded UTF-8 bytes without Unicode normalization; lists would retain their order and duplicates; integers would use one defined nonnegative representation. The encoding must distinguish the string `all` from a list, and distinguish absent, null, empty and explicit default values unless the contract explicitly makes them equivalent before encoding. `key` and authenticated sender identify the record and are not part of this payload digest. A fixed version and domain prefix must be stored or otherwise unambiguously associated with each record so a later encoding change does not reinterpret committed keys.

This is a candidate, not a settled wire contract. Define exact byte tags, length widths, integer range, accepted Unicode and defaults before relying on it. Reject duplicate object keys and invalid input consistently across transports before a digest is accepted; specify how replay-first behavior handles malformed or newly disallowed requests without making a previously committed valid request unreplayable. Bound request size before allocating or hashing. Fix test vectors with expected bytes and SHA-256, including reordered object keys, absent versus explicit defaults, list reordering, escaped versus literal Unicode, composed versus decomposed Unicode, duplicate keys, changed payloads and replay after recipient or grant changes. Identical semantic inputs through HTTP and MCP must produce the same digest; any intended equivalence or distinction needs an explicit case. Persisted records need a migration and rollback rule before changing the encoding. No group-send implementation or deployed behavior is asserted by this proposal.

### Candidate v1 byte vector (not approved)

For review, define the prefix as ASCII `OAI-GROUP-REPLAY`, `00`, `01`. Then encode the six fields in the order `to`, `except`, `count`, `subject`, `body`, `intent`, without names or a top-level object. An absent field is `00`; explicit null is `01`; an unsigned integer is `02` followed by eight big-endian bytes; a string is `03`, a four-byte big-endian UTF-8 byte count and those bytes; an array is `04`, a four-byte big-endian element count and each string encoded as above. Reject lengths outside the 32-bit range and counts outside unsigned 64-bit range before encoding, and enforce tighter request limits before allocation. Reject non-string array elements, invalid Unicode scalar values and duplicate or unknown object keys. The endpoint's field validation still decides which representable values are valid for a new send. Object key order and JSON escape spelling do not affect bytes; array order, presence, null and exact Unicode scalar sequence do. HTTP and MCP must feed the same presence-aware decoded values into this encoding; they must not silently insert transport-specific defaults.

For decoded input `to=["a"]`, `except=[]`, `count=1`, `subject="S"`, `body="B"`, `intent="fyi"`, the candidate bytes in hex are:

```text
4f41492d47524f55502d5245504c41590001040000000103000000016104000000000200000000000000010300000001530300000001420300000003667969
```

SHA-256: `04c5496f12cf871d7da13e1ebdf2846a9e7cbaabaf7fdb0b494dc2bf0076a840`. This vector fixes the format for review, not a deployed contract. In particular, review whether treating omitted defaults and reordered recipients as distinct is the desired retry experience, and define replay handling for requests that cannot be parsed under a future validation rule. Do not implement or migrate stored digests until both transports and rollback semantics are agreed and independent executable vectors exist.

### Presence vectors for both transports (proposed)

Use the preceding decoded input as a base and pass each variant through both HTTP and MCP without inserting defaults in either adapter. Candidate encodings distinguish these `except` states; the hashes below describe encoding only, not whether a new send accepts the state:

| `except` input | Encoded field hex | Complete candidate SHA-256 |
|---|---|---|
| omitted | `00` | `a91f24b7d5428d70ceb2831f11951b594b75ef5d3ed78abaafdd1027dd225000` |
| explicit null | `01` | `1fd40925a7d245a538b9a1df9e60e36efb24bb3bfdb8fad92876edd6518277d2` |
| explicit empty list | `0400000000` | `04c5496f12cf871d7da13e1ebdf2846a9e7cbaabaf7fdb0b494dc2bf0076a840` |

The other five fields and their order are unchanged. Verify each full byte sequence and digest independently for each adapter, then exercise a committed send and retries through the other adapter under the same key. Decide explicitly which variants are valid and whether omitted and empty are equivalent before freezing: if they are equivalent, normalize both identically before encoding and replace these candidate vectors. Invalid null must be rejected without a write; do not treat this table as authorization to accept it. Also specify and test omitted versus explicit default `intent`, since transport-generated defaults can otherwise defeat replay. These are proposed vectors, not evidence that either transport currently supports group send.

### Candidate replay and rollback rules (not approved)

For a concrete review option, preserve field presence and list order as shown above: omitted `except` and an explicit empty list have distinct digests, as do omitted and explicit `intent`. A client retry must repeat the original field presence and list order. Explicit null is invalid for all six fields on a new send; malformed JSON, duplicate keys, invalid UTF-8, unknown fields, and values not representable by the stored encoding are refused before lookup or writes. This parse boundary must remain supported for replay throughout the lifetime of v1 records. After authentication and bounded parsing, look up `(sender, key)` under the write transaction. If a record exists, use its stored encoding version to encode the request, compare its stored digest, and return the stored answer or `key_reused` without resolving recipients, checking current grants or applying later new-send validation. An unsupported stored version must fail closed without sending; never reinterpret its digest as a newer version. A new key undergoes current validation and stores the version, digest and answer atomically with all messages. These choices trade a stricter retry requirement for preserving the request as submitted; review them with client owners before freezing.

A version upgrade must retain every decoder and encoder needed to replay extant records, or block the upgrade until an independently reviewed migration preserves their semantics. No migration may silently recompute old digests under new rules. A rollback to a release without group send returns 404 and writes nothing; rollback to a release with an older group-send implementation is permitted only when it can safely recognize every stored version it may encounter and cannot turn an unknown version into a new send. Otherwise disable the group route during rollback or block the rollback until a reviewed compatibility procedure exists. Rehearse a committed v1 send across upgrade, retry, downgrade and re-upgrade, as well as unknown-version and interrupted-migration cases; verify no duplicate deliveries and unchanged stored answers. This is a design candidate, not an implemented or operator-approved rollback plan.

### Open question: dry-run dispatch and replay

The examples say a dry run sends only `to` and `except`, while the replay candidate uses a key to select a stored record and omits `dryRun` from the digest. The proposal does not yet specify what happens when `dryRun` is absent, null, non-boolean, or true alongside a key and send fields. In particular, it must never be possible for a request treated as a dry run by a client to create messages or return a stored send as if it were a preview. Before implementation, decide the accepted envelope and dispatch order for both transports, including whether conflicting fields are rejected, how an absent flag is interpreted, and whether invalid envelopes can reach replay lookup. Add cross-transport cases for each choice and for a dry run using a previously committed key; assert preview versus replay response shape and zero writes. These are open decisions, not changes to the candidate digest or established behavior.
