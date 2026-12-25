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
// person's or agent's send has a UUID, and imported mail is keyed by its message ID.
func backfillNotices(db *sql.DB) error {
	for _, kind := range []string{"deadline", "expiry", "listener-silent", "wake"} {
		// "0" follows "/", so this is every key with the prefix, read from the key's index.
		if _, err := db.Exec("INSERT OR IGNORE INTO system_notices(id) SELECT message_id FROM operations WHERE op_key>=? AND op_key<?", kind+"/", kind+"0"); err != nil {
			return err
		}
	}
	return nil
}
