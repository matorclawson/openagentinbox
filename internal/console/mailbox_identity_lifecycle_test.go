package console

import (
	"errors"

	"modernc.org/sqlite"
	"net/http/httptest"
	"strings"
	"testing"
)

// This exercises the existing mapping and archive handlers; direct credential
// update models storage of a rotation but is not a test of the rotation route.
func TestMailboxIdentityPersistsAcrossRenameRotationAndArchive(t *testing.T) {
	s := archiveServer(t)
	identity := func() string {
		t.Helper()
		var id string
		if err := s.db.QueryRow("SELECT id FROM mailbox_ids WHERE box='retired'").Scan(&id); err != nil {
			t.Fatal(err)
		}
		return id
	}
	state := func(query string, want int) {
		t.Helper()
		var got int
		if err := s.db.QueryRow(query).Scan(&got); err != nil {
			t.Fatal(err)
		}
		if got != want {
			t.Fatalf("state query %q: got %d want %d", query, got, want)
		}
	}
	original := identity()
	if original == "" {
		t.Fatal("empty mailbox identity")
	}
	rename := httptest.NewRequest("POST", "/api/desk/reconcile", strings.NewReader(`{"moves":[{"from":"retired","to":"renamed"}],"apply":true}`))
	result, err := s.reconcile(nil, rename)
	if err != nil {
		t.Fatal(err)
	}
	if result.(object)["applied"] != true {
		t.Fatalf("rename not applied: %v", result)
	}
	state("SELECT count(*) FROM addresses WHERE box='retired' AND address='renamed' AND current=1", 1)
	if got := identity(); got != original {
		t.Fatalf("identity changed on rename: %s != %s", got, original)
	}
	var oldKey string
	if err := s.db.QueryRow("SELECT key FROM agents WHERE name='retired'").Scan(&oldKey); err != nil {
		t.Fatal(err)
	}
	newKey := hash(token())
	if newKey == oldKey {
		t.Fatal("replacement credential did not change")
	}
	res, err := s.db.Exec("UPDATE agents SET key=? WHERE name='retired'", newKey)
	if err != nil {
		t.Fatal(err)
	}
	n, err := res.RowsAffected()
	if err != nil || n != 1 {
		t.Fatalf("credential update rows=%d err=%v", n, err)
	}
	var storedKey string
	if err := s.db.QueryRow("SELECT key FROM agents WHERE name='retired'").Scan(&storedKey); err != nil || storedKey != newKey {
		t.Fatalf("credential readback mismatch: %v", err)
	}
	if got := identity(); got != original {
		t.Fatalf("identity changed on credential update: %s != %s", got, original)
	}
	preview, err := archiveCall(s, "archive", `{"names":["renamed"]}`)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := archiveCall(s, "archive", `{"names":["renamed"],"preview":"`+preview["preview"].(string)+`"}`); err != nil {
		t.Fatal(err)
	}
	state("SELECT count(*) FROM archived_boxes WHERE box='retired'", 1)
	if got := identity(); got != original {
		t.Fatalf("identity changed on archive: %s != %s", got, original)
	}
	undo, err := archiveCall(s, "unarchive", `{"names":["renamed"]}`)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := archiveCall(s, "unarchive", `{"names":["renamed"],"preview":"`+undo["preview"].(string)+`"}`); err != nil {
		t.Fatal(err)
	}
	state("SELECT count(*) FROM archived_boxes WHERE box='retired'", 0)
	if got := identity(); got != original {
		t.Fatalf("identity changed on unarchive: %s != %s", got, original)
	}
}

// This models a direct database edit, not a supported deletion API.
func TestMailboxIdentityRetainedRowsPreventDirectRecreation(t *testing.T) {
	s := archiveServer(t)
	tx, err := s.db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	var original string
	if err := tx.QueryRow("SELECT id FROM mailbox_ids WHERE box='retired'").Scan(&original); err != nil {
		t.Fatal(err)
	}
	res, err := tx.Exec("DELETE FROM agents WHERE name='retired'")
	if err != nil {
		t.Fatal(err)
	}
	if n, err := res.RowsAffected(); err != nil || n != 1 {
		t.Fatalf("delete rows=%d err=%v", n, err)
	}
	_, err = tx.Exec("INSERT INTO agents VALUES('retired', ?)", hash(token()))
	var sqliteErr *sqlite.Error
	if !errors.As(err, &sqliteErr) || sqliteErr.Code()&255 != 19 || !strings.Contains(err.Error(), "mailbox_ids.box") {
		t.Fatalf("expected retained mailbox identity constraint, got %v", err)
	}
	var id string
	if err := tx.QueryRow("SELECT id FROM mailbox_ids WHERE box='retired'").Scan(&id); err != nil || id != original {
		t.Fatalf("identity after failed insert: id=%q err=%v", id, err)
	}
	var addresses int
	if err := tx.QueryRow("SELECT count(*) FROM addresses WHERE box='retired' AND address='retired' AND current=1").Scan(&addresses); err != nil || addresses != 1 {
		t.Fatalf("address after failed insert: count=%d err=%v", addresses, err)
	}
	var agents int
	if err := tx.QueryRow("SELECT count(*) FROM agents WHERE name='retired'").Scan(&agents); err != nil || agents != 0 {
		t.Fatalf("failed insert left agent count=%d err=%v", agents, err)
	}
}
