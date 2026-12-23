package console

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/rodriveracom/openagentinbox/internal/releaseupdate"
)

func TestStageUpgradeVerifiesAndPublishesOnce(t *testing.T) {
	const version = "v1.2.3"
	const archive = "synthetic release bytes"
	const name = "openagentinbox-1.2.3-release.tar.gz"
	asset := releaseAsset{
		Name:        name,
		State:       "uploaded",
		Size:        int64(len(archive)),
		Digest:      "sha256:" + hash(archive),
		DownloadURL: releaseDownloadBase + version + "/" + name,
	}
	manifest := `{"product":"openagentinbox","version":"1.2.3"}`
	signature := strings.Repeat("s", releaseupdate.SignatureSize)
	metadata, err := json.Marshal(object{
		"tag_name": version, "draft": false, "prerelease": false,
		"assets": []releaseAsset{asset, releaseFixtureAsset(version, releaseupdate.Manifest, manifest),
			releaseFixtureAsset(version, releaseupdate.Signature, signature)},
	})
	if err != nil {
		t.Fatal(err)
	}
	var discoveries int
	discovery := &http.Client{Transport: releaseRoundTrip(func(r *http.Request) (*http.Response, error) {
		discoveries++
		if r.URL.String() != latestReleaseURL {
			t.Fatalf("unexpected discovery URL: %s", r.URL)
		}
		return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(string(metadata)))}, nil
	})}
	var downloads int
	reply := "incorrect release bytes"
	download := &http.Client{Transport: releaseRoundTrip(func(r *http.Request) (*http.Response, error) {
		downloads++
		if r.Header.Get("Accept-Encoding") != "identity" {
			t.Fatalf("unexpected download encoding: %s", r.Header)
		}
		var body string
		switch r.URL.String() {
		case asset.DownloadURL:
			body = reply
		case releaseDownloadBase + version + "/" + releaseupdate.Manifest:
			body = manifest
		case releaseDownloadBase + version + "/" + releaseupdate.Signature:
			body = signature
		default:
			t.Fatalf("unexpected download request: %s", r.URL)
		}
		return &http.Response{StatusCode: 200, ContentLength: -1, Body: io.NopCloser(strings.NewReader(body))}, nil
	})}
	s := &server{dir: t.TempDir()}
	root := filepath.Join(s.dir, "upgrade-staging")
	pending := filepath.Join(root, "pending")

	for _, bad := range []string{"", "v0.14.0", "v0.13.9", "v1.2.3/extra", "v9.9.9"} {
		if _, err := s.stageUpgrade(context.Background(), bad, discovery, download); err == nil {
			t.Fatalf("staged invalid version %q", bad)
		}
	}
	if discoveries != 1 || downloads != 0 {
		t.Fatalf("invalid versions caused %d discoveries, %d downloads", discoveries, downloads)
	}

	for _, content := range []string{strings.Repeat("x", len(archive)), archive[:len(archive)-1], archive + "extra"} {
		reply = content
		if _, err := s.stageUpgrade(context.Background(), version, discovery, download); err == nil {
			t.Fatal("staged the wrong bytes")
		}
		if files, err := os.ReadDir(root); err != nil || len(files) != 0 {
			t.Fatalf("failed staging left files: %v, %v", files, err)
		}
	}

	reply = archive
	got, err := s.stageUpgrade(context.Background(), version, discovery, download)
	if err != nil || got.Schema != releaseupdate.Schema || got.SHA256 != hash(archive) || got.Attempt == "" {
		t.Fatalf("stage returned %+v, %v", got, err)
	}
	for name, want := range map[string]string{
		releaseupdate.Archive: archive, releaseupdate.Manifest: manifest, releaseupdate.Signature: signature,
	} {
		if data, err := os.ReadFile(filepath.Join(pending, name)); err != nil || string(data) != want {
			t.Fatalf("staged %s = %q, %v", name, data, err)
		}
	}
	// A restarted daemon can return the same staged attempt with no outbound requests.
	s = &server{dir: s.dir}
	if again, err := s.stageUpgrade(context.Background(), version, nil, nil); err != nil || again != got {
		t.Fatalf("retry returned %+v, %v, want %+v", again, err, got)
	}
	if _, err := s.stageUpgrade(context.Background(), "v1.2.4", nil, nil); err == nil {
		t.Fatal("replaced the existing staged release")
	}
	if downloads != 6 {
		t.Fatalf("downloads = %d, want 6", downloads)
	}
	ownerServer := archiveServer(t)
	ownerServer.dir, ownerServer.origin, ownerServer.stageUpgrades = s.dir, "https://inbox.example", true
	if _, err := ownerServer.db.Exec("INSERT INTO sessions VALUES(?,?,NULL)", hash("stage-owner"), now()+60000); err != nil {
		t.Fatal(err)
	}
	mux := http.NewServeMux()
	ownerServer.routes(mux)
	request := httptest.NewRequest("POST", "/api/desk/upgrade", strings.NewReader(`{"version":"v1.2.3"}`))
	request.Header.Set("Origin", ownerServer.origin)
	request.AddCookie(&http.Cookie{Name: "oai_session", Value: "stage-owner"})
	response := httptest.NewRecorder()
	mux.ServeHTTP(response, request)
	var result map[string]string
	if response.Code != 200 || json.Unmarshal(response.Body.Bytes(), &result) != nil ||
		result["state"] != "staged" || result["attempt"] != got.Attempt {
		t.Fatalf("owner staging retry = %d %s", response.Code, response.Body)
	}
}

func TestUpgradeDownloadRedirect(t *testing.T) {
	client := upgradeDownloadClient()
	initial, _ := http.NewRequest("GET", releaseDownloadBase+"v1.2.3/file", nil)
	for _, test := range []struct {
		url   string
		allow bool
	}{
		{"https://release-assets.githubusercontent.com/path", true},
		{"https://objects.githubusercontent.com/path", true},
		{"http://release-assets.githubusercontent.com/path", false},
		{"https://release-assets.githubusercontent.com.example/path", false},
		{"https://release-assets.githubusercontent.com:8443/path", false},
	} {
		req, err := http.NewRequest("GET", test.url, nil)
		if err != nil {
			t.Fatal(err)
		}
		if err := client.CheckRedirect(req, []*http.Request{initial}); (err == nil) != test.allow {
			t.Fatalf("redirect to %s returned %v", test.url, err)
		}
	}
}
