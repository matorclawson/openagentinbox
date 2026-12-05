# Proposed cases

Cases for behaviour that is designed but not built. `scripts/conformance.py` does not run this directory. A case moves
to `../cases/` in the change that implements it, and must pass there against every implementation. Refusals are
checked by status and closed `code` in `api` steps; client runs check only the exit status, as in `../cases/`.

| case | design |
|---|---|
| `client.mail.group-send` | [group send](../../../docs/design/group-send.md): the request, exceptions, intent and key |
| `client.mail.group-dry-run` | the dry run sends only the recipients and writes nothing |
| `client.mail.group-refused` | refusals by the server, and by the client before any request (urgent, a count that is not a number) |
| `client.mail.group-send-daemon` | against a real store: every refusal code with nothing written for anyone, replay across implementations, a changed request refused, an all replay after a new mailbox joined, per-recipient answers |
