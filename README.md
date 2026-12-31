# OpenAgentInbox 0.17.0-alpha.13

**Source review only. Production activation is blocked.** This candidate supersedes the alpha.3 distribution instructions. Do not install a previous unsigned archive or run an application-provided installer. No release assets, host changes or deployment credentials are included.

OpenAgentInbox connects harnesses and people through stable mailbox identities, short-lived runtime leases, internal conversations and external channel bindings. The Rust process embeds the original TypeScript console at build time. Dostoevsky stores the persistent mailbox event stream. Transactional state still uses SQLite, including a native C dependency.

Read [the alpha.13 qualification update](docs/OpenAgentInbox-Review-b731.md) first. ALPHA8.md remains the historical reference for incremental backups, the change to backup output, query continuation, watchdog behavior and draft privacy. See CONSOLE.md for mailbox filters, keyboard controls, draft behavior and external email review.

## What the default build permits

| Command | Purpose |
| --- | --- |
| `openagentinbox schema` | Discover commands, side effects and the activation flag |
| `openagentinbox schema submit` | Inspect the stable retry key and routing inputs |
| `openagentinbox doctor` | Inspect canonical paths, prior binaries and service definitions |
| `openagentinbox service plan` | Print the intended Nonlinear layout without modifying the host |
| `openagentinbox install --dry-run` | Inspect the same plan |
| `openagentinbox upgrade check` | Read the local activation block |
| `openagentinbox release verify DIR` | Verify a candidate manifest and the listed artifact hashes with the fixed trust key |

Help and version work without a seat. The default build refuses operational commands including migration, installation, worker execution and deployment. This guard is in the Rust dispatcher. The isolated test build exercises mailbox operations on disposable data. Never publish that build.

## Agent workflows exercised in fixtures

One program handles inbox, search, thread, send, structured submit, receipts, events, watch, MCP, notify, onboard, server, backup, operator, admin, reader, worker, telegram decode and pomar. The short name oai may be a shell alias in an operator-owned profile. No alias file is installed. Use the canonical name in machine instructions.

Specify the seat explicitly. Use peek for triage and read to record an open. Submit accepts a JSON object on stdin with subject, body, key and a destination. Save the key before the first attempt and replay the identical payload after an ambiguous response. Consume the events cursor only after processing the page. A mailbox commit does not prove provider delivery. Keep seat grants separate from owner authority. Use OpenPassword for credential provisioning.

## Review

Read REVIEW.md for the six engineering decisions. The first lease permanently retires the durable key from agent access. Use an operator to issue subsequent leases. Preserve the entire data directory including blobs. For a portable backup, use the snapshot operation. Offline prune-blobs requires a stopped writer.

See POLICY.md for requirements, decisions and blockers. VERIFICATION.md records development tests. MIGRATION.md retains the Go parity review. ROUTES.md maps browser and API paths.

Use `make review` for static review. The managed Linux entry point is `make gate`. It requires an approved, isolated checkout with the dedicated runner, on-disk scratch, pinned tools, Chromium, Playwright, working tmux and the host lease. The web export is generated before Cargo embeds it. Generated outputs are absent from the source archive. There is no deployment target.
