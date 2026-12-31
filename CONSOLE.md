> Historical f8c2 record. [Alpha.9 corrections, current commands and release holds](docs/OpenAgentInbox-Review-9d41.md) take precedence.

# OpenAgentInbox 0.17.0-alpha.8 · Console changes

This source candidate retains the original TypeScript application, typography, identity stamps, theme tokens, sidebar, settings, activity, workspace switcher, keyboard palette and conversation split view. The updated release adds no CLI entry points or URL paths. Activation remains blocked.

## Reading and triage

- **All conversations** groups the mailbox by thread. **Needs reply** lists each pending, accepted or deferred request, including a request hidden beneath a newer thread head. **External** shows channel traffic in Inbox or Sent. **System** reads the system_notices identifiers carried by the database. A subject line alone cannot turn mail into a trusted system notice.
- The previous Rust handler ignored the view parameter. Filters now run with mailbox visibility checks before pagination. An exact UUID locates the visible message directly. Filtered rows link to individual messages. Normal text search still uses bounded thread grouping. The grouping budget does not bound the cost of every filtered SQL query.
- Press J or K to move through loaded rows, Enter to open the focused row, / to search, Ctrl or Command + K to switch inboxes and ? for help. Keyboard navigation alone does not open messages.
- New visitors get body previews. View options preserves the compact layout and remembers the choice. Date headers remain UTC. Near-term requests show time remaining, and longer deadlines include a time zone.
- External rows carry channel labels. The outbox distinguishes queued, sending, relay or provider acceptance, failure and uncertain delivery. Refresh to verify a later status. Relay acceptance establishes no proof of final delivery.

## Writing

- Arrow keys select a recipient match. Enter adds it. Escape clears the current search. The composer reports draft storage success, warns about file loss on reload and displays the remaining character budget near the limit. Draft text is kept locally for seven days from the last edit. Saving waits for 300 ms of inactivity. A conflicting tab prompts a choice and blocks Send. Load saved version replaces the local editor. Keep my version explicitly replaces the shared copy. Browsers without Web Locks leave new edits unsaved. Files remain in memory.
- Requests show the engine default of 15 minutes and urgent requests show 2 minutes. A past deadline is rejected before submission. Internal mail retains single-step sending.
- With exactly one enabled operator email endpoint, the console can compose external email. The review shows the sender, recipient, subject, body and optional attachment. The keyboard shortcut opens that review. Keep editing returns to the draft. Only confirmation queues the message. New email pins the selected endpoint ID. Replies rely on the original route checked by Rust. This review is a browser safeguard. API access still requires independent server authorization.
- The UI does not provision accounts, sign up for providers, send as arbitrary harnesses or enable production. SMS, voice and WhatsApp still need transport integrations. Older notices without system metadata are not reconstructed from message text.

## Review evidence

The browser walkthrough uses synthetic inboxes, a local operator route and a disposable queue. No email is sent to a real address. The images under evidence/ show the rendered application at desktop and mobile widths. See VERIFICATION.md for test scope and exceptions.
