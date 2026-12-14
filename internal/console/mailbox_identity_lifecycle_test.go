package console

import (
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
	if got := identity(); got != original {
		t.Fatalf("identity changed on rename: %s != %s", got, original)
	}
	if _, err := s.db.Exec("UPDATE agents SET key=? WHERE name='retired'", hash(token())); err != nil {
		t.Fatal(err)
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
	if got := identity(); got != original {
		t.Fatalf("identity changed on unarchive: %s != %s", got, original)
	}
}
