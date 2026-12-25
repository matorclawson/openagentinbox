package console

import (
	"database/sql"
)

// fencedTables are the console tables that a request writes for a person or an agent: accounts and sign-ins,
// names and addresses, pairing and onboarding, read state and outgoing email. The delivery store fences its own mail
// tables; these follow it, because a fenced store has moved. The delivery health tables (host_probes,
// listener_checks, mail_alerts) are left writable: they hold what this daemon observes of its listeners and overdue
// requests, not mail or identity. The expiry log (expiry_log) is left writable too: it records the requests this
// daemon closed, by its expiry sweep, by the owner's expire route and by the owner's close of a state. A table that
// this store has not created is left out.
var fencedTables = []string{
	"owner", "sessions", "attempts", "agents", "enrollments", "enrollment_requesters", "ticket_joins",
	"roster", "roster_binding", "paired_cli", "onboarding", "addresses", "mailbox_ids",
	"message_readers", "mail_receipts", "count_readers", "mail_defaults", "mail_domains",
	"mail_sender_policy", "email_outbox", "email_original", "email_files", "email_decisions", "lifecycle",
	"archived_boxes", "archive_log", "admin_calls", "system_notices",
}

// installFence makes a write to a console table fail while the store is fenced, as the same name of failure
// that a write to a mail table already gives, which a request answers with 503.
//
// A read that records its first open checks for the fence and then writes. A fence set between the two (by
// another process writing the fence into the store file) makes that write fail, so that one read answers 503 instead of its message; the
// same read again is served, now without the open being recorded. A store fenced before the read is served without
// recording the open.
func installFence(db *sql.DB) error {
	rows, err := db.Query(`SELECT name FROM sqlite_master WHERE type='table'`)
	if err != nil {
		return err
	}
	have := map[string]bool{}
	for rows.Next() {
		var name string
		if err = rows.Scan(&name); err != nil {
			rows.Close()
			return err
		}
		have[name] = true
	}
	if err = rows.Err(); err != nil {
		return err
	}
	rows.Close()
	for _, table := range fencedTables {
		if !have[table] {
			continue
		}
		for _, op := range []string{"INSERT", "UPDATE", "DELETE"} {
			q := `CREATE TRIGGER IF NOT EXISTS fence_` + table + `_` + op + ` BEFORE ` + op + ` ON ` + table +
				` WHEN EXISTS(SELECT 1 FROM meta WHERE key='fence') BEGIN SELECT RAISE(ABORT,'store fenced'); END;`
			if _, err = db.Exec(q); err != nil {
				return err
			}
		}
	}
	return nil
}
