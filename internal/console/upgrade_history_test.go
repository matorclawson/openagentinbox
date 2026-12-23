package console

import (
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestReadUpgradeRecord(t *testing.T) {
	path := filepath.Join(t.TempDir(), "upgrade.json")
	if got, err := readUpgradeRecord(path); got != nil || err != nil {
		t.Fatalf("missing record = %+v, %v", got, err)
	}
	record := `{"from":"0.13.4","to":"0.14.0","at":1798038000,"rolledBack":false}`
	for _, test := range []struct {
		name, body string
		valid      bool
		rolledBack bool
	}{
		{"success", record, true, false},
		{"rollback", strings.Replace(record, "false", "true", 1), true, true},
		{"no outcome", strings.Replace(record, `,"rolledBack":false`, "", 1), false, false},
		{"bad version", strings.Replace(record, "0.14.0", "preview", 1), false, false},
		{"no time", strings.Replace(record, "1798038000", "0", 1), false, false},
		{"oversize", record + strings.Repeat(" ", upgradeRecordLimit), false, false},
	} {
		t.Run(test.name, func(t *testing.T) {
			if err := os.WriteFile(path, []byte(test.body), 0600); err != nil {
				t.Fatal(err)
			}
			got, err := readUpgradeRecord(path)
			if !test.valid {
				if err == nil || got != nil {
					t.Fatalf("invalid record = %+v, %v", got, err)
				}
				return
			}
			if err != nil || got == nil || got.From != "0.13.4" || got.To != "0.14.0" ||
				got.At != 1798038000 || *got.RolledBack != test.rolledBack {
				t.Fatalf("record = %+v, %v", got, err)
			}
		})
	}
}

func TestUpgradeHistoryRequiresOwnerSession(t *testing.T) {
	mux := http.NewServeMux()
	archiveServer(t).routes(mux)
	w := httptest.NewRecorder()
	mux.ServeHTTP(w, httptest.NewRequest("GET", "/api/desk/upgrade-history", nil))
	if w.Code != http.StatusUnauthorized {
		t.Fatalf("got %d, want 401", w.Code)
	}
}
