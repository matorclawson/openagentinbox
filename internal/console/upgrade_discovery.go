package console

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"regexp"
	"strings"
	"time"
)

const latestReleaseURL = "https://api.github.com/repos/rodriveracom/openagentinbox/releases/latest"
const releaseDownloadBase = "https://github.com/rodriveracom/openagentinbox/releases/download/"
const maxReleasePackageBytes = 256 << 20

var releaseTag = regexp.MustCompile(`^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$`)
var releaseSHA256 = regexp.MustCompile(`^sha256:[0-9a-f]{64}$`)

type releaseInfo struct {
	Latest           string `json:"latest"`
	Changelog        string `json:"changelog,omitempty"`
	PackageAvailable bool   `json:"packageAvailable"`
}

type releaseAsset struct {
	Name        string `json:"name"`
	State       string `json:"state"`
	Size        int64  `json:"size"`
	Digest      string `json:"digest"`
	DownloadURL string `json:"browser_download_url"`
}

func hasReleasePackage(tag string, assets []releaseAsset) bool {
	name := "openagentinbox-" + strings.TrimPrefix(tag, "v") + "-release.tar.gz"
	url := releaseDownloadBase + tag + "/" + name
	found := false
	for _, asset := range assets {
		if asset.Name != name {
			continue
		}
		if found || asset.State != "uploaded" || asset.Size <= 0 || asset.Size > maxReleasePackageBytes ||
			!releaseSHA256.MatchString(asset.Digest) || asset.DownloadURL != url {
			return false
		}
		found = true
	}
	return found
}

// latestRelease provides display metadata. The upgrade helper must independently
// verify the signed release, asset and installation policy.
func latestRelease(ctx context.Context, client *http.Client) (releaseInfo, error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, latestReleaseURL, nil)
	if err != nil {
		return releaseInfo{}, err
	}
	req.Header.Set("Accept", "application/vnd.github+json")
	req.Header.Set("User-Agent", "openagentinbox-release-discovery")
	resp, err := client.Do(req)
	if err != nil {
		return releaseInfo{}, err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return releaseInfo{}, errors.New("release discovery unavailable")
	}
	b, err := io.ReadAll(io.LimitReader(resp.Body, 65537))
	if err != nil || len(b) > 65536 {
		return releaseInfo{}, errors.New("invalid release response")
	}
	var release struct {
		Tag        string         `json:"tag_name"`
		Body       string         `json:"body"`
		Draft      *bool          `json:"draft"`
		Prerelease *bool          `json:"prerelease"`
		Assets     []releaseAsset `json:"assets"`
	}
	if json.Unmarshal(b, &release) != nil || release.Draft == nil || *release.Draft || release.Prerelease == nil || *release.Prerelease || len(release.Tag) > 64 || !releaseTag.MatchString(release.Tag) {
		return releaseInfo{}, errors.New("invalid release response")
	}
	return releaseInfo{
		Latest:           release.Tag,
		Changelog:        release.Body,
		PackageAvailable: hasReleasePackage(release.Tag, release.Assets),
	}, nil
}

func discoveryClient() *http.Client {
	return &http.Client{Timeout: 5 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
}

func (s *server) releaseDiscovery(_ http.ResponseWriter, r *http.Request) (any, error) {
	client := discoveryClient()
	release, err := latestRelease(r.Context(), client)
	if err != nil {
		return nil, failure{503, "Release check unavailable"}
	}
	return release, nil
}

// startUpgrade remains fail-closed until the shared helper can authenticate the
// owner grant and durably bind the attempt to verified release metadata.
func (s *server) startUpgrade(_ http.ResponseWriter, _ *http.Request) (any, error) {
	return nil, failure{503, "Upgrade service unavailable"}
}
