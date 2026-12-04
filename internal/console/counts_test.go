package console

import (
	"context"
	"errors"
	"net/http/httptest"
	"path/filepath"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

// A credential replaced while its request is being served must not let that
// request report anything newer than the moment it was authorized.
func TestMailCountsAreReadFromTheAuthorizedMoment(t *testing.T) {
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
	_, err = s.db.Exec(schema + liveSchema + pairSchema + addressSchema + onboardingSchema + trackingSchema + emailSchema + countSchema)
	check(err)
	check(st.UpgradeConsole(context.Background()))
	check(initThreads(s.db))
	check(initMailSearch(s.db))
	monitor, editor := token(), token()
	_, err = s.db.Exec("INSERT INTO agents VALUES('monitor',?),('editor',?)", hash(monitor), hash(editor))
	check(err)
	_, err = s.db.Exec("INSERT INTO count_readers(box,granted) VALUES('monitor',1)")
	check(err)
	send := func() {
		t.Helper()
		_, err := st.AcceptMail(context.Background(), uuid.NewString(), deliverystore.Message{ID: uuid.NewString(), Sender: "monitor", Subject: "Review", Recipients: []string{"editor"}, Priority: 1, Intent: "request", Body: []byte("Please review")}, time.Now(), nil)
		check(err)
	}
	send()
	read := func() (map[string]int64, error) {
		r := httptest.NewRequest("GET", "/api/agent/mail-counts", nil)
		r.Header.Set("Authorization", "Bearer "+monitor)
		result, err := s.mailCounts(httptest.NewRecorder(), r)
		if err != nil {
			return nil, err
		}
		unread := map[string]int64{}
		for _, c := range result.(object)["mailboxes"].([]mailCount) {
			unread[c.Name] = c.Unread
		}
		return unread, nil
	}
	s.countsAuthorized = func() {
		_, err := s.db.Exec("UPDATE agents SET key=? WHERE name='monitor'", hash(token()))
		check(err)
		send()
	}
	unread, err := read()
	check(err)
	if unread["editor"] != 1 {
		t.Errorf("unread = %d, want the 1 present when the request was authorized", unread["editor"])
	}
	s.countsAuthorized = nil
	var refused failure
	if _, err = read(); !errors.As(err, &refused) || refused.code != 401 {
		t.Errorf("replaced credential: %v, want 401", err)
	}
}
