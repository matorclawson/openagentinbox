# Pomar mail bridge

Delivers OpenAgentInbox messages to one Pomar seat as turns and replies with the outcome. Ported from `pomar mail-bridge` at Pomar `2376f89e`.

    openagentinbox-pomar-bridge --mailbox NAME --seat SEAT --venue DIR --allow-sender NAME \
      --subject-prefix TEXT --since SEQ --out DIR [--policy FILE] [--once]

`--mailbox` is a local `openagentinbox-client` profile. `--oai` and `--pomar` name other client and Pomar binaries. Without `--policy` every permission request is refused. Inbox pages are read back to `--since` on every poll, so keep it recent.

Claims are kept in `~/.local/state/openagentinbox/pomar-bridge/` (`XDG_STATE_HOME` is ignored, but `HOME` is trusted: run a seat's bridge with the same `HOME` every time, or it starts a second ledger), one mode-0700 directory per canonical venue and seat. A seat held by an unresolved claim takes no input until `--reconcile ID`, with `--without-diff` if its diff cannot be recovered.

## Moving from the built-in bridge

Claims held by `pomar mail-bridge` are not read. Resolve them with Pomar and stop that bridge first, then give `--since` the last mailbox sequence it handled so no message runs twice. This bridge refuses to start while the built-in one already holds the seat, and writes nothing inside the venue. That check is one-way and made once: a built-in bridge started afterwards is not stopped, and neither is a bridge run by another user. Run one bridge per seat.

## Not yet covered

Codex app-server seats need a direct `pomar` turn start in place of `acp-bridge`.

## Check

    make verify-pomar-bridge
