package console

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/rodriveracom/openagentinbox/internal/structured"
)

func designWithBody(body string) string {
	return `{"kind":"design","schema_version":1,"record_ref":"d1","repo":"a/b","path":"p.md","body":"` + body + `","design_status":"DRAFT"}`
}

// routedSend posts through the real mux, so the transport's own request cap applies as it does in the daemon.
func (f *structuredFixture) routedSend(fields string) int {
	f.t.Helper()
	m := http.NewServeMux()
	f.s.routes(m)
	r := httptest.NewRequest("POST", "/api/agent/send", strings.NewReader(fields))
	r.Header.Set("Authorization", "Bearer "+f.secret)
	r.Header.Set("Content-Type", "application/json")
	w := httptest.NewRecorder()
	m.ServeHTTP(w, r)
	return w.Code
}

// The size limits at their edges, on HTTP (direct and through the mux) and MCP: the body at 48000 characters and one
// over, the canonical sender view at exactly 200000 bytes and one over, and a raw request over the transports' cap.
// A refusal changes nothing; an acceptance stores one message.
func TestStructuredSizeBoundariesOnBothTransports(t *testing.T) {
	// the canonical view is exactly MaxViewBytes: U+0001 is one character and six canonical bytes
	probe, err := structured.Parse([]byte(designWithBody("a")))
	if err != nil {
		t.Fatal(err)
	}
	room := structured.MaxViewBytes - len(probe.Canonical) + 1 // the probe carries one "a"
	exact := strings.Repeat(`\u0001`, room/6) + strings.Repeat("a", room%6)

	cases := []struct {
		name, body string
		want       bool
	}{
		{"48000 characters", strings.Repeat("a", structured.MaxBodyRunes), true},
		{"48001 characters", strings.Repeat("a", structured.MaxBodyRunes+1), false},
		{"canonical view 200000 bytes", exact, true},
		{"canonical view 200001 bytes", exact + "a", false},
		{"raw request over the cap", strings.Repeat(`\u0061`, 40000), false}, // 240000 raw bytes of body plus the frame
	}
	for _, c := range cases {
		for _, transport := range []string{"http", "mcp", "mux"} {
			f := newStructuredFixture(t)
			before := f.state()
			fields := req(designWithBody(c.body), uuid.NewString())
			var ok bool
			switch transport {
			case "http":
				ok = f.http(fields).ok
			case "mcp":
				ok = f.mcp(fields).ok
			case "mux":
				ok = f.routedSend(fields) == 200
			}
			after := f.state()
			if ok != c.want {
				t.Errorf("%s over %s: accepted %v, want %v", c.name, transport, ok, c.want)
			}
			switch {
			case c.want && (after[0] != before[0]+1 || after[4] != before[4]+1):
				t.Errorf("%s over %s: stored %v -> %v", c.name, transport, before, after)
			case !c.want && after != before:
				t.Errorf("%s over %s: a refusal changed the store %v -> %v", c.name, transport, before, after)
			}
		}
	}
}
