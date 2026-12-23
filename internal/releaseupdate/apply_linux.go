package releaseupdate

import (
	"archive/tar"
	"compress/gzip"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"strings"

	"golang.org/x/sys/unix"
)

const (
	dataDir   = "/var/lib/openagentinbox"
	applyDir  = "/var/lib/openagentinbox-upgrade"
	keyPath   = "/etc/openagentinbox/release-signing.pub"
	directory = unix.O_RDONLY | unix.O_DIRECTORY | unix.O_NOFOLLOW | unix.O_CLOEXEC
)

// Apply claims one daemon-owned request and executes the native importer only
// after verifying a private copy of the package against the installed release key.
func Apply(installed string) error {
	if os.Geteuid() != 0 {
		return errors.New("run the OpenAgentInbox upgrade apply service as root")
	}
	data, err := unix.Open(dataDir, directory, 0)
	if err != nil {
		return err
	}
	defer unix.Close(data)
	queue, err := unix.Openat(data, "upgrade-staging", directory, 0)
	if err != nil {
		return err
	}
	defer unix.Close(queue)

	work, err := os.MkdirTemp(applyDir, "attempt-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(work)
	claimed := "." + filepath.Base(work)
	if err := unix.Renameat(queue, "pending", queue, claimed); err != nil {
		if errors.Is(err, unix.ENOENT) {
			return nil
		}
		return fmt.Errorf("claim staged release: %w", err)
	}
	request, err := unix.Openat(queue, claimed, directory, 0)
	if err != nil {
		_ = unix.Unlinkat(queue, claimed, 0)
		return fmt.Errorf("staged release directory: %w", err)
	}
	defer func() {
		// The daemon can mutate the claimed directory. Remove only the known
		// handoff entries via the descriptor and never traverse its contents.
		for _, name := range []string{Archive, Record, Manifest, Signature} {
			_ = unix.Unlinkat(request, name, 0)
		}
		_ = unix.Close(request)
		_ = unix.Unlinkat(queue, claimed, unix.AT_REMOVEDIR)
	}()

	key, err := installedKey()
	if err != nil {
		return fmt.Errorf("release signing key: %w", err)
	}
	stage, err := verifyRequest(request, key, installed, work)
	if err != nil {
		return err
	}
	payload := filepath.Join(work, "payload")
	if err := os.Mkdir(payload, 0700); err != nil {
		return err
	}
	if err := extractPackage(filepath.Join(work, Archive), payload); err != nil {
		return fmt.Errorf("extract verified release: %w", err)
	}
	// Leave a root-owned marker if the helper is interrupted during the native
	// transition. A subsequent request must not rerun an interrupted migration.
	marker := filepath.Join(applyDir, "applying")
	f, err := os.OpenFile(marker, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return fmt.Errorf("claim native upgrade (inspect %s if an upgrade was interrupted): %w", marker, err)
	}
	_, writeErr := fmt.Fprintln(f, stage.Attempt, installed, stage.Version)
	if err := errors.Join(writeErr, f.Sync(), f.Close()); err != nil {
		return err
	}
	state, err := os.Open(applyDir)
	if err != nil {
		return err
	}
	defer state.Close()
	if err := state.Sync(); err != nil {
		return err
	}
	fmt.Printf("Applying verified OpenAgentInbox release %s (attempt %s)\n", stage.Version, stage.Attempt)
	cmd := exec.Command("/bin/bash", filepath.Join(payload, "web/deploy/upgrade-native.sh"),
		"--staged-version", stage.Version[1:], installed)
	cmd.Env = []string{"PATH=/usr/sbin:/usr/bin:/sbin:/bin", "HOME=/root", "LANG=C"}
	cmd.Stdout, cmd.Stderr = os.Stdout, os.Stderr
	runErr := cmd.Run()
	if runErr != nil {
		// Keep the marker on any native failure. The journal explains whether
		// the previous service recovered or the public store needs attention.
		return fmt.Errorf("native upgrade failed: %w", runErr)
	}
	if err := os.Remove(marker); err != nil {
		return err
	}
	return state.Sync()
}

func installedKey() (ed25519.PublicKey, error) {
	f, err := openRegular(unix.AT_FDCWD, keyPath, 4096)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	var st unix.Stat_t
	if err := unix.Fstat(int(f.Fd()), &st); err != nil {
		return nil, err
	}
	if st.Uid != 0 || st.Mode&0022 != 0 {
		return nil, errors.New("release key must be root-owned and writable only by root")
	}
	data, err := readBounded(f, 4096)
	if err != nil {
		return nil, err
	}
	return PublicKey(data)
}

func verifyRequest(request int, key ed25519.PublicKey, installed, work string) (Staged, error) {
	var stage Staged
	record, err := readRequestFile(request, Record, 1024)
	if err != nil {
		return stage, err
	}
	if json.Unmarshal(record, &stage) != nil || !stage.Valid() || !Newer(stage.Version, installed) {
		return stage, errors.New("staged request does not identify a newer stable release")
	}
	manifest, err := readRequestFile(request, Manifest, MaxManifest)
	if err != nil {
		return stage, err
	}
	signature, err := readRequestFile(request, Signature, SignatureSize)
	if err != nil {
		return stage, err
	}
	expected, err := VerifiedDigest(key, stage, manifest, signature)
	if err != nil {
		return stage, err
	}
	in, err := openRegular(request, Archive, stage.Size)
	if err != nil {
		return stage, err
	}
	defer in.Close()
	out, err := os.OpenFile(filepath.Join(work, Archive), os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return stage, err
	}
	sum := sha256.New()
	n, copyErr := io.Copy(io.MultiWriter(out, sum), io.LimitReader(in, stage.Size+1))
	if err := errors.Join(copyErr, out.Close()); err != nil {
		return stage, err
	}
	if n != stage.Size || hex.EncodeToString(sum.Sum(nil)) != expected {
		return stage, errors.New("copied package size or SHA-256 does not match the verified request")
	}
	return stage, nil
}

// Inspect the inode without opening it for reading. The daemon controls these
// names, so a device, FIFO, or symlink must never be opened as root for I/O.
func openRegular(dir int, name string, limit int64) (*os.File, error) {
	fd, err := unix.Openat(dir, name, unix.O_PATH|unix.O_NOFOLLOW|unix.O_CLOEXEC, 0)
	if err != nil {
		return nil, err
	}
	defer unix.Close(fd)
	var st unix.Stat_t
	if err := unix.Fstat(fd, &st); err != nil {
		return nil, err
	}
	if st.Mode&unix.S_IFMT != unix.S_IFREG || st.Size <= 0 || st.Size > limit {
		return nil, fmt.Errorf("invalid regular file %s", name)
	}
	return os.Open(fmt.Sprintf("/proc/self/fd/%d", fd))
}

func readBounded(file *os.File, limit int64) ([]byte, error) {
	data, err := io.ReadAll(io.LimitReader(file, limit+1))
	if int64(len(data)) > limit {
		return nil, errors.New("staged file exceeds its size limit")
	}
	return data, err
}

func readRequestFile(dir int, name string, limit int64) ([]byte, error) {
	f, err := openRegular(dir, name, limit)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	return readBounded(f, limit)
}

func extractPackage(archive, destination string) error {
	in, err := os.Open(archive)
	if err != nil {
		return err
	}
	defer in.Close()
	gz, err := gzip.NewReader(in)
	if err != nil {
		return err
	}
	defer gz.Close()
	tape := tar.NewReader(gz)
	const maxExpanded = 1 << 30
	var expanded int64
	for entries := 0; ; entries++ {
		h, err := tape.Next()
		if errors.Is(err, io.EOF) {
			// Consume the tar padding and verify the gzip trailer without
			// allowing unlimited decompression after the last tar entry.
			n, err := io.Copy(io.Discard, io.LimitReader(gz, 64<<10))
			if n == 64<<10 {
				return errors.New("excess data after the release tar")
			}
			return err
		}
		if err != nil {
			return err
		}
		name := h.Name
		if h.Typeflag == tar.TypeDir {
			name = strings.TrimSuffix(name, "/")
		}
		if entries >= 50000 || !filepath.IsLocal(name) || name == "." || name != path.Clean(name) ||
			strings.Contains(name, "\\") || h.Size < 0 || h.Size > maxExpanded-expanded {
			return errors.New("invalid or oversized release tar entry")
		}
		expanded += h.Size
		target := filepath.Join(destination, name)
		switch h.Typeflag {
		case tar.TypeDir:
			if err := os.Mkdir(target, 0755); err != nil {
				return err
			}
		case tar.TypeReg:
			mode := os.FileMode(0644)
			if h.Mode&0111 != 0 {
				mode = 0755
			}
			f, err := os.OpenFile(target, os.O_WRONLY|os.O_CREATE|os.O_EXCL, mode)
			if err != nil {
				return err
			}
			_, copyErr := io.Copy(f, tape)
			if err := errors.Join(copyErr, f.Close()); err != nil {
				return err
			}
		default:
			return fmt.Errorf("unsupported release tar entry %q", name)
		}
	}
}
