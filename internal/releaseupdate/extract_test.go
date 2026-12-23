package releaseupdate

import (
	"archive/tar"
	"compress/gzip"
	"os"
	"path/filepath"
	"testing"
)

func TestExtractPackageRejectsLinksAndEscapes(t *testing.T) {
	for _, entry := range []tar.Header{
		{Name: "web/deploy/upgrade-native.sh", Typeflag: tar.TypeReg, Mode: 0755},
		{Name: "web/deploy/upgrade-native.sh", Typeflag: tar.TypeSymlink, Linkname: "/bin/sh"},
		{Name: "web/deploy/upgrade-native.sh", Typeflag: tar.TypeLink, Linkname: "/bin/sh"},
		{Name: "../escape", Typeflag: tar.TypeReg, Mode: 0755},
	} {
		t.Run(entry.Name+string(entry.Typeflag), func(t *testing.T) {
			f, err := os.CreateTemp(t.TempDir(), "package-*.tgz")
			if err != nil {
				t.Fatal(err)
			}
			gz := gzip.NewWriter(f)
			tr := tar.NewWriter(gz)
			for _, h := range []tar.Header{
				{Name: "web/", Typeflag: tar.TypeDir, Mode: 0755},
				{Name: "web/deploy/", Typeflag: tar.TypeDir, Mode: 0755},
				entry,
			} {
				if err := tr.WriteHeader(&h); err != nil {
					t.Fatal(err)
				}
			}
			for _, close := range []func() error{tr.Close, gz.Close, f.Close} {
				if err := close(); err != nil {
					t.Fatal(err)
				}
			}
			root := t.TempDir()
			wantOK := entry.Typeflag == tar.TypeReg && entry.Name == "web/deploy/upgrade-native.sh"
			if err := extractPackage(f.Name(), root); (err == nil) != wantOK {
				t.Fatalf("extraction error: %v", err)
			}
			if wantOK {
				info, err := os.Stat(filepath.Join(root, entry.Name))
				if err != nil || info.Mode().Perm()&0100 == 0 {
					t.Fatalf("missing executable: %v, %v", info, err)
				}
			}
		})
	}
}
