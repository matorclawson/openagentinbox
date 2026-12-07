package console

import (
	"context"
	"database/sql"
	"path/filepath"
	"testing"
	"time"

	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

func TestStaleRequestsExpire(t *testing.T) {
	ctx := context.Background()
	dbpath := filepath.Join(t.TempDir(), "inbox.db")
	st, err := deliverystore.Open(dbpath)
	if err != nil {
		t.Fatal(err)
	}
	db, err := sql.Open("sqlite", dbpath)
	if err != nil {
		t.Fatal(err)
	}
	db.SetMaxOpenConns(1)
	if _, err = db.Exec(schema + liveSchema + pairSchema + addressSchema + onboardingSchema + trackingSchema); err != nil {
		t.Fatal(err)
	}
	s := &server{db: db, store: st, operator: "operator", origin: "https://inbox.example"}
	defer func() { db.Close(); st.Close() }()
	check := func(e error) {
		t.Helper()
		if e != nil {
			t.Fatal(e)
		}
	}
	// worker and boss hold a credential; gone had its credential revoked; nobody is named "ghost".
	for _, a := range [][2]any{{"worker", "k1"}, {"boss", "k2"}} {
		_, err = db.Exec("INSERT INTO agents(name,key) VALUES(?,?)", a[0], a[1])
		check(err)
	}
	_, err = db.Exec("INSERT INTO agents(name,key) VALUES('gone',NULL)")
	check(err)
	now := time.Date(2026, 12, 7, 12, 0, 0, 0, time.UTC)
	wire := func(id, sender, seat, state string, age time.Duration) {
		t.Helper()
		_, e := st.AcceptWithReceipt(ctx, id, deliverystore.Message{ID: id, Sender: sender, Recipients: []string{seat}, Subject: "Review " + id, Body: []byte("request")}, now.Add(-age), func(tx *sql.Tx) error {
			_, e := tx.Exec("INSERT INTO mail_receipts(id,seat,state,due) VALUES(?,?,?,?)", id, seat, state, now.Add(-age+time.Hour).UnixMilli())
			return e
		})
		check(e)
	}
	wire("old-pending", "boss", "worker", "pending", 80*time.Hour)
	wire("old-accepted", "boss", "worker", "accepted", 100*time.Hour)
	wire("fresh-retired", "boss", "gone", "pending", time.Hour)
	wire("old-to-operator", "boss", "operator", "pending", 90*time.Hour)
	wire("fresh-pending", "boss", "worker", "pending", 5*time.Hour)
	wire("fresh-to-operator", "boss", "operator", "pending", time.Hour)
	wire("old-resolved", "boss", "worker", "resolved", 200*time.Hour)

	count := func(query string, args ...any) int {
		t.Helper()
		var n int
		check(db.QueryRow(query, args...).Scan(&n))
		return n
	}
	// A preview changes nothing.
	rows, err := s.expireStale(ctx, now.UnixMilli(), false, "owner")
	check(err)
	if len(rows) != 4 || count("SELECT count(*) FROM mail_receipts WHERE state='expired'") != 0 {
		t.Fatalf("preview listed %d rows, expired %d", len(rows), count("SELECT count(*) FROM mail_receipts WHERE state='expired'"))
	}
	reasons := map[string]string{}
	for _, r := range rows {
		reasons[r.ID] = r.Reason
	}
	if reasons["old-pending"] != expiredByAge || reasons["fresh-retired"] != expiredRetired || reasons["old-to-operator"] != expiredByAge {
		t.Fatalf("reasons %v", reasons)
	}
	rows, err = s.expireStale(ctx, now.UnixMilli(), true, "owner")
	check(err)
	if len(rows) != 4 {
		t.Fatalf("applied %d rows, want 4", len(rows))
	}
	for id, want := range map[string]string{"old-pending": "expired", "old-accepted": "expired", "fresh-retired": "expired", "old-to-operator": "expired", "fresh-pending": "pending", "fresh-to-operator": "pending", "old-resolved": "resolved"} {
		var got string
		check(db.QueryRow("SELECT state FROM mail_receipts WHERE id=?", id).Scan(&got))
		if got != want {
			t.Fatalf("%s is %s, want %s", id, got, want)
		}
	}
	if count("SELECT count(*) FROM mail_receipts WHERE state='expired' AND due IS NOT NULL") != 0 {
		t.Fatal("an expired request keeps a deadline")
	}
	// One digest per live party: the sender (boss), the recipient worker and the operator; nothing for the retired seat.
	for seat, want := range map[string]int{"boss": 1, "worker": 1, "operator": 1, "gone": 0} {
		if got := count("SELECT count(*) FROM deliveries d JOIN messages m USING(seq) WHERE d.seat=? AND m.sender=? AND m.subject LIKE 'Requests closed as expired%'", seat, "operator"); got != want {
			t.Fatalf("%s has %d expiry notices, want %d", seat, got, want)
		}
	}
	if count("SELECT closed FROM expiry_log") != 4 {
		t.Fatal("the expiry is not logged")
	}
	// Closed requests cannot be reopened by the recipient, and a second run finds nothing.
	rows, err = s.expireStale(ctx, now.UnixMilli(), true, "automatic")
	check(err)
	if len(rows) != 0 {
		t.Fatalf("second run closed %d", len(rows))
	}
}
