package console

import (
	"context"
	"database/sql"
	"net/http/httptest"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

func TestDaemonNoticesAreListedApart(t *testing.T) {
	ctx, at := context.Background(), time.Date(2026, 11, 23, 9, 0, 0, 0, time.UTC)
	st, err := deliverystore.Open(filepath.Join(t.TempDir(), "console.sqlite"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	db := st.Writer()
	if _, err = db.Exec(schema + liveSchema + pairSchema + addressSchema + onboardingSchema + trackingSchema + emailSchema); err != nil {
		t.Fatal(err)
	}
	for _, prepare := range []func() error{func() error { return st.UpgradeConsole(ctx) }, func() error { return initThreads(db) }, func() error { return initMailSearch(db) }} {
		if err = prepare(); err != nil {
			t.Fatal(err)
		}
	}
	s := &server{db: db, store: st, operator: "operator"}
	if err = s.notifyWake(ctx, "listener-silent/worker/1", "worker", "Seat worker has a silent listener", "quiet", func(*sql.Tx) error { return nil }); err != nil {
		t.Fatal(err)
	}
	// The operator's own final mail is not a notice: the daemon did not write it.
	own := deliverystore.Message{ID: "own-final", Sender: "operator", Recipients: []string{"operator"}, Final: true, Subject: "Note about a listener", Body: []byte("imported")}
	if _, err = st.AcceptMail(ctx, own.ID, own, at, func(*sql.Tx) error { return nil }); err != nil {
		t.Fatal(err)
	}
	check := func(stage string) {
		t.Helper()
		for query, want := range map[string]string{
			"folder=inbox": "own", "folder=sent": "own", "folder=inbox&view=system": "notice",
			"folder=inbox&q=listener": "own", "folder=sent&q=listener": "own", "folder=inbox&view=system&q=listener": "notice",
		} {
			result, err := s.threads(nil, httptest.NewRequest("GET", "/api/desk/threads?box=operator&"+query, nil))
			if err != nil {
				t.Fatal(err)
			}
			var got []string
			for _, row := range result.(object)["rows"].([]object) {
				kind := "own"
				if subject, _ := row["subject"].(string); strings.Contains(subject, "silent listener") {
					kind = "notice"
				}
				got = append(got, kind)
			}
			if strings.Join(got, ",") != want {
				t.Fatalf("%s, %s: listed %v, want %s", stage, query, got, want)
			}
		}
		// Unread badges leave the notice out; agents' counts keep it.
		for query, want := range map[string]int{consoleUnreadQuery: 1, unreadMailQuery: 2} {
			var n int
			if err := db.QueryRow("SELECT n FROM (" + query + ") WHERE box='operator'").Scan(&n); err != nil || n != want {
				t.Fatalf("%s: unread = %d, want %d: %v", stage, n, want, err)
			}
		}
	}
	check("new notice")
	// A notice stored by an earlier release is found by its operation key.
	if _, err = db.Exec("DELETE FROM system_notices"); err != nil {
		t.Fatal(err)
	}
	if err = backfillNotices(db); err != nil {
		t.Fatal(err)
	}
	check("backfilled")

	// A fenced store has moved: startup leaves it alone, and the marker table refuses writes.
	if _, err = db.Exec("DELETE FROM system_notices"); err != nil {
		t.Fatal(err)
	}
	if err = installFence(db); err != nil {
		t.Fatal(err)
	}
	if err = st.SetFence("moved"); err != nil {
		t.Fatal(err)
	}
	if err = backfillNotices(db); err != nil {
		t.Fatalf("startup on a fenced store: %v", err)
	}
	var n int
	if err = db.QueryRow("SELECT count(*) FROM system_notices").Scan(&n); err != nil || n != 0 {
		t.Fatalf("a fenced store was written: %d, %v", n, err)
	}
	if _, err = db.Exec("INSERT INTO system_notices(id) VALUES('late')"); err == nil || !strings.Contains(err.Error(), "store fenced") {
		t.Fatalf("insert into a fenced store: %v", err)
	}
}

// Recent activity takes notices out by their record, not by their subject, and before its limit.
func TestRecentActivityLeavesNoticesOutBeforeItsLimit(t *testing.T) {
	ctx, at := context.Background(), time.Date(2026, 11, 23, 9, 0, 0, 0, time.UTC)
	st, err := deliverystore.Open(filepath.Join(t.TempDir(), "console.sqlite"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	db := st.Writer()
	if _, err = db.Exec(noticeSchema); err != nil {
		t.Fatal(err)
	}
	send := func(id string, notice bool) {
		t.Helper()
		msg := deliverystore.Message{ID: id, Sender: "operator", Recipients: []string{"worker"}, Final: true,
			Subject: "Requests needing attention for worker (1)", Body: []byte(id)}
		record := func(tx *sql.Tx) error { return nil }
		if notice {
			record = func(tx *sql.Tx) error { return recordNotice(tx, id) }
		}
		if _, err := st.AcceptMail(ctx, id, msg, at, record); err != nil {
			t.Fatal(err)
		}
	}
	send("written-by-a-person", false)
	for i := range 9 {
		send("notice-"+strconv.Itoa(i), true)
	}
	rows, err := db.Query(recentMailQuery)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var got []string
	for rows.Next() {
		var subject, sender, seat, created, id string
		if err = rows.Scan(&subject, &sender, &seat, &created, &id); err != nil {
			t.Fatal(err)
		}
		got = append(got, id)
	}
	if err = rows.Err(); err != nil || strings.Join(got, ",") != "written-by-a-person" {
		t.Fatalf("recent activity listed %v: %v", got, err)
	}
}

// An import carries no operation key, so an imported notice cannot be told from mail with the same words.
func TestImportedNoticeStaysOrdinaryMail(t *testing.T) {
	st, err := deliverystore.Open(filepath.Join(t.TempDir(), "console.sqlite"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	db := st.Writer()
	if _, err = db.Exec(noticeSchema); err != nil {
		t.Fatal(err)
	}
	if _, _, err = st.ImportBatch([]deliverystore.ImportRow{{ID: "imported", Sender: "operator", Recipients: []string{"operator"}, Final: true,
		Subject: "Seat worker has a silent listener", Body: []byte("quiet"), CreatedMilli: 1, Deliveries: []deliverystore.ImportDelivery{{Seat: "operator"}}}}); err != nil {
		t.Fatal(err)
	}
	if err = backfillNotices(db); err != nil {
		t.Fatal(err)
	}
	var n int
	if err = db.QueryRow("SELECT count(*) FROM system_notices").Scan(&n); err != nil || n != 0 {
		t.Fatalf("an imported message was taken for a notice: %d, %v", n, err)
	}
}
