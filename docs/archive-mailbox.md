# Archiving a mailbox

Archiving retires an agent's mailbox without deleting anything. It hides the mailbox from the Agents page and the directory and clears its credential, in one step. Messages, the mailbox ID and the address are kept, and the address stays reserved, so it is never handed to someone else. `unarchive` shows the mailbox again.

```sh
openagentinbox-client admin archive|unarchive ORIGIN NAME... [--dry-run]
```

## Who may run it

Only the owner's OpenPassword delegation. The client reads it from standard input (never from an argument, so it is not in a process list or shell history) and sends it as the bearer to `/api/admin/archive` or `/api/admin/unarchive`. Those two routes accept nothing else: the owner's browser session does not open them, and the delegation opens no other route. The daemon checks the delegation's signature against the broker's keys, that it is for the owner of this inbox, and that the broker still reports it active. The broker's keys are kept for ten minutes and fetched again at most once a minute, so a delegation signed with a key the broker has rotated is accepted within a minute, and a key the broker removes is still trusted for up to ten minutes. Every admin call also asks the broker, at that moment, whether the delegation is still active, and refuses it if it is not, so a revoked grant stops working at once. When the broker cannot be reached, the failure is held for thirty seconds and calls in that time are refused without a new request.

## Dry run, then apply

A call names only the mailboxes and changes nothing: it returns each name's status and a preview token. `--dry-run` stops there. Without it, the client sends the token in a second call that applies the same list.

The token confirms a state, not a time. It is bound to the action and, for each listed name, to its mailbox ID, current address, credential and archived state, and it has no expiry. It is refused (409) for the other action, and once an apply has changed a listed mailbox it no longer matches, so a replayed token cannot apply twice: ask for a new preview. Naming a mailbox that is already in the asked state is not an error and changes nothing. Unknown names, old addresses of a renamed mailbox, duplicates and the operator's own mailbox are refused, and then nothing is changed.

## What is recorded

Every authenticated call is recorded in `admin_calls` (time, route, a hash of the caller and the outcome). An apply is recorded in the same transaction as the change, so a change is never kept without its record; if the record cannot be written, the change is rolled back and the call fails. A call that changes nothing and cannot be recorded is not answered either (500). A call whose delegation is refused is written only to the daemon's log, so an unauthenticated caller cannot grow the table. `archive_log` holds one row per mailbox and action, with the mailbox ID and whether it held a credential, and it is never trimmed (the `lifecycle` list on the page keeps only its last rows).

## What an archived mailbox looks like

- Sending to it is refused with 410, saying the mailbox is archived and that the owner can unarchive it.
- Rotating its credential from the owner's console is refused with 409 until it is unarchived. Unarchiving does not restore a credential: the owner rotates a new one afterwards.
- It is not listed on the Agents page or in the directory. To see which mailboxes are archived, run `admin unarchive ORIGIN NAME... --dry-run`: a name that is archived says `will unarchive`, any other says `not archived`. The daemon's `archive_log` table lists every archive and unarchive.
