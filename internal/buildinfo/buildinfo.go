// Package buildinfo describes the identity embedded in a release binary.
package buildinfo

import (
	"fmt"
	"runtime"
)

// Version and Commit are set by the release build; unstamped builds identify themselves as such.
var Version = "dev"
var Commit = "unknown"

func String(app string) string {
	return fmt.Sprintf("%s %s (%s, %s/%s)", app, Version, Commit, runtime.GOOS, runtime.GOARCH)
}
