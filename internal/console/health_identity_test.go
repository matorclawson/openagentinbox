package console

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"

	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

func TestHealthBuildIdentity(t *testing.T) {
	store, err := deliverystore.Open(filepath.Join(t.TempDir(), "health.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	if _, err := store.Writer().Exec(schema); err != nil {
		t.Fatal(err)
	}
	s := server{store: store}
	w := httptest.NewRecorder()
	s.health("fixture").ServeHTTP(w, httptest.NewRequest(http.MethodGet, "/api/health", nil))
	if w.Code != http.StatusOK {
		t.Fatalf("status %d: %s", w.Code, w.Body.String())
	}
	var got struct {
		Version  string `json:"version"`
		Commit   string `json:"commit"`
		Instance string `json:"instance"`
		Setup    bool   `json:"setup"`
	}
	if err := json.Unmarshal(w.Body.Bytes(), &got); err != nil {
		t.Fatal(err)
	}
	version, commit := os.Getenv("TEST_BUILD_VERSION"), os.Getenv("TEST_BUILD_COMMIT")
	if version == "" || commit == "" {
		version, commit = "dev", "unknown"
	}
	if got.Version != version || got.Commit != commit || got.Instance != "fixture" || !got.Setup {
		t.Fatalf("unexpected health: %+v", got)
	}
	if w.Header().Get("Cache-Control") != "no-store" {
		t.Fatal("health response is cacheable")
	}
}
