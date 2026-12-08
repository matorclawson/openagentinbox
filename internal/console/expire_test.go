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

func TestOwnerClosesExactlyTheListedRequests(t *testing.T) {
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
	s := &server{db: db, store: st, operator: "operator"}
	defer func() { db.Close(); st.Close() }()
	now := time.Date(2026, 12, 7, 12, 0, 0, 0, time.UTC)
	for _, v := range [][2]string{{"a", "worker"}, {"b", "worker"}, {"c", "worker"}, {"d", "other"}, {"e", "worker"}} {
		id, seat := v[0], v[1]
		_, err = st.AcceptWithReceipt(ctx, id, deliverystore.Message{ID: id, Sender: "boss", Recipients: []string{seat}, Subject: "S " + id, Body: []byte("x")}, now, func(tx *sql.Tx) error {
			_, e := tx.Exec("INSERT INTO mail_receipts(id,seat,state,due) VALUES(?,?,'pending',?)", id, seat, now.UnixMilli())
			return e
		})
		if err != nil {
			t.Fatal(err)
		}
	}
	state := func(id string) string {
		t.Helper()
		var v string
		if err := db.QueryRow("SELECT state FROM mail_receipts WHERE id=?", id).Scan(&v); err != nil {
			t.Fatal(err)
		}
		return v
	}
	n, err := s.closeOpen(ctx, "worker", []string{"a"}, "resolved")
	if err != nil || n != 1 || state("a") != "resolved" || state("b") != "pending" {
		t.Fatalf("closing one: n=%d err=%v a=%s b=%s", n, err, state("a"), state("b"))
	}
	// Closing a request that is already closed changes nothing, and it never reaches another seat's.
	if n, err = s.closeOpen(ctx, "worker", []string{"a"}, "expired"); err != nil || n != 0 || state("a") != "resolved" {
		t.Fatalf("closing a closed request: n=%d err=%v a=%s", n, err, state("a"))
	}
	if n, err = s.closeOpen(ctx, "worker", []string{"d"}, "expired"); err != nil || n != 0 || state("d") != "pending" {
		t.Fatalf("closing another seat's request: n=%d err=%v d=%s", n, err, state("d"))
	}
	// Naming nothing closes nothing: there is no "every open request" form.
	if n, err = s.closeOpen(ctx, "worker", nil, "expired"); err != nil || n != 0 || state("b") != "pending" {
		t.Fatalf("closing no request: n=%d err=%v b=%s", n, err, state("b"))
	}
	// The change and its log are one transaction: when the log cannot be written, nothing is closed.
	if _, err = db.Exec("CREATE TRIGGER refuse_log BEFORE INSERT ON expiry_log BEGIN SELECT RAISE(ABORT,'refused'); END"); err != nil {
		t.Fatal(err)
	}
	if n, err = s.closeOpen(ctx, "worker", []string{"b", "c"}, "expired"); err == nil || n != 0 || state("b") != "pending" || state("c") != "pending" {
		t.Fatalf("closing without a log: n=%d err=%v b=%s c=%s", n, err, state("b"), state("c"))
	}
	if _, err = db.Exec("DROP TRIGGER refuse_log"); err != nil {
		t.Fatal(err)
	}
	// Only the listed requests close; another open request of the same seat stays open.
	n, err = s.closeOpen(ctx, "worker", []string{"b", "c", "d"}, "expired")
	if err != nil || n != 2 || state("b") != "expired" || state("c") != "expired" || state("d") != "pending" || state("e") != "pending" {
		t.Fatalf("closing the listed requests: n=%d err=%v e=%s", n, err, state("e"))
	}
	// One run of the expiry closes at most one batch; the rest stay for the next run.
	defer func(batch int) { staleBatch = batch }(staleBatch)
	staleBatch = 1
	rows, err := s.expireStale(ctx, now.Add(100*time.Hour).UnixMilli(), true, "owner")
	if err != nil || len(rows) != 1 {
		t.Fatalf("a batch of one closed %d: %v", len(rows), err)
	}
}

// The automatic rule is opt-in: nobody loses mail by surprise.
func TestAutomaticExpiryIsOptIn(t *testing.T) {
	for _, c := range []struct {
		value string
		want  bool
	}{{"", false}, {"off", false}, {"0", false}, {"on", true}, {"ON", true}, {"yes", false}} {
		t.Setenv("INBOX_EXPIRE_REQUESTS", c.value)
		if got := automaticExpiry(); got != c.want {
			t.Fatalf("INBOX_EXPIRE_REQUESTS=%q: automaticExpiry()=%v, want %v", c.value, got, c.want)
		}
	}
}
