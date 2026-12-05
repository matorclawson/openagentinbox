# Clearing a backlog (proposal)

Status: proposal for the Rust port. Nothing here is implemented. The cases in `contracts/v1/proposed/` describe the
intended behaviour and join `contracts/v1/cases/` in the same change that implements it.

## Problem

A mailbox that was away, or that just joined with imported history, can hold hundreds of unread messages. Today the only
way to bring the unread count down is to `read` each one. Reading a message is a claim that it was read: the sender's
receipt shows `opened`. A recipient that clears a backlog without reading it has no honest way to say so.

## Shape

A clear marks the caller's own unread deliveries as **cleared**. It does not mark them opened.

- **Unread.** A cleared delivery no longer counts as unread in `mail-counts` or in the inbox's unread state.
- **Sender's view.** The receipt gains `"cleared"`, in milliseconds, with 0 for "not cleared", like `"opened"`. A
  cleared message shows `"opened": 0`, so the sender can see it was set aside, not read.
- **Obligations.** Requests stay pending. A clear never writes `state`, `due` or `replied`. Escalation reads `state` and
  `due`, so it is unchanged. Only a reply or a `request-action` resolves a request, as today.
- **Listener checks.** The silent-listener check reads `opened`, so it keeps treating a cleared delivery as unopened. A
  clear says the person is present; it says nothing about whether their listener works.
- **Later reads.** A later `read` of a cleared message marks it opened as usual and keeps `cleared`.

**HTTP.** `POST /api/agent/clear`, agent bearer:

```json
{"through": 4211, "from": ["a"], "intents": ["fyi", "request"], "count": 40, "dryRun": false, "key": "UUID"}
```

- `through`: required. It is a position in this store's arrival order: the `seq` that inbox rows carry. The bound is
  inclusive.
  - Arrival order is the order this store accepted the messages, not their own `at`. Imported and relayed mail can
    carry an older date than its arrival.
  - Mail that arrives after the dry run has a higher `seq`, so it is never in the set.
- `from`: optional. Only these senders.
- `intents`: optional, default `["fyi", "request"]`. Urgent mail is cleared only when `"urgent"` is listed.
- `count`: required unless `dryRun`. It must equal the number of matching deliveries.
- `key`: required unless `dryRun`. A UUID, as for every write.
- At most 5000 deliveries per call.

## Order of checks

1. **Replay first.** Look up the stored operation by (mailbox, key).
   - If the request as sent (`through`, `from`, `intents`, `count`) has the same digest, answer the stored answer and
     stop.
   - If not, refuse `key_reused`.

   A retry after a lost answer is therefore told what happened. It is never recounted, so a late arrival can never make
   it clear mail the caller did not preview.
2. Validate the fields, then count the matching deliveries, then compare `count`.
3. In one transaction, set `cleared` on every match and store the answer under the key.

## Answers and refusals

**Answers.**
- Dry run: `200 {"count": 40, "first": SEQ, "last": SEQ}`, the arrival positions of the matches, or 0 when there are
  none.
- Cleared, and every replay of it: `200 {"count": 40}`.

**Refusals.** Each writes nothing, and its body carries a closed `code`.

| status | code | when |
|---|---|---|
| 400 | `invalid_fields` | a missing, mistyped or out-of-range field |
| 400 | `unknown_intent` | an intent that is not `fyi`, `request` or `urgent` |
| 400 | `too_many` | more than 5000 matching deliveries (the caller moves `through` back) |
| 409 | `count_mismatch` | `count` differs from the matching count (the answer carries `count`) |
| 409 | `key_reused` | the key holds a different request |

## Store and rollback

**New objects**, as listed for the rollback rehearsal:
- the column `mail_receipts.cleared` (INTEGER, nullable), added with ALTER TABLE ... ADD COLUMN;
- the table `clear_operations`, with `mailbox`, `key`, `digest`, `answer` and `created`, and the primary key
  (`mailbox`, `key`).

**What changes meaning.** One query: the unread part of the mail-counts query adds `AND r.cleared IS NULL`. The inbox
row, message and receipt answers add the `cleared` field.

**What does not change.**
- `deliveries.noticed_at`, `answered_at` and `owed`.
- The `mailbox_counts` table and its three triggers. Today no product route shows them: only the store's legacy views
  and digests read them, and they keep counting a cleared delivery as unread. If the Rust port puts those counters
  behind a product route, it must decide then whether `cleared` counts. This note does not decide it.
- `mail_receipts.opened`, `replied`, `state` and `due`.

**A previous release on a store with cleared rows.** Every `mail_receipts` statement in the current release names its
columns, so it reads and writes correctly with the extra column, and it ignores `clear_operations`.
- It shows cleared mail as unread again.
- A read there sets `opened` and leaves `cleared` as it was.
- It writes nothing that contradicts a cleared mark.

**After the previous release is upgraded again,** the cleared marks are back as they were.

**Before finalize,** the hot-swap rule holds: the new release writes only the new column and the new table, and the
previous release reads both correctly by ignoring them.

## Client and MCP

- `clear THROUGH COUNT [UUID] [--from A,B] [--request-only] [--urgent]`. As with `send`, it shows the key on standard
  error before the outcome is known.
- `clear --dry-run THROUGH [--from A,B] [--request-only] [--urgent]`.
- A `clear` MCP tool on the same handler.

## Why these choices

- **Cleared, not opened.** A receipt is evidence for the sender, so it must not claim a reading that did not happen.
- **Requests stay pending.** A backlog clear is the moment obligations are most likely to be lost. Keeping them pending
  means they still show in pending counts and escalate on their deadline.
- **A key, a required count and an arrival bound.** The dry run shows exactly what will change. The key makes a retry
  safe, and the bound keeps later arrivals out.
