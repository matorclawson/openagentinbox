package console

import (
	"context"
	"net/http/httptest"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

// The store holds one notice an hour by key whatever happens here, so counting
// notices after a repeat cannot show that the memory answered it.
func TestARememberedWakeReportDoesNotReachTheStore(t *testing.T) {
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
	credential := token()
	_, err = s.db.Exec("INSERT INTO agents VALUES('worker',?)", hash(credential))
	check(err)
	report := func(reason string) {
		t.Helper()
		body := `{"reason":"` + reason + `","since":` + strconv.FormatInt(time.Now().Unix()-600, 10) + `}`
		r := httptest.NewRequest("POST", "/api/agent/wake-problem", strings.NewReader(body))
		r.Header.Set("Authorization", "Bearer "+credential)
		r.Header.Set("Content-Type", "application/json")
		_, err := s.wakeProblem(httptest.NewRecorder(), r)
		check(err)
	}
	notices := func() (n int) {
		t.Helper()
		check(s.db.QueryRowContext(context.Background(), "SELECT count(*) FROM messages m JOIN deliveries d USING(seq) WHERE d.seat='operator'").Scan(&n))
		return n
	}
	// Remembered but never stored: only the memory can keep this from being stored.
	hour := time.Now().Unix() / 3600
	s.wakeSent = map[string]int64{"worker/blocked": hour}
	report("blocked")
	if n := notices(); n != 0 && time.Now().Unix()/3600 == hour {
		t.Fatalf("a remembered report stored %d notices", n)
	}
	report("long-turn")
	if s.wakeSent["worker/long-turn"] == 0 {
		t.Fatal("a stored report was not remembered")
	}
	var subject string
	check(s.db.QueryRowContext(context.Background(), "SELECT subject FROM messages ORDER BY seq DESC LIMIT 1").Scan(&subject))
	if subject != "Seat worker has had a turn running for 30 minutes" {
		t.Fatalf("subject = %q", subject)
	}
}
