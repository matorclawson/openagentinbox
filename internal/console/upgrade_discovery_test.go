package console

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/rodriveracom/openagentinbox/internal/releaseupdate"
)

type releaseRoundTrip func(*http.Request) (*http.Response, error)

func (f releaseRoundTrip) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func TestLatestRelease(t *testing.T) {
	for _, tc := range []struct {
		name, body string
		want       releaseInfo
		status     int
	}{
		{"stable", `{"tag_name":"v1.2.3","draft":false,"prerelease":false,"body":"Release notes\nSecond line"}`, releaseInfo{Latest: "v1.2.3", Changelog: "Release notes\nSecond line"}, 200},
		{"no notes", `{"tag_name":"v1.2.3","draft":false,"prerelease":false,"body":null}`, releaseInfo{Latest: "v1.2.3"}, 200},
		{"prerelease", `{"tag_name":"v1.2.3","draft":false,"prerelease":true}`, releaseInfo{}, 200},
		{"draft", `{"tag_name":"v1.2.3","draft":true,"prerelease":false}`, releaseInfo{}, 200},
		{"missing flags", `{"tag_name":"v1.2.3"}`, releaseInfo{}, 200},
		{"null flags", `{"tag_name":"v1.2.3","draft":null,"prerelease":false}`, releaseInfo{}, 200},
		{"invalid tag", `{"tag_name":"v1.2.3/../../x","draft":false,"prerelease":false}`, releaseInfo{}, 200},
		{"leading zero", `{"tag_name":"v01.2.3","draft":false,"prerelease":false}`, releaseInfo{}, 200},
		{"oversize", strings.Repeat(" ", 65537), releaseInfo{}, 200},
		{"redirect", ``, releaseInfo{}, 302},
	} {
		t.Run(tc.name, func(t *testing.T) {
			client := &http.Client{Transport: releaseRoundTrip(func(r *http.Request) (*http.Response, error) {
				if r.URL.String() != latestReleaseURL || r.Method != "GET" {
					t.Fatalf("unexpected request: %s %s", r.Method, r.URL)
				}
				return &http.Response{StatusCode: tc.status, Header: make(http.Header), Body: io.NopCloser(strings.NewReader(tc.body))}, nil
			})}
			got, err := latestRelease(context.Background(), client)
			if got != tc.want || (err != nil) != (tc.want.Latest == "") {
				t.Fatalf("got %+v, %v, want %+v", got, err, tc.want)
			}
		})
	}
}

func TestReleaseDiscoveryDoesNotFollowRedirect(t *testing.T) {
	client := discoveryClient()
	calls := 0
	client.Transport = releaseRoundTrip(func(r *http.Request) (*http.Response, error) {
		calls++
		h := make(http.Header)
		h.Set("Location", "https://example.invalid/redirected")
		return &http.Response{StatusCode: http.StatusFound, Header: h, Body: io.NopCloser(strings.NewReader("")), Request: r}, nil
	})
	if _, err := latestRelease(context.Background(), client); err == nil || calls != 1 {
		t.Fatalf("redirect: calls=%d err=%v", calls, err)
	}
}

func releaseFixtureAsset(tag, name, contents string) releaseAsset {
	return releaseAsset{Name: name, State: "uploaded", Size: int64(len(contents)),
		Digest: "sha256:" + hash(contents), DownloadURL: releaseDownloadBase + tag + "/" + name}
}

func TestLatestReleasePackageAvailability(t *testing.T) {
	const tag = "v1.2.3"
	const name = "openagentinbox-1.2.3-release.tar.gz"
	published := releaseAsset{
		Name:        name,
		State:       "uploaded",
		Size:        4096,
		Digest:      "sha256:" + strings.Repeat("0a", 32),
		DownloadURL: "https://github.com/rodriveracom/openagentinbox/releases/download/v1.2.3/" + name,
	}
	for _, test := range []struct {
		name   string
		assets func(releaseAsset) []releaseAsset
		want   bool
	}{
		{"published", func(a releaseAsset) []releaseAsset { return []releaseAsset{a} }, true},
		{"missing", func(releaseAsset) []releaseAsset { return nil }, false},
		{"duplicate", func(a releaseAsset) []releaseAsset { return []releaseAsset{a, a} }, false},
		{"source archive", func(a releaseAsset) []releaseAsset {
			a.Name = "openagentinbox-1.2.3-source.zip"
			return []releaseAsset{a}
		}, false},
		{"still uploading", func(a releaseAsset) []releaseAsset {
			a.State = "starter"
			return []releaseAsset{a}
		}, false},
		{"missing digest", func(a releaseAsset) []releaseAsset {
			a.Digest = ""
			return []releaseAsset{a}
		}, false},
		{"oversize", func(a releaseAsset) []releaseAsset {
			a.Size = releaseupdate.MaxArchive + 1
			return []releaseAsset{a}
		}, false},
		{"mismatched path", func(a releaseAsset) []releaseAsset {
			a.DownloadURL = strings.Replace(a.DownloadURL, "/v1.2.3/", "/v1.2.2/", 1)
			return []releaseAsset{a}
		}, false},
	} {
		t.Run(test.name, func(t *testing.T) {
			body, err := json.Marshal(object{
				"tag_name": tag, "body": "Published notes", "draft": false, "prerelease": false,
				"assets": append(test.assets(published),
					releaseFixtureAsset(tag, releaseupdate.Manifest, "{}"),
					releaseFixtureAsset(tag, releaseupdate.Signature, strings.Repeat("s", releaseupdate.SignatureSize))),
			})
			if err != nil {
				t.Fatal(err)
			}
			client := &http.Client{Transport: releaseRoundTrip(func(r *http.Request) (*http.Response, error) {
				if r.URL.String() != latestReleaseURL {
					t.Fatalf("unexpected discovery request: %s", r.URL)
				}
				return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(string(body)))}, nil
			})}
			got, err := latestRelease(context.Background(), client)
			if test.want && (got.packageAsset == nil || *got.packageAsset != published) {
				t.Fatalf("unexpected package: %+v", got.packageAsset)
			}
			got.packageAsset, got.manifestAsset, got.signatureAsset = nil, nil, nil
			want := releaseInfo{Latest: tag, Changelog: "Published notes", PackageAvailable: test.want}
			if err != nil || got != want {
				t.Fatalf("got %+v, %v, want %+v", got, err, want)
			}
		})
	}
}

func TestUnpublishedSignatureDisablesUpgrade(t *testing.T) {
	const tag = "v1.2.3"
	archive := releaseFixtureAsset(tag, releaseupdate.PackageName(tag), "archive")
	manifest := releaseFixtureAsset(tag, releaseupdate.Manifest, "{}")
	for _, signature := range [][]releaseAsset{
		nil,
		{releaseFixtureAsset(tag, releaseupdate.Signature, "truncated signature")},
	} {
		body, err := json.Marshal(object{"tag_name": tag, "draft": false, "prerelease": false,
			"assets": append([]releaseAsset{archive, manifest}, signature...)})
		if err != nil {
			t.Fatal(err)
		}
		client := &http.Client{Transport: releaseRoundTrip(func(*http.Request) (*http.Response, error) {
			return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(string(body)))}, nil
		})}
		got, err := latestRelease(context.Background(), client)
		if err != nil || got.Latest != tag || got.PackageAvailable {
			t.Fatalf("unsigned release discovery = %+v, %v", got, err)
		}
	}
}

func TestReleaseDiscoveryRequiresOwnerSession(t *testing.T) {
	s := archiveServer(t)
	mux := http.NewServeMux()
	s.routes(mux)
	w := httptest.NewRecorder()
	mux.ServeHTTP(w, httptest.NewRequest("GET", "/api/desk/release", nil))
	if w.Code != http.StatusUnauthorized {
		t.Fatalf("got %d, want 401", w.Code)
	}
}

func TestUpgradeActionRequiresOwnerAndOriginAndFailsClosed(t *testing.T) {
	s := archiveServer(t)
	s.origin = "https://inbox.example"
	if _, err := s.db.Exec("INSERT INTO sessions VALUES(?,?,NULL)", hash("owner-session"), now()+60000); err != nil {
		t.Fatal(err)
	}
	mux := http.NewServeMux()
	s.routes(mux)
	for _, tc := range []struct {
		name, origin string
		owner        bool
		want         int
	}{
		{"missing origin", "", true, 403}, {"wrong origin", "https://other.example", true, 403},
		{"no owner", s.origin, false, 401}, {"owner", s.origin, true, 503},
	} {
		t.Run(tc.name, func(t *testing.T) {
			r := httptest.NewRequest("POST", "/api/desk/upgrade", strings.NewReader(`{"version":"v1.2.3"}`))
			r.Header.Set("Origin", tc.origin)
			if tc.owner {
				r.AddCookie(&http.Cookie{Name: "oai_session", Value: "owner-session"})
			}
			w := httptest.NewRecorder()
			mux.ServeHTTP(w, r)
			if w.Code != tc.want {
				t.Fatalf("got %d, want %d: %s", w.Code, tc.want, w.Body.String())
			}
		})
	}
}
