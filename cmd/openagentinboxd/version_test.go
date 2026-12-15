package main

import (
	"io"
	"os"
	"runtime"
	"strings"
	"testing"
)

func TestVersionCommands(t *testing.T) {
	for _, arg := range []string{"--version", "version"} {
		t.Run(arg, func(t *testing.T) {
			r, w, err := os.Pipe()
			if err != nil {
				t.Fatal(err)
			}
			oldArgs, oldStdout := os.Args, os.Stdout
			os.Args, os.Stdout = []string{"openagentinboxd", arg}, w
			main()
			os.Args, os.Stdout = oldArgs, oldStdout
			w.Close()
			out, err := io.ReadAll(r)
			r.Close()
			if err != nil {
				t.Fatal(err)
			}
			version, commit := os.Getenv("TEST_BUILD_VERSION"), os.Getenv("TEST_BUILD_COMMIT")
			if version == "" || commit == "" {
				version, commit = "dev", "unknown"
			}
			want := "openagentinboxd " + version + " (" + commit + ", " + runtime.GOOS + "/" + runtime.GOARCH + ")"
			if got := strings.TrimSpace(string(out)); got != want {
				t.Fatalf("got %q, want %q", got, want)
			}
		})
	}
}
