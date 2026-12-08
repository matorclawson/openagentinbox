package console

import (
	"context"
	"errors"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

// Mail to a revoked agent used to be accepted into a mailbox nobody can read.
func TestSendToRevokedAgentIsRefused(t *testing.T) {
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
	writer := token()
	_, err = s.db.Exec("INSERT INTO agents VALUES('writer',?),('retired',?)", hash(writer), hash(token()))
	check(err)
	send := func(to, intent, key string) (string, error) {
		r := httptest.NewRequest("POST", "/api/agent/send", strings.NewReader(`{"to":"`+to+`","subject":"S","body":"B","intent":"`+intent+`","key":"`+key+`"}`))
		r.Header.Set("Authorization", "Bearer "+writer)
		r.Header.Set("Content-Type", "application/json")
		result, err := s.send(httptest.NewRecorder(), r)
		if err != nil {
			return "", err
		}
		return result.(object)["id"].(string), nil
	}
	rows := func() (n int) {
		t.Helper()
		check(s.db.QueryRow("SELECT (SELECT count(*) FROM messages)+(SELECT count(*) FROM deliveries)+(SELECT count(*) FROM mail_receipts)").Scan(&n))
		return n
	}
	earlier := uuid.NewString()
	accepted, err := send("retired", "request", earlier)
	check(err)
	_, err = s.db.Exec("UPDATE agents SET key=NULL WHERE name='retired'")
	check(err)
	// A rename leaves the old address pointing at the same mailbox.
	_, err = s.db.Exec("UPDATE addresses SET current=0 WHERE address='retired'; INSERT INTO addresses VALUES('renamed','retired',1)")
	check(err)

	before := rows()
	for _, to := range []string{"retired", "renamed"} {
		for _, intent := range []string{"fyi", "request", "urgent"} {
			var refused failure
			if _, err := send(to, intent, uuid.NewString()); !errors.As(err, &refused) || refused.code != 410 {
				t.Errorf("%s to a revoked agent as %s: %v, want status 410", intent, to, err)
			}
		}
	}
	if after := rows(); after != before {
		t.Errorf("stored rows = %d after refused sends, want %d", after, before)
	}
	again, err := send("retired", "request", earlier)
	check(err)
	if again != accepted {
		t.Errorf("retry of an accepted message = %q, want %q", again, accepted)
	}
	// The owner has no agent record and stays reachable.
	_, err = send("operator", "fyi", uuid.NewString())
	check(err)

	_, err = s.db.Exec("UPDATE agents SET key=? WHERE name='retired'", hash(token()))
	check(err)
	_, err = send("retired", "fyi", uuid.NewString())
	check(err)
}
