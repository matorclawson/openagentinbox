package buildinfo

import (
	"os"
	"runtime"
	"testing"
)

func TestLinkerIdentity(t *testing.T) {
	wantVersion, wantCommit := os.Getenv("TEST_BUILD_VERSION"), os.Getenv("TEST_BUILD_COMMIT")
	if wantVersion == "" || wantCommit == "" {
		t.Skip("linker identity expectations not supplied")
	}
	if Version != wantVersion || Commit != wantCommit {
		t.Fatalf("embedded identity = %q %q, want %q %q", Version, Commit, wantVersion, wantCommit)
	}
}

func TestStringUsesEmbeddedIdentity(t *testing.T) {
	oldVersion, oldCommit := Version, Commit
	t.Cleanup(func() { Version, Commit = oldVersion, oldCommit })
	Version, Commit = "1.2.3", "abc123"
	want := "inbox 1.2.3 (abc123, " + runtime.GOOS + "/" + runtime.GOARCH + ")"
	if got := String("inbox"); got != want {
		t.Fatalf("got %q, want %q", got, want)
	}
}
