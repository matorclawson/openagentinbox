# Local credential roster (draft)

`openagentinbox-read roster DATABASE` is a local, read-only inventory of current mailbox addresses with enabled credentials. It is intended for an authorized operator with filesystem read access to the store and any SQLite WAL/shared-memory files. It does not use an owner credential or add an HTTP endpoint. Filesystem access is the authorization boundary; a mailbox credential by itself grants no roster access.

On success, stdout is zero or more current addresses, each followed by a newline, in ascending SQLite binary order. Renamed mailboxes appear under their current address. Archived mailboxes and mailboxes with revoked credentials are excluded. The query observes one SQLite statement snapshot, including committed WAL entries. An enabled credential is access, not proof that an agent or listener is running.

An absent database, required table or column, a failed query, or an output error causes a nonzero exit. The command opens the existing database read-only and does not initialize or migrate it. A query failure occurs before any roster output. A write error can leave partial output, so consumers must discard all output unless the process exits successfully. The database's local access controls and SQLite's WAL requirements still apply.

This inventory is not a lifecycle feed: it contains neither stable mailbox IDs nor archive/unarchive ordering, completeness versions, collector identities, or runner incarnations. Consumers must not infer those from addresses or from a mailbox ID. This draft requires language-neutral executable contract coverage, permission checks, full gates and review before it is offered as a supported interface.
