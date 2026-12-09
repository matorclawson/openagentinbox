package console

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"errors"
	"fmt"
	"log"
	"net/http"
	"strings"
)

// Archiving hides a mailbox and revokes its credential in one step. Messages and the mailbox ID are kept, the
// address stays reserved (so it is never handed to someone else), and unarchive undoes the hiding. The tables are
// created with the address tables (addresses.go): archived_boxes is the current state, archive_log is an
// append-only receipt per name (the lifecycle table is trimmed to its last 128 rows), and admin_calls records
// every authenticated call to the admin routes.
//
// A revoked mailbox already refuses console sends (mail.go) and inbound email (email.go): both require a
// credential. Archiving adds the hiding and the receipt, and makes the state reversible.

// agentListQuery is the Agents list of the workspace page: every mailbox that is not archived, with whether it
// holds a credential.
const agentListQuery = "SELECT address,key IS NOT NULL,box FROM agents JOIN addresses ON box=name AND current=1 WHERE box NOT IN(SELECT box FROM archived_boxes) ORDER BY address"

func (s *server) archiveRoutes(add func(string, handler)) {
	add("POST /api/admin/archive", s.adminOnly(func(_ http.ResponseWriter, r *http.Request) (any, error) {
		return s.archiveChange(r, "archive")
	}))
	add("POST /api/admin/unarchive", s.adminOnly(func(_ http.ResponseWriter, r *http.Request) (any, error) {
		return s.archiveChange(r, "unarchive")
	}))
}

// adminPrincipal accepts only an OpenPassword delegation for the owner of this inbox, presented as the bearer.
// It is not a session: nothing under /api/desk/ accepts it, and only the two routes registered with adminOnly do.
func (s *server) adminPrincipal(r *http.Request) (string, error) {
	if s.broker == "" {
		return "", failure{401, "OpenPassword is not configured"}
	}
	v, ok := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
	if !ok || v == "" || len(v) > 8192 {
		return "", failure{401, "Present an OpenPassword delegation as the bearer"}
	}
	principal, _, err := s.identity(r, v)
	if err != nil {
		return "", err
	}
	var owners int
	if err = s.store.Reader().QueryRowContext(r.Context(), "SELECT count(*) FROM owner WHERE principal=?", principal).Scan(&owners); err != nil {
		return "", err
	}
	if owners != 1 {
		return "", failure{403, "This identity does not own this inbox"}
	}
	live, err := s.active(r, v)
	if err != nil {
		return "", err
	}
	if !live {
		return "", failure{401, "The delegation is no longer active"}
	}
	return principal, nil
}

// adminCall is what adminOnly knows about the call in progress. A handler that changes state records the call itself,
// in the transaction that changes it, and sets recorded.
type adminCall struct {
	route, principal string
	recorded         bool
}

type adminCallKey struct{}

// record writes the call's row on tx, so the audit and the change stand or fall together.
func (c *adminCall) record(ctx context.Context, tx *sql.Tx, outcome string) error {
	if _, err := tx.ExecContext(ctx, "INSERT INTO admin_calls(at,route,principal,outcome) VALUES(?,?,?,?)", now(), c.route, c.principal, outcome); err != nil {
		return err
	}
	c.recorded = true
	return nil
}

// adminOnly runs h for the owner's delegation and records every authenticated call. A refused call is only
// written to the process log, so an unauthenticated caller cannot grow the table. A call that changes state is
// recorded in the same transaction as the change (archiveChange); every other authenticated call is recorded after
// it, and one that cannot be recorded fails, so no authenticated call goes unrecorded. A failed record never leaves
// a success behind.
func (s *server) adminOnly(h handler) handler {
	return func(w http.ResponseWriter, r *http.Request) (any, error) {
		principal, err := s.adminPrincipal(r)
		if err != nil {
			log.Printf("admin call %s refused: %v", r.URL.Path, err)
			return nil, err
		}
		call := &adminCall{route: r.URL.Path, principal: hash(principal)[:16]}
		v, err := h(w, r.WithContext(context.WithValue(r.Context(), adminCallKey{}, call)))
		if call.recorded {
			return v, err
		}
		outcome := "preview"
		switch f, isFailure := err.(failure); {
		case err == nil:
		case isFailure:
			outcome = fmt.Sprintf("refused %d", f.code)
		default:
			outcome = "error"
		}
		if _, e := s.db.Exec("INSERT INTO admin_calls(at,route,principal,outcome) VALUES(?,?,?,?)", now(), call.route, call.principal, outcome); e != nil {
			log.Printf("admin call %s not recorded: %v", r.URL.Path, e)
			return nil, failure{500, "The call could not be recorded, so it was not answered"}
		}
		return v, err
	}
}

// archiveChange previews or applies an archive or an unarchive for a list of current addresses, as revoke-batch
// does for a revocation: a call without a preview token changes nothing and returns one (the dry run); a call
// with the token from the same list applies it, and a change to any listed mailbox in between asks for a new
// preview. The token is a digest of the action and, for each listed name, its mailbox ID, current address,
// credential and archived state, so it fits only that action on that list in that state: a token from a preview of
// an archive is refused for an unarchive, and once an apply has changed a mailbox the same token no longer
// matches, so replaying it asks for a new preview (a list that needed no change replays harmlessly). The token
// has no clock: it holds as long as the state does. Unknown names, old aliases, duplicates, the operator's
// address and the operator's mailbox under any address are refused. Naming a mailbox already in the asked state is
// not an error and changes nothing. When the call is recorded (adminOnly), the apply records it in the same
// transaction, so a failed record rolls the change back.
func (s *server) archiveChange(r *http.Request, action string) (any, error) {
	var q struct {
		Names   []string
		Preview string
	}
	if err := input(r, &q); err != nil {
		return nil, err
	}
	if len(q.Names) == 0 || len(q.Names) > 512 {
		return nil, failure{400, "Supply 1 to 512 current addresses"}
	}
	archiving := action == "archive"
	tx, err := s.db.BeginTx(r.Context(), nil)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	type target struct {
		box, id string
		hadKey  bool
	}
	seen := map[string]bool{}
	digest := sha256.New()
	fmt.Fprintf(digest, "%s\x00", action)
	rows := make([]object, 0, len(q.Names))
	todo := []target{}
	conflicts := 0
	for _, name := range q.Names {
		if !nameRE.MatchString(name) || name == s.operator || seen[name] {
			return nil, failure{400, "Invalid, duplicate or protected mailbox name"}
		}
		seen[name] = true
		var id, box, current string
		var key sql.NullString
		var archived int
		err = tx.QueryRowContext(r.Context(), `SELECT i.id,a.box,c.address,g.key,EXISTS(SELECT 1 FROM archived_boxes z WHERE z.box=a.box)
      FROM addresses a JOIN mailbox_ids i USING(box)
      JOIN addresses c ON c.box=a.box AND c.current=1 JOIN agents g ON g.name=a.box WHERE a.address=?`, name).Scan(&id, &box, &current, &key, &archived)
		status := "will " + action
		switch {
		case errors.Is(err, sql.ErrNoRows):
			status = "unknown address"
			conflicts++
		case err != nil:
			return nil, err
		case box == s.operator:
			return nil, failure{400, "Invalid, duplicate or protected mailbox name"}
		case current != name:
			status = "historical alias"
			conflicts++
		case archiving && archived == 1:
			status = "already archived"
		case !archiving && archived == 0:
			status = "not archived"
		default:
			todo = append(todo, target{box, id, key.Valid})
		}
		fmt.Fprintf(digest, "%s\x00%s\x00%s\x00%s\x00%d\x00", name, id, current, key.String, archived)
		rows = append(rows, object{"name": name, "mailbox_id": id, "current": current, "had_credential": key.Valid, "status": status})
	}
	preview := fmt.Sprintf("%x", digest.Sum(nil))
	applied := q.Preview != ""
	if applied {
		if conflicts > 0 || q.Preview != preview {
			return nil, failure{409, "Mailbox list changed or contains conflicts. Preview again."}
		}
		at := now()
		for _, t := range todo {
			if archiving {
				if _, err = tx.ExecContext(r.Context(), "INSERT INTO archived_boxes(box,mailbox_id,at) VALUES(?,?,?)", t.box, t.id, at); err != nil {
					return nil, err
				}
				if _, err = tx.ExecContext(r.Context(), "UPDATE agents SET key=NULL WHERE name=?", t.box); err != nil {
					return nil, err
				}
			} else if _, err = tx.ExecContext(r.Context(), "DELETE FROM archived_boxes WHERE box=?", t.box); err != nil {
				return nil, err
			}
			if _, err = tx.ExecContext(r.Context(), "INSERT INTO archive_log(action,box,mailbox_id,had_credential,at) VALUES(?,?,?,?,?)", action, t.box, t.id, t.hadKey, at); err != nil {
				return nil, err
			}
		}
		call, _ := r.Context().Value(adminCallKey{}).(*adminCall)
		if call != nil {
			if err = call.record(r.Context(), tx, "applied"); err != nil {
				return nil, err
			}
		}
		if err = tx.Commit(); err != nil {
			if call != nil {
				call.recorded = false // rolled back: adminOnly records the failed call
			}
			return nil, err
		}
		if len(todo) > 0 {
			s.live.signal()
		}
	}
	return object{"action": action, "rows": rows, "preview": preview, "count": len(todo), "conflicts": conflicts, "applied": applied}, nil
}
