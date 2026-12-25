package console

import (
	"context"
	"database/sql"
	"fmt"
	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestDeadlineOutageAndRestart(t *testing.T) {
	ctx := context.Background()
	dbpath := filepath.Join(t.TempDir(), "inbox.db")
	open := func() *server {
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
		return &server{db: db, store: st, operator: "operator"}
	}
	closeDB := func(s *server) { s.db.Close(); s.store.Close() }
	s := open()
	at := time.Date(2026, 11, 23, 9, 0, 0, 0, time.UTC)
	due := at.Add(15 * time.Minute).UnixMilli()
	wire := func(id, seat string) {
		_, err := s.store.AcceptWithReceipt(ctx, id, deliverystore.Message{ID: id, Sender: "operator", Recipients: []string{seat}, Subject: "Review", Body: []byte("request")}, at, func(tx *sql.Tx) error {
			_, e := tx.Exec("INSERT INTO mail_receipts(id,seat,state,due) VALUES(?,?,'pending',?)", id, seat, due)
			return e
		})
		if err != nil {
			t.Fatal(err)
		}
	}
	wire("first", "worker")
	wire("second", "worker")
	check := func(e error) {
		t.Helper()
		if e != nil {
			t.Fatal(e)
		}
	}
	check(s.recordOverdue(ctx, due-1))
	closeDB(s)
	s = open()
	defer closeDB(s)
	late := at.Add(3*time.Hour + 22*time.Minute).UnixMilli()
	for i := 0; i < 3; i++ {
		check(s.recordOverdue(ctx, late))
		_, err := s.sendAlert(ctx)
		check(err)
	}
	var n int
	for query, want := range map[string]int{"SELECT count(*) FROM mail_alerts": 2, "SELECT count(DISTINCT notice) FROM mail_alerts": 1, "SELECT count(*) FROM deliveries WHERE seat='operator'": 1, "SELECT count(*) FROM messages WHERE id='first'": 1, "SELECT count(*) FROM deliveries WHERE seat NOT IN ('operator','worker')": 0} {
		check(s.db.QueryRow(query).Scan(&n))
		if n != want {
			t.Fatalf("%s = %d, want %d", query, n, want)
		}
	}
	// An urgent request for a muted seat is routed early; reaching the deadline cannot duplicate it.
	_, err := s.db.Exec("INSERT INTO listener_checks VALUES('worker',?,'mute')", late)
	check(err)
	_, err = s.store.AcceptWithReceipt(ctx, "urgent", deliverystore.Message{ID: "urgent", Sender: "operator", Subject: "Help", Body: []byte("urgent request"), Priority: 0, Recipients: []string{"worker"}}, time.UnixMilli(late), func(tx *sql.Tx) error {
		_, err := tx.Exec("INSERT INTO mail_receipts(id,seat,state,due) VALUES('urgent','worker','pending',?)", late+120000)
		return err
	})
	check(err)
	check(s.recordOverdue(ctx, late))
	sent, err := s.sendAlert(ctx)
	check(err)
	if !sent {
		t.Fatal("urgent fallback delayed")
	}
	check(s.recordOverdue(ctx, late+120000))
	sent, err = s.sendAlert(ctx)
	check(err)
	if sent {
		t.Fatal("urgent fallback duplicated")
	}
	// A missed probe produces one incident, survives another sweep, and a valid current confirmation clears it.
	cred := token()
	_, err = s.db.Exec("INSERT INTO paired_cli(id,label,deadline,paired_at,credential_hash) VALUES('host','test',0,1,?)", hash(cred))
	check(err)
	check(s.advanceProbes(ctx, at.UnixMilli()))
	check(s.advanceProbes(ctx, late))
	check(s.advanceProbes(ctx, late+5000))
	var incident int64
	var marker string
	check(s.db.QueryRow("SELECT incident,marker FROM host_probes").Scan(&incident, &marker))
	if incident != late {
		t.Fatal(incident)
	}
	confirm := func(marker string) error {
		r := httptest.NewRequest("POST", "/api/agent/probe/confirm", strings.NewReader(`{"marker":"`+marker+`"}`))
		r.Header.Set("Authorization", "Bearer "+cred)
		r.Header.Set("Content-Type", "application/json")
		r.SetPathValue("op", "confirm")
		_, err := s.probe(nil, r)
		return err
	}
	if confirm("expired") == nil {
		t.Fatal("stale probe confirmed")
	}
	check(confirm(marker))
	check(s.db.QueryRow("SELECT incident FROM host_probes").Scan(&incident))
	if incident != 0 {
		t.Fatal("incident still open")
	}
}

func TestIdleDeadlineWorkerAndNoticesLeaveWriterFree(t *testing.T) {
	st, err := deliverystore.Open(filepath.Join(t.TempDir(), "mail.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	s := &server{store: st, db: st.Writer(), operator: "operator"}
	if _, err := s.db.Exec(schema + liveSchema + pairSchema + addressSchema + onboardingSchema + trackingSchema); err != nil {
		t.Fatal(err)
	}
	for conn, want := range map[*sql.DB]int{st.Writer(): -4096, st.Reader(): -1024} {
		var size int
		if err := conn.QueryRow("PRAGMA cache_size").Scan(&size); err != nil || size != want {
			t.Fatalf("cache_size = %d, want %d, error %v", size, want, err)
		}
	}
	held, err := s.db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	defer held.Rollback()
	ctx, cancel := context.WithTimeout(context.Background(), time.Second)
	defer cancel()
	if err := s.recordOverdue(ctx, now()); err != nil {
		t.Fatal(err)
	}
	request := httptest.NewRequest("GET", "/api/desk/notice?after=0", nil).WithContext(ctx)
	if _, err := s.notice(nil, request); err != nil {
		t.Fatal(err)
	}
}

func TestSilentListenerWithUnopenedMailIsReportedOnce(t *testing.T) {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "inbox.db")
	st, err := deliverystore.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	db, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	db.SetMaxOpenConns(1)
	if _, err = db.Exec(schema + liveSchema + pairSchema + addressSchema + onboardingSchema + trackingSchema + emailSchema); err != nil {
		t.Fatal(err)
	}
	for _, prepare := range []func() error{func() error { return st.UpgradeConsole(ctx) }, func() error { return initThreads(db) }, func() error { return initMailSearch(db) }} {
		if err = prepare(); err != nil {
			t.Fatal(err)
		}
	}
	s := &server{db: db, store: st, operator: "operator"}
	checked := time.Date(2026, 11, 23, 9, 0, 0, 0, time.UTC)
	for _, q := range []string{"INSERT INTO agents VALUES('worker','k1')", "INSERT INTO agents VALUES('idle','k2')"} {
		if _, err = db.Exec(q); err != nil {
			t.Fatal(err)
		}
	}
	if _, err = db.Exec("INSERT INTO listener_checks VALUES('worker',?1,'available'),('idle',?1,'available')", checked.UnixMilli()); err != nil {
		t.Fatal(err)
	}
	if _, err = st.AcceptMail(ctx, "one", deliverystore.Message{ID: "one", Sender: "operator", Recipients: []string{"worker"}, Priority: 1, Subject: "Review", Body: []byte("please")}, checked.Add(time.Minute), func(*sql.Tx) error { return nil }); err != nil {
		t.Fatal(err)
	}
	notices := func() (n int) {
		t.Helper()
		if err := db.QueryRow("SELECT count(*) FROM messages m JOIN deliveries d USING(seq) WHERE d.seat='operator'").Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	reported := map[string]int64{}
	late := checked.Add(10 * time.Minute).UnixMilli()
	answer := func(id string, at any) {
		t.Helper()
		if _, err := db.Exec("UPDATE deliveries SET answered_at=? WHERE seq=(SELECT seq FROM messages WHERE id=?)", at, id); err != nil {
			t.Error(err)
		}
	}
	// Mail answered without being opened is not waiting: this seat is never reported.
	if _, err = db.Exec("INSERT INTO agents VALUES('replier','k3')"); err != nil {
		t.Fatal(err)
	}
	if _, err = db.Exec("INSERT INTO listener_checks VALUES('replier',?,'available')", checked.UnixMilli()); err != nil {
		t.Fatal(err)
	}
	if _, err = st.AcceptMail(ctx, "answered", deliverystore.Message{ID: "answered", Sender: "operator", Recipients: []string{"replier"}, Priority: 1, Subject: "Review", Body: []byte("please")}, checked.Add(time.Minute), func(*sql.Tx) error { return nil }); err != nil {
		t.Fatal(err)
	}
	answer("answered", checked.Add(2*time.Minute).UnixMilli())
	// A reply recorded by an earlier release left only the receipt.
	if _, err = st.AcceptMail(ctx, "legacy", deliverystore.Message{ID: "legacy", Sender: "operator", Recipients: []string{"replier"}, Priority: 1, Subject: "Review", Body: []byte("please")}, checked.Add(time.Minute), func(*sql.Tx) error { return nil }); err != nil {
		t.Fatal(err)
	}
	if _, err = db.Exec("INSERT INTO mail_receipts(id,seat,replied) VALUES('legacy','replier',?)", checked.Add(2*time.Minute).UnixMilli()); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { afterSilentSelection = func() {} })
	// An answer between selection and notice refuses the notice too.
	afterSilentSelection = func() { answer("one", late) }
	answeredLate := map[string]int64{}
	if err = s.reportSilentListeners(ctx, late, answeredLate); err != nil || notices() != 0 || len(answeredLate) != 0 {
		t.Fatalf("answered after selection: %v, %d notices, %v", err, notices(), answeredLate)
	}
	afterSilentSelection = func() {}
	answer("one", nil)
	// A seat already in the server's memory is not looked at again.
	if err = s.reportSilentListeners(ctx, late, map[string]int64{"worker": checked.UnixMilli()}); err != nil || notices() != 0 {
		t.Fatalf("remembered silence: %v, %d notices", err, notices())
	}
	// A check-in between selection and notice refuses the notice and is not remembered.
	afterSilentSelection = func() {
		if _, err := db.Exec("UPDATE listener_checks SET at=? WHERE seat='worker'", late); err != nil {
			t.Error(err)
		}
	}
	stale := map[string]int64{}
	if err = s.reportSilentListeners(ctx, late, stale); err != nil || notices() != 0 || len(stale) != 0 {
		t.Fatalf("stale selection: %v, %d notices, %v", err, notices(), stale)
	}
	afterSilentSelection = func() {}
	if _, err = db.Exec("UPDATE listener_checks SET at=? WHERE seat='worker'", checked.UnixMilli()); err != nil {
		t.Fatal(err)
	}
	if err = s.reportSilentListeners(ctx, checked.Add(2*time.Minute).UnixMilli(), reported); err != nil || notices() != 0 {
		t.Fatalf("before the limit: %v, %d notices", err, notices())
	}
	for i := 0; i < 2; i++ {
		if err = s.reportSilentListeners(ctx, late, reported); err != nil {
			t.Fatal(err)
		}
	}
	// A restarted server has an empty memory and must still not repeat the notice.
	if err = s.reportSilentListeners(ctx, late, map[string]int64{}); err != nil || notices() != 1 {
		t.Fatalf("after the limit: %v, %d notices", err, notices())
	}
	// The console lists a daemon notice under System only; other mail stays where it was.
	listed := func(query string) (notices, other int) {
		t.Helper()
		result, err := s.threads(nil, httptest.NewRequest("GET", "/api/desk/threads?box=operator&"+query, nil))
		if err != nil {
			t.Fatal(err)
		}
		for _, row := range result.(object)["rows"].([]object) {
			if subject, _ := row["subject"].(string); strings.Contains(subject, "silent listener") {
				notices++
			} else {
				other++
			}
		}
		return notices, other
	}
	for _, view := range []struct {
		query         string
		notices, more int
	}{{"folder=inbox", 0, 0}, {"folder=sent", 0, 3}, {"folder=inbox&view=system", 1, 0}} {
		if n, other := listed(view.query); n != view.notices || other != view.more {
			t.Fatalf("%s listed %d notices and %d others", view.query, n, other)
		}
	}
	// A listener that came back and fell silent again within the hour is not repeated.
	if _, err = db.Exec("UPDATE listener_checks SET at=? WHERE seat='worker'", checked.Add(30*time.Second).UnixMilli()); err != nil {
		t.Fatal(err)
	}
	if err = s.reportSilentListeners(ctx, late, map[string]int64{}); err != nil || notices() != 1 {
		t.Fatalf("second silence in the hour: %v, %d notices", err, notices())
	}
	// Every silent seat is reported, however many there are.
	for i := 0; i < 70; i++ {
		seat := fmt.Sprintf("seat-%02d", i)
		if _, err = db.Exec("INSERT INTO agents VALUES(?,?)", seat, seat); err != nil {
			t.Fatal(err)
		}
		if _, err = db.Exec("INSERT INTO listener_checks VALUES(?,?,'available')", seat, checked.UnixMilli()); err != nil {
			t.Fatal(err)
		}
		if _, err = st.AcceptMail(ctx, "m-"+seat, deliverystore.Message{ID: "m-" + seat, Sender: "operator", Recipients: []string{seat}, Priority: 1, Subject: "Review", Body: []byte("please")}, checked.Add(time.Minute), func(*sql.Tx) error { return nil }); err != nil {
			t.Fatal(err)
		}
	}
	if err = s.reportSilentListeners(ctx, late, reported); err != nil || notices() != 71 {
		t.Fatalf("many silent seats: %v, %d notices", err, notices())
	}
}
