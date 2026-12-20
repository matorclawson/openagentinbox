package console

import (
	"bytes"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"strings"

	"github.com/rodriveracom/openagentinbox/internal/structured"
)

// exporterSeat receives every structured message (docs/design/structured-messages.md, "Recipients").
const exporterSeat = "ledger-export"

// structuredSchema holds the grants and the stored metadata of structured messages. A grant is a row: a seat may send a
// kind. There is no default row, so every kind that needs a grant is refused until the owner adds one.
const structuredSchema = `
CREATE TABLE IF NOT EXISTS structured_grants(seat TEXT NOT NULL,kind TEXT NOT NULL,PRIMARY KEY(seat,kind)) WITHOUT ROWID;
`

// grantedKinds need a grant; status and design do not (the acknowledgement, a status with answers, is not accepted yet).
var grantedKinds = map[string]bool{"sow": true, "ruling": true, "review-final": true, "receipt": true}

// structuredPlan is a validated structured send, ready to be stored.
type structuredPlan struct {
	rec     *structured.Record
	bodySum string
	// sender is the authenticated seat; credential is the hash of the bearer it authenticated with, empty on the desk
	// routes, where the operator is authenticated by the session and has no agent credential.
	sender, credential string
	original           string // set by the store step: the id the sender is answered with when this send is a redelivery
}

type rowQuerier interface {
	QueryRow(string, ...any) *sql.Row
}

// authorize judges the sender as the store stands now: the credential it authenticated with is still the seat's current
// one, and the kind's grant is still held. The store runs it inside the accepting transaction before the idempotency
// lookup (AcceptMailChecked), so a retry never returns an earlier answer to a caller that is no longer allowed, however
// it races a revocation; store runs it once more before it writes.
func (p *structuredPlan) authorize(q rowQuerier) error {
	if p.credential != "" {
		var n int
		if err := q.QueryRow("SELECT count(*) FROM agents WHERE name=? AND key=?", p.sender, p.credential).Scan(&n); err != nil {
			return err
		}
		if n == 0 {
			return failure{401, "Invalid agent credential"}
		}
	}
	if grantedKinds[p.rec.Kind] {
		var n int
		if err := q.QueryRow("SELECT count(*) FROM structured_grants WHERE seat=? AND kind=?", p.sender, p.rec.Kind).Scan(&n); err != nil {
			return err
		}
		if n == 0 {
			return failure{400, "invalid_message: no grant for " + p.rec.Kind}
		}
	}
	return nil
}

// structuredRequest applies the request-shape rules of a structured send: exactly one of body and structured, no intent,
// and a sender view that passes the validator. It checks the sender's own bytes, in the one place HTTP and MCP share.
func structuredRequest(q *sendFields, raw []byte, sender, credential string) (*structuredPlan, error) {
	// Presence, not value: an empty or null body or intent is still a member the sender wrote. The HTTP decoder matches
	// member names without regard to case, so the check does too.
	var members map[string]json.RawMessage
	if err := json.Unmarshal(raw, &members); err != nil {
		return nil, failure{400, "Invalid JSON fields"}
	}
	for name := range members {
		if strings.EqualFold(name, "body") || strings.EqualFold(name, "intent") {
			return nil, failure{400, "invalid_message: a structured send takes no body and no intent"}
		}
		if strings.EqualFold(name, "replyTo") && q.ReplyTo != "" {
			return nil, failure{400, "invalid_message: replyTo is for an acknowledgement, which is not enabled"}
		}
	}
	if len(bytes.TrimSpace(q.Structured)) == 0 || bytes.Equal(bytes.TrimSpace(q.Structured), []byte("null")) {
		return nil, failure{400, "invalid_message: structured is empty"}
	}
	rec, err := structured.Parse(q.Structured)
	if err != nil {
		if errors.Is(err, structured.ErrInvalid) {
			return nil, failure{400, err.Error()}
		}
		return nil, err
	}
	// Claims that name a seat are the sender's own, until the sender holds a grant to speak for another (not built yet).
	if rec.Kind == "review-final" && rec.ReviewerSeat != sender {
		return nil, failure{400, "invalid_message: reviewer_seat is the sender"}
	}
	if rec.Kind == "ruling" && rec.DecidedBy != sender {
		return nil, failure{400, "invalid_message: decided_by is the sender"}
	}
	if rec.Answers != nil {
		return nil, failure{400, "invalid_message: acknowledgements are not enabled"}
	}
	sum := sha256.Sum256([]byte(rec.Body))
	return &structuredPlan{rec: rec, bodySum: hex.EncodeToString(sum[:]), sender: sender, credential: credential}, nil
}

// structuredRecipient is the recipient rule: after alias resolution the one recipient is the exporter, and a structured
// message never goes to an email route.
func structuredRecipient(to string, route *deliveryRoute) error {
	if route != nil || to != exporterSeat {
		return failure{400, "invalid_message: a structured message goes to " + exporterSeat}
	}
	return nil
}

// store records the message's metadata inside the transaction that accepts it. It runs after the store has inserted the
// message and before the transaction commits, so the grant and the credential are judged as they stand now, and a
// refusal rolls back the message and its send key together.
func (p *structuredPlan) store(tx *sql.Tx, msgID, sender, opKey, requestDigest string) error {
	if err := p.authorize(tx); err != nil {
		return err
	}
	rec := p.rec
	var seq int64
	if err := tx.QueryRow("SELECT seq FROM messages WHERE id=?", msgID).Scan(&seq); err != nil {
		return err
	}
	var firstSeq int64
	var firstDigest, firstID string
	err := tx.QueryRow("SELECT s.seq,s.request_digest,m.id FROM structured_messages s JOIN messages m USING(seq) WHERE s.author_seat=? AND s.record_ref=? AND s.redelivery=0", sender, rec.RecordRef).Scan(&firstSeq, &firstDigest, &firstID)
	insert := func(redelivery int, original any) error {
		var sowID, revision any
		if rec.Kind == "sow" {
			sowID, revision = rec.SowID, rec.Revision
		}
		_, err := tx.Exec(`INSERT INTO structured_messages(seq,author_seat,kind,schema_version,record_ref,sow_id,revision,body_sha256,request_digest,redelivery,original_seq) VALUES(?,?,?,?,?,?,?,?,?,?,?)`,
			seq, sender, rec.Kind, 1, rec.RecordRef, sowID, revision, p.bodySum, requestDigest, redelivery, original)
		return err
	}
	switch {
	case err == nil && firstDigest == requestDigest:
		// An exact resend under a fresh key: the copy stays for the exporter, and the sender is answered with the original,
		// both for this send and for any retry of this key.
		if err := insert(1, firstSeq); err != nil {
			return err
		}
		// The insert trigger counted the copy in the sender's sent thread heads; the sender never sees it, so take it out.
		if _, err := tx.Exec(`DELETE FROM thread_heads WHERE box=? AND folder='sent' AND n=1 AND root=(SELECT root FROM thread_members WHERE seq=?)`, sender, seq); err != nil {
			return err
		}
		if _, err := tx.Exec(`UPDATE thread_heads SET n=n-1,latest=(SELECT max(t.seq) FROM thread_members t WHERE t.root=thread_heads.root AND t.seq<>? AND EXISTS(SELECT 1 FROM messages m WHERE m.seq=t.seq AND m.sender=?)) WHERE box=? AND folder='sent' AND root=(SELECT root FROM thread_members WHERE seq=?)`, seq, sender, sender, seq); err != nil {
			return err
		}
		if _, err := tx.Exec("UPDATE operations SET message_id=? WHERE op_key=?", firstID, opKey); err != nil {
			return err
		}
		p.original = firstID
		return nil
	case err == nil:
		return failure{409, "record_conflict"}
	case !errors.Is(err, sql.ErrNoRows):
		return err
	}
	if rec.Kind == "sow" {
		var highest sql.NullInt64
		if err := tx.QueryRow("SELECT max(revision) FROM structured_messages WHERE author_seat=? AND sow_id=? AND redelivery=0", sender, rec.SowID).Scan(&highest); err != nil {
			return err
		}
		if highest.Valid && rec.Revision <= highest.Int64 {
			return failure{409, "stale_revision"}
		}
	}
	return insert(0, nil)
}
