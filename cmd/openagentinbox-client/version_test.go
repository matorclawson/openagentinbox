package main

import (
	"context"
	"io"
	"os"
	"strings"
	"testing"

	"runtime"
)

func TestVersionCommands(t *testing.T) {
	for _, arg := range []string{"--version", "version"} {
		t.Run(arg, func(t *testing.T) {
			r, w, err := os.Pipe()
			if err != nil {
				t.Fatal(err)
			}
			old := os.Stdout
			os.Stdout = w
			err = run(context.Background(), []string{arg})
			os.Stdout = old
			w.Close()
			out, readErr := io.ReadAll(r)
			r.Close()
			if err != nil || readErr != nil {
				t.Fatalf("run: %v; read: %v", err, readErr)
			}
			version, commit := os.Getenv("TEST_BUILD_VERSION"), os.Getenv("TEST_BUILD_COMMIT")
			if version == "" || commit == "" {
				version, commit = "dev", "unknown"
			}
			want := "openagentinbox-client " + version + " (" + commit + ", " + runtime.GOOS + "/" + runtime.GOARCH + ")"
			if got := strings.TrimSpace(string(out)); got != want {
				t.Fatalf("got %q, want %q", got, want)
			}
		})
	}
}
