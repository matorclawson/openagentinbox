package buildinfo

import (
	"runtime"
	"testing"
)

func TestStringUsesEmbeddedIdentity(t *testing.T) {
	oldVersion, oldCommit := Version, Commit
	t.Cleanup(func() { Version, Commit = oldVersion, oldCommit })
	Version, Commit = "1.2.3", "abc123"
	want := "inbox 1.2.3 (abc123, " + runtime.GOOS + "/" + runtime.GOARCH + ")"
	if got := String("inbox"); got != want {
		t.Fatalf("got %q, want %q", got, want)
	}
}
