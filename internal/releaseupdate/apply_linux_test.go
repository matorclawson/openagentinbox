package releaseupdate

import (
	"archive/tar"
	"compress/gzip"
	"encoding/json"
	"os"
	"path/filepath"
	"testing"

	"golang.org/x/sys/unix"
)

func TestVerifyRequestCopiesOnlySignedBytes(t *testing.T) {
	archive := []byte("release package")
	stage, key, manifest, signature := signedFixture(t, archive)
	record, err := json.Marshal(stage)
	if err != nil {
		t.Fatal(err)
	}
	for _, test := range []struct {
		name, installed string
		payload         []byte
		link            bool
		wantOK          bool
	}{
		{"valid", "0.14.0", archive, false, true},
		{"replay", "0.15.0", archive, false, false},
		{"downgrade", "0.16.0", archive, false, false},
		{"same length tampering", "0.14.0", []byte("reLease package"), false, false},
		{"symlink", "0.14.0", archive, true, false},
	} {
		t.Run(test.name, func(t *testing.T) {
			dir := t.TempDir()
			work := t.TempDir()
			for name, contents := range map[string][]byte{Record: record, Manifest: manifest, Signature: signature} {
				if err := os.WriteFile(filepath.Join(dir, name), contents, 0600); err != nil {
					t.Fatal(err)
				}
			}
			archivePath := filepath.Join(dir, Archive)
			if test.link {
				if err := os.Symlink(filepath.Join(dir, Manifest), archivePath); err != nil {
					t.Fatal(err)
				}
			} else if err := os.WriteFile(archivePath, test.payload, 0600); err != nil {
				t.Fatal(err)
			}
			fd, err := unix.Open(dir, directory, 0)
			if err != nil {
				t.Fatal(err)
			}
			defer unix.Close(fd)
			if _, err := verifyRequest(fd, key, test.installed, work); (err == nil) != test.wantOK {
				t.Fatalf("verification error: %v", err)
			}
			if test.wantOK {
				if err := os.WriteFile(archivePath, []byte("changed after verification"), 0600); err != nil {
					t.Fatal(err)
				}
				if got, err := os.ReadFile(filepath.Join(work, Archive)); err != nil || string(got) != string(archive) {
					t.Fatalf("verified private copy %q, error %v", got, err)
				}
			}
		})
	}
}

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
