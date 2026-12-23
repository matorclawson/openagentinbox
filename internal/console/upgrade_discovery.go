package console

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"regexp"
	"time"

	"github.com/rodriveracom/openagentinbox/internal/releaseupdate"
)

const latestReleaseURL = "https://api.github.com/repos/rodriveracom/openagentinbox/releases/latest"
const releaseDownloadBase = "https://github.com/rodriveracom/openagentinbox/releases/download/"

var releaseSHA256 = regexp.MustCompile(`^sha256:[0-9a-f]{64}$`)

type releaseInfo struct {
	Latest           string `json:"latest"`
	Changelog        string `json:"changelog,omitempty"`
	PackageAvailable bool   `json:"packageAvailable"`
	UpgradesEnabled  bool   `json:"upgradesEnabled"`
	packageAsset     *releaseAsset
	manifestAsset    *releaseAsset
	signatureAsset   *releaseAsset
}

type releaseAsset struct {
	Name        string `json:"name"`
	State       string `json:"state"`
	Size        int64  `json:"size"`
	Digest      string `json:"digest"`
	DownloadURL string `json:"browser_download_url"`
}

func publishedAsset(tag, name string, maxBytes int64, assets []releaseAsset) *releaseAsset {
	url := releaseDownloadBase + tag + "/" + name
	var found *releaseAsset
	for _, asset := range assets {
		if asset.Name != name {
			continue
		}
		if found != nil || asset.State != "uploaded" || asset.Size <= 0 || asset.Size > maxBytes ||
			!releaseSHA256.MatchString(asset.Digest) || asset.DownloadURL != url {
			return nil
		}
		found = &asset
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
	if json.Unmarshal(b, &release) != nil || release.Draft == nil || *release.Draft || release.Prerelease == nil || *release.Prerelease || len(release.Tag) > 64 || !releaseupdate.Tag.MatchString(release.Tag) {
		return releaseInfo{}, errors.New("invalid release response")
	}
	archive := publishedAsset(release.Tag, releaseupdate.PackageName(release.Tag), releaseupdate.MaxArchive, release.Assets)
	manifest := publishedAsset(release.Tag, releaseupdate.Manifest, releaseupdate.MaxManifest, release.Assets)
	signature := publishedAsset(release.Tag, releaseupdate.Signature, releaseupdate.SignatureSize, release.Assets)
	available := archive != nil && manifest != nil && signature != nil && signature.Size == releaseupdate.SignatureSize
	return releaseInfo{
		Latest:           release.Tag,
		Changelog:        release.Body,
		PackageAvailable: available,
		packageAsset:     archive,
		manifestAsset:    manifest,
		signatureAsset:   signature,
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
	release.UpgradesEnabled = s.stageUpgrades
	return release, nil
}
