package console

import "database/sql"

// system_notices names the mail the daemon wrote itself. The console lists it under System; the agent API still
// delivers it in the inbox, where seats look for it. Each writer records its notice in the mail's own transaction.
const noticeSchema = `CREATE TABLE IF NOT EXISTS system_notices(id TEXT PRIMARY KEY) WITHOUT ROWID;`

const isNotice = "EXISTS(SELECT 1 FROM system_notices sn WHERE sn.id=m.id)"

func recordNotice(tx *sql.Tx, id string) error {
	_, err := tx.Exec("INSERT OR IGNORE INTO system_notices(id) VALUES(?)", id)
	return err
}

// backfillNotices records notices stored by earlier releases. Only the daemon uses these operation keys: a
// person's or agent's send has a UUID. Mail imported from a file store is keyed by its message ID, so a daemon
// notice that came through an import keeps no trace of its origin and stays ordinary mail: subjects are not
// trusted to say who wrote a message. A fenced store has moved and is not written.
func backfillNotices(db *sql.DB) error {
	for _, kind := range []string{"deadline", "expiry", "listener-silent", "wake"} {
		// "0" follows "/", so this is every key with the prefix, read from the key's index.
		if _, err := db.Exec("INSERT OR IGNORE INTO system_notices(id) SELECT message_id FROM operations WHERE op_key>=? AND op_key<? AND NOT EXISTS(SELECT 1 FROM meta WHERE key='fence')", kind+"/", kind+"0"); err != nil {
			return err
		}
	}
	return nil
}
