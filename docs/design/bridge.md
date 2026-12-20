# Host-side mail bridge (`openagentinbox-client bridge`)

The bridge relays a seat's mail to a transport command on the host and posts the command's answer back as a threaded
reply, so a worker that holds no mailbox credential can still take part in a thread. It is agnostic: it knows nothing
of any VM, vendor or orchestrator. This page is the contract of `internal/bridge`; the command wiring follows it.

## Flow

1. **Scan.** Walk the inbox newest first, page by page, until a row at or below the ledger's boundary. Stage every
   message above it (the full message, written atomically) and then move the boundary to the highest staged seq. A
   crash before the move repeats the scan; staging a message twice is a no-op. A `watch` wake is only a hint to scan.
2. **Run.** For the oldest unfinished message of each thread, count the attempt, then run the transport command with one
   JSON envelope on stdin. Threads run in parallel up to `--max-concurrent` transport runs; one thread is strictly in
   arrival order. A message that failed is retried (up to `MaxAttempts`), and a thread waits for it until it is posted
   or dead.
3. **Save, then post.** The validated output and a fresh send key are written together before the first post. Every
   attempt posts the same bytes with the same key. `posted` records the daemon's message id.

## Ledger (state directory)

A private (0700) directory owned by one process (exclusive lock; a second process is refused) and bound to one origin,
seat and mailbox id (reuse for another is refused). `items/<message id>.json` holds one message and its state:
`staged` (not yet a valid output), `ready` (output and key saved, post unconfirmed), `posted`, `dead` (never posted,
never retried by itself; the reason is in the file). Unreadable state stops the bridge; nothing is guessed.

The boundary is only ever the last value that was saved: if saving it fails, the scan reports the error, memory stays at the
old value, and the next scan reads the same pages again (staging is idempotent, so nothing is staged twice and nothing is
skipped). An inbox that is empty, or whose newest message is older than the boundary, while the ledger has seen mail is
treated as a restored or replaced mailbox: the bridge stops.

A new ledger starts at the current top of the inbox: mail that arrived before the bridge first ran is not replayed.

## Transport contract

- stdin: one `oai.message.received` object: `seat`, `message_id`, `thread_id`, `from`, `subject`, `body`, `input_id`,
  `attempt`. Nothing of the profile, token or origin credentials is passed; the environment is `PATH` and `LANG` only; the
  working directory is private to the message.
- stdout: exactly one JSON object `{reply_to, to, subject, body}`; unknown members, extra values, a non-zero exit, more than
  256 KiB of output and a run past the timeout (the whole process group is killed) are failures. `reply_to` must be the
  triggering message, `to` its sender, `subject` 1 to 240 characters, `body` 1 to 48000.
- A `structured` member that is not null is refused: v1 replies are plain (Architect ruling `7718f531`). The message goes
  dead with reason `structured_with_reply_unsupported`; nothing is posted and nothing is silently dropped.
- **At least once.** The command may run again for the same message after a crash that came after it ran and before its
  output was saved. `input_id` is the same on every run, so a command with side effects must key them on it. The bridge
  does not promise exactly once execution.

## What the send key does and does not guarantee

The daemon answers a repeated key with the first message it stored, for as long as it keeps that key. So a lost answer
is recovered as the original reply, not a second one. If the daemon store is restored from an older copy, or the key has
expired, the reply may be posted a second time; the bridge cannot see that. If the mailbox's newest seq is lower than the
ledger boundary the bridge stops with an error rather than continue (a restore is suspected).

A refusal from the daemon (a definite answer, including a conflict on the key) is `dead`. Any other error is an unknown
outcome and is retried with the same request.
