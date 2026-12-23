package releaseupdate

import (
	"archive/tar"
	"compress/gzip"
	"errors"
	"fmt"
	"io"
	"os"
	"path"
	"path/filepath"
	"strings"
)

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
