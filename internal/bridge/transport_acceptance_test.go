package bridge

import (
	"context"
	"strings"
	"testing"
	"time"
)

// The child continues writing well beyond each retained limit and exits cleanly.
// A short write from the bounded buffer must not interrupt pipe draining.
func TestTransportDrainsOverflow(t *testing.T) {
	cases := []struct {
		name      string
		command   string
		wantError string
	}{
		{"stdout", `i=0; while [ "$i" -lt 10000 ]; do printf '0123456789012345678901234567890123456789'; i=$((i+1)); done`, "transport printed more than"},
		{"stderr", `i=0; while [ "$i" -lt 10000 ]; do printf '0123456789012345678901234567890123456789' >&2; i=$((i+1)); done; printf '{}'`, ""},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			out, err := run(context.Background(), []string{"/bin/sh", "-c", tc.command}, t.TempDir(), nil, 5*time.Second)
			if tc.wantError != "" {
				if err == nil || !strings.Contains(err.Error(), tc.wantError) {
					t.Fatalf("got output %q, error %v", out, err)
				}
			} else if err != nil || string(out) != "{}" {
				t.Fatalf("got output %q, error %v", out, err)
			}
		})
	}
}
