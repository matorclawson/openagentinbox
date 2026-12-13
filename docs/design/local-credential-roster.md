# Local credential roster (draft)

`openagentinbox-read roster DATABASE` is a local, read-only inventory of current mailbox addresses with enabled credentials. It is intended for an authorized operator with filesystem read access to the store and any SQLite WAL/shared-memory files. It does not use an owner credential or add an HTTP endpoint. Filesystem access is the authorization boundary; a mailbox credential by itself grants no roster access.

On success, stdout is zero or more current addresses, each followed by a newline, in ascending SQLite binary order. Renamed mailboxes appear under their current address. Archived mailboxes and mailboxes with revoked credentials are excluded. The query observes one SQLite statement snapshot, including committed WAL entries. An enabled credential is access, not proof that an agent or listener is running.

An absent database, required table or column, a failed query, or an output error causes a nonzero exit. The command opens the existing database read-only and does not initialize or migrate it. A query failure occurs before any roster output. A write error can leave partial output, so consumers must discard all output unless the process exits successfully. The database's local access controls and SQLite's WAL requirements still apply.

This inventory is not a lifecycle feed: it contains neither stable mailbox IDs nor archive/unarchive ordering, completeness versions, collector identities, or runner incarnations. Consumers must not infer those from addresses or from a mailbox ID. This draft requires language-neutral executable contract coverage, permission checks, full gates and review before it is offered as a supported interface.

## Distribution proposal

The existing installer does not contain `openagentinbox-read`; a source change alone does not put this command on the store host. Before offering it, produce a Linux ARM64 release binary from the reviewed commit and locked dependencies on the approved ARM64 build venue. Retain the commit, tree, toolchain, dependency-lock digest, build command, target, binary digest and gate logs as a provenance receipt. Verify the digest again at installation and exercise the installed binary against a disposable WAL-backed store as the intended unprivileged operator. A release artifact and its receipt need independent review before an operator installs them; this proposal does not authorize installation or access to a production store.

The artifact's upgrade and removal ownership, supported target architectures, reproducibility, and how it joins the signed release inventory remain open decisions. Until those are resolved and the installation and permission tests pass, do not describe the roster as deployed or available to consumers.
