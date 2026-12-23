package console

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/rodriveracom/openagentinbox/internal/releaseupdate"
)

func upgradeDownloadClient() *http.Client {
	return &http.Client{
		Timeout: 45 * time.Second,
		CheckRedirect: func(req *http.Request, via []*http.Request) error {
			host := req.URL.Host
			if len(via) == 1 && req.URL.Scheme == "https" && req.URL.User == nil &&
				(host == "release-assets.githubusercontent.com" || host == "objects.githubusercontent.com") {
				req.Header.Del("Referer")
				return nil
			}
			return http.ErrUseLastResponse
		},
	}
}

func (s *server) startUpgrade(w http.ResponseWriter, r *http.Request) (any, error) {
	if !s.stageUpgrades {
		return nil, failure{503, "Upgrade service unavailable"}
	}
	var request struct {
		Version string `json:"version"`
	}
	r.Body = http.MaxBytesReader(w, r.Body, 1024)
	if err := input(r, &request); err != nil {
		return nil, err
	}
	record, err := s.stageUpgrade(r.Context(), request.Version, discoveryClient(), upgradeDownloadClient())
	if err != nil {
		return nil, err
	}
	return object{"state": "staged", "attempt": record.Attempt}, nil
}

func (s *server) stageUpgrade(ctx context.Context, version string, discovery, download *http.Client) (releaseupdate.Staged, error) {
	var empty releaseupdate.Staged
	if !releaseupdate.Newer(version, RunningVersion) {
		return empty, failure{400, "Select a newer stable release"}
	}
	if !s.upgradeMu.TryLock() {
		return empty, failure{409, "A release is already being staged"}
	}
	defer s.upgradeMu.Unlock()

	root := filepath.Join(s.dir, "upgrade-staging")
	pending := filepath.Join(root, "pending")
	if err := os.Mkdir(root, 0700); err == nil {
		if err := syncUpgradeDirectory(s.dir); err != nil {
			return empty, failure{503, "Upgrade staging unavailable"}
		}
	} else if !errors.Is(err, os.ErrExist) {
		return empty, failure{503, "Upgrade staging unavailable"}
	}
	info, err := os.Lstat(root)
	if err != nil || !info.IsDir() || info.Mode().Perm() != 0700 {
		return empty, failure{503, "Upgrade staging unavailable"}
	}
	if _, err := os.Lstat(pending); err == nil {
		record, err := stagedUpgradeRecord(pending)
		if err != nil || record.Version != version {
			return empty, failure{409, "An upgrade is already staged"}
		}
		return record, nil
	} else if !errors.Is(err, os.ErrNotExist) {
		return empty, failure{503, "Upgrade staging unavailable"}
	}

	release, err := latestRelease(ctx, discovery)
	if err != nil {
		return empty, failure{503, "Release check unavailable"}
	}
	if release.Latest != version || !release.PackageAvailable {
		return empty, failure{409, "The selected release package is no longer available"}
	}
	work, err := os.MkdirTemp(root, ".download-")
	if err != nil {
		return empty, failure{503, "Upgrade staging unavailable"}
	}
	defer os.RemoveAll(work)
	asset := *release.packageAsset
	for _, file := range []struct {
		name  string
		asset releaseAsset
	}{
		{releaseupdate.Archive, asset},
		{releaseupdate.Manifest, *release.manifestAsset},
		{releaseupdate.Signature, *release.signatureAsset},
	} {
		if err := downloadRelease(ctx, download, file.asset, filepath.Join(work, file.name)); err != nil {
			return empty, failure{503, "Could not download and verify the release package"}
		}
	}
	record := releaseupdate.Staged{
		Schema: releaseupdate.Schema, Attempt: uuid.NewString(), Version: version,
		SHA256: strings.TrimPrefix(asset.Digest, "sha256:"), Size: asset.Size,
	}
	if err := commitStagedRelease(ctx, work, root, pending, record); err != nil {
		return empty, failure{503, "Could not record the staged release"}
	}
	return record, nil
}

func stagedUpgradeRecord(dir string) (releaseupdate.Staged, error) {
	var record releaseupdate.Staged
	info, err := os.Lstat(dir)
	if err != nil || !info.IsDir() {
		return record, errors.New("invalid staged release directory")
	}
	path := filepath.Join(dir, releaseupdate.Record)
	info, err = os.Lstat(path)
	if err != nil || !info.Mode().IsRegular() || info.Size() > 1024 {
		return record, errors.New("invalid staged release record")
	}
	data, err := os.ReadFile(path)
	if err != nil || json.Unmarshal(data, &record) != nil || !record.Valid() {
		return releaseupdate.Staged{}, errors.New("invalid staged release record")
	}
	for _, file := range []struct {
		name     string
		min, max int64
	}{
		{releaseupdate.Archive, record.Size, record.Size},
		{releaseupdate.Manifest, 1, releaseupdate.MaxManifest},
		{releaseupdate.Signature, releaseupdate.SignatureSize, releaseupdate.SignatureSize},
	} {
		info, err := os.Lstat(filepath.Join(dir, file.name))
		if err != nil || !info.Mode().IsRegular() || info.Size() < file.min || info.Size() > file.max {
			return releaseupdate.Staged{}, errors.New("invalid staged release file")
		}
	}
	return record, nil
}

func downloadRelease(ctx context.Context, client *http.Client, asset releaseAsset, path string) error {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, asset.DownloadURL, nil)
	if err != nil {
		return err
	}
	req.Header.Set("Accept-Encoding", "identity")
	resp, err := client.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK || (resp.ContentLength >= 0 && resp.ContentLength != asset.Size) {
		return errors.New("unexpected release download response")
	}
	archive, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return err
	}
	defer archive.Close()
	sum := sha256.New()
	n, err := io.Copy(io.MultiWriter(archive, sum), io.LimitReader(resp.Body, asset.Size+1))
	if err != nil {
		return err
	}
	if n != asset.Size || "sha256:"+hex.EncodeToString(sum.Sum(nil)) != asset.Digest {
		return errors.New("release size or digest differs from discovery")
	}
	return archive.Sync()
}

func commitStagedRelease(ctx context.Context, work, root, pending string, record releaseupdate.Staged) error {
	file, err := os.OpenFile(filepath.Join(work, releaseupdate.Record), os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return err
	}
	writeErr := json.NewEncoder(file).Encode(record)
	syncErr := file.Sync()
	if err := errors.Join(writeErr, syncErr, file.Close()); err != nil {
		return err
	}
	if err := syncUpgradeDirectory(work); err != nil {
		return err
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	// An already published directory is nonempty, so rename cannot overwrite it.
	if err := os.Rename(work, pending); err != nil {
		return err
	}
	return syncUpgradeDirectory(root)
}

func syncUpgradeDirectory(path string) error {
	dir, err := os.Open(path)
	if err != nil {
		return err
	}
	defer dir.Close()
	return dir.Sync()
}
