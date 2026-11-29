package console

import (
	"context"
	"database/sql"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

// Issue 36: a console reply resolves the request in mail_receipts and must also mark
// the delivery answered, which the store's pending counts are derived from.
func TestConsoleReplyMarksDeliveryAnswered(t *testing.T) {
	st, err := deliverystore.Open(filepath.Join(t.TempDir(), "mail.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	s := &server{store: st, db: st.Writer(), operator: "operator"}
	check := func(err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
	}
	_, err = s.db.Exec(schema + liveSchema + pairSchema + addressSchema + onboardingSchema + trackingSchema + emailSchema)
	check(err)
	check(st.UpgradeConsole(context.Background()))
	check(initThreads(s.db))
	check(initMailSearch(s.db))
	writer, editor := token(), token()
	_, err = s.db.Exec("INSERT INTO agents VALUES('writer',?),('editor',?)", hash(writer), hash(editor))
	check(err)
	send := func(credential, fields string) string {
		t.Helper()
		r := httptest.NewRequest("POST", "/api/agent/send", strings.NewReader(`{`+fields+`,"key":"`+uuid.NewString()+`"}`))
		r.Header.Set("Authorization", "Bearer "+credential)
		r.Header.Set("Content-Type", "application/json")
		result, err := s.send(httptest.NewRecorder(), r)
		check(err)
		return result.(object)["id"].(string)
	}
	request := send(writer, `"to":"editor","subject":"Review","body":"Please review","intent":"request"`)
	reply := send(editor, `"to":"writer","subject":"Re: Review","body":"Done","replyTo":"`+request+`"`)
	send(editor, `"to":"writer","subject":"Re: Review","body":"One more thing","replyTo":"`+request+`"`)

	var state string
	check(s.db.QueryRow("SELECT state FROM mail_receipts WHERE id=? AND seat='editor'", request).Scan(&state))
	if state != "resolved" {
		t.Fatalf("request state = %q, want resolved", state)
	}
	var answered, noticed sql.NullInt64
	var answerID sql.NullString
	check(s.db.QueryRow("SELECT d.answered_at,d.noticed_at,d.answer_id FROM deliveries d JOIN messages m ON m.seq=d.seq WHERE m.id=? AND d.seat='editor'", request).Scan(&answered, &noticed, &answerID))
	if !answered.Valid || !noticed.Valid {
		t.Errorf("answered_at set = %v, noticed_at set = %v, want both", answered.Valid, noticed.Valid)
	}
	if answerID.String != reply {
		t.Errorf("answer_id = %q, want the first reply %q", answerID.String, reply)
	}
	attention, err := st.Attention(context.Background(), "editor")
	check(err)
	if attention.Requests != 0 {
		t.Errorf("pending p1 requests = %d, want 0", attention.Requests)
	}
}
