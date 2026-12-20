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
		{"48000 characters", strings.Repeat("a", 48000), true},
		{"48001 characters", strings.Repeat("a", 48001), false},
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

// exactRequest returns a request body of exactly total bytes for the transport. wrap puts the send fields in the
// transport's envelope; the padding is escaped U+0061 (six request bytes, one canonical byte) and plain letters, so the
// canonical view stays far below the other limits.
func exactRequest(t *testing.T, total int, wrap func(fields string) string) string {
	t.Helper()
	key := uuid.NewString()
	build := func(body string) string { return wrap(req(designWithBody(body), key)) }
	room := total - len(build(""))
	if room < 1 {
		t.Fatalf("no room: %d", room)
	}
	body := strings.Repeat(`\u0061`, room/6) + strings.Repeat("a", room%6)
	out := build(body)
	if len(out) != total {
		t.Fatalf("built %d bytes, want %d", len(out), total)
	}
	if k := room/6 + room%6; k > structured.MaxBodyRunes {
		t.Fatalf("the body would be %d characters", k)
	}
	return out
}

func (f *structuredFixture) mcpRawStatus(body string) (int, string) {
	f.t.Helper()
	r := httptest.NewRequest("POST", "/mcp", strings.NewReader(body))
	r.Header.Set("Authorization", "Bearer "+f.secret)
	r.Header.Set("Content-Type", "application/json")
	w := httptest.NewRecorder()
	f.s.mcp(w, r)
	return w.Code, w.Body.String()
}

// Four-byte characters count as one character each: 48000 of them are 192000 bytes of body, at the byte limit, and 48001
// are over the character limit. And the transports' cap counts request bytes exactly: 240000 are read, 240001 are not,
// with the canonical view and every other limit satisfied.
func TestStructuredFourByteBodyAndExactTransportBytes(t *testing.T) {
	smile := "\U0001F600"
	for _, c := range []struct {
		name  string
		runes int
		want  bool
	}{{"48000 four-byte characters", 48000, true}, {"48001 four-byte characters", 48001, false}} {
		for _, transport := range []string{"http", "mcp", "mux"} {
			f := newStructuredFixture(t)
			before := f.state()
			fields := req(designWithBody(strings.Repeat(smile, c.runes)), uuid.NewString())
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
			if ok != c.want || (c.want && after[0] != before[0]+1) || (!c.want && after != before) {
				t.Errorf("%s over %s: accepted %v, want %v (%v -> %v)", c.name, transport, ok, c.want, before, after)
			}
		}
	}
	rpc := func(fields string) string {
		return `{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"send","arguments":` + fields + `}}`
	}
	for _, c := range []struct {
		total int
		want  bool
	}{{structured.MaxRequestBytes, true}, {structured.MaxRequestBytes + 1, false}} {
		f := newStructuredFixture(t)
		before := f.state()
		code := f.routedSend(exactRequest(t, c.total, func(s string) string { return s }))
		if (code == 200) != c.want {
			t.Errorf("%d request bytes through the mux: status %d, want accepted %v", c.total, code, c.want)
		}
		if after := f.state(); (c.want && after[0] != before[0]+1) || (!c.want && after != before) {
			t.Errorf("%d request bytes through the mux: %v -> %v", c.total, before, after)
		}
		f = newStructuredFixture(t)
		before = f.state()
		status, body := f.mcpRawStatus(exactRequest(t, c.total, rpc))
		sent := status == 200 && strings.Contains(body, `"result"`) && !strings.Contains(body, `"isError":true`)
		if sent != c.want {
			t.Errorf("%d request bytes over MCP: status %d, accepted %v, want %v: %.200s", c.total, status, sent, c.want, body)
		}
		if after := f.state(); (c.want && after[0] != before[0]+1) || (!c.want && after != before) {
			t.Errorf("%d request bytes over MCP: %v -> %v", c.total, before, after)
		}
	}
}
