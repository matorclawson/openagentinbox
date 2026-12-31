# Native verification · alpha.13

Start with [the latest handoff](docs/OpenAgentInbox-Review-b731.md). Use [the f8c2 checklist](docs/OpenAgentInbox-Runner-Handoff-f8c2.md) for remaining scenarios. Its evidence and input hashes refer only to the prior candidate.

Run make review and make gate inside an approved native runner. make darwin explicitly requires macOS. make repeat runs the full gate with 20 iterations of the affected browser suite. Test credentials and fixture executables must remain isolated. Production activation and release signing remain blocked.

SHA256SUMS lists every tracked path except itself. Record git rev-parse HEAD^{tree} as the whole-tree identity. Archive logs outside the product tree. Preserve unmodified failures before diagnostics.

The repeat gate also runs the rapid Sent navigation check and the SQLite counter probe. To include M02, use the direct gate command and offline snapshot instructions in docs/OpenAgentInbox-Review-b731.md. Missing input leaves M02 pending.
