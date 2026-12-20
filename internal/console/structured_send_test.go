package console

import (
	"context"
	"encoding/json"
	"net/http/httptest"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

// structuredFixture is a server with one sender, driven through the two entry points that share send: the HTTP route
// and the MCP tool.
type structuredFixture struct {
	t      *testing.T
	s      *server
	secret string
}

func newStructuredFixture(t *testing.T) *structuredFixture {
	t.Helper()
	st, err := deliverystore.Open(filepath.Join(t.TempDir(), "mail.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { st.Close() })
	s := &server{store: st, db: st.Writer(), operator: "operator"}
	check := func(err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
	}
	_, err = s.db.Exec(schema + liveSchema + pairSchema + addressSchema + onboardingSchema + trackingSchema + emailSchema + structuredSchema)
	check(err)
	check(st.UpgradeConsole(context.Background()))
	check(initThreads(s.db))
	check(initMailSearch(s.db))
	secret := token()
	_, err = s.db.Exec("INSERT INTO agents VALUES('writer',?),('ledger-export',?)", hash(secret), hash(token()))
	check(err)
	return &structuredFixture{t: t, s: s, secret: secret}
}

// state is everything a refused send must leave untouched.
func (f *structuredFixture) state() [5]int {
	f.t.Helper()
	var n [5]int
	err := f.s.db.QueryRow("SELECT (SELECT count(*) FROM messages),(SELECT count(*) FROM deliveries),(SELECT count(*) FROM operations),(SELECT count(*) FROM mail_receipts),(SELECT count(*) FROM structured_messages)").Scan(&n[0], &n[1], &n[2], &n[3], &n[4])
	if err != nil {
		f.t.Fatal(err)
	}
	return n
}

// outcome is what the two transports must agree on: the status class of the answer, and whether it succeeded.
type outcome struct {
	ok   bool
	code int
	text string // the MCP tool's error text, which names the refusal; empty on HTTP and on success
}

func (f *structuredFixture) http(fields string) outcome {
	f.t.Helper()
	r := httptest.NewRequest("POST", "/api/agent/send", strings.NewReader(fields))
	r.Header.Set("Authorization", "Bearer "+f.secret)
	r.Header.Set("Content-Type", "application/json")
	_, err := f.s.send(httptest.NewRecorder(), r)
	if err == nil {
		return outcome{ok: true}
	}
	if fl, ok := err.(failure); ok {
		return outcome{code: fl.code}
	}
	f.t.Fatalf("unexpected error %v", err)
	return outcome{}
}

func (f *structuredFixture) mcpCall(method string, params any) map[string]any {
	f.t.Helper()
	body, err := json.Marshal(map[string]any{"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
	if err != nil {
		f.t.Fatalf("cannot build the request: %v", err)
	}
	r := httptest.NewRequest("POST", "/mcp", strings.NewReader(string(body)))
	r.Header.Set("Authorization", "Bearer "+f.secret)
	r.Header.Set("Content-Type", "application/json")
	w := httptest.NewRecorder()
	f.s.mcp(w, r)
	var out map[string]any
	if err := json.Unmarshal(w.Body.Bytes(), &out); err != nil {
		// The transport refused the request before dispatching it (for example a duplicate member name at any depth,
		// which mcprpc.Decode already forbids): a plain-text 400 and nothing stored.
		if w.Code == 400 || w.Code == 413 {
			return nil
		}
		f.t.Fatalf("MCP answer %q (status %d): %v", w.Body.String(), w.Code, err)
	}
	return out
}

// mcp sends through the MCP tool and returns the outcome with the tool's error text kept in text. Callers that compare
// transports use mcpOutcome, which drops the text.
func (f *structuredFixture) mcp(fields string) outcome {
	o := f.mcpText(fields)
	return o
}

func (f *structuredFixture) mcpText(fields string) outcome {
	f.t.Helper()
	var args json.RawMessage = json.RawMessage(fields)
	out := f.mcpCall("tools/call", map[string]any{"name": "send", "arguments": args})
	res, _ := out["result"].(map[string]any)
	if out == nil || res == nil {
		// A request the tool decoder refuses comes back as a JSON-RPC error.
		return outcome{code: 400}
	}
	if bad, _ := res["isError"].(bool); bad {
		text := ""
		if c, ok := res["content"].([]any); ok && len(c) > 0 {
			text, _ = c[0].(map[string]any)["text"].(string)
		}
		code := 400
		for _, c := range []struct {
			text string
			code int
		}{{"record_conflict", 409}, {"stale_revision", 409}} {
			if strings.Contains(text, c.text) {
				code = c.code
			}
		}
		return outcome{code: code, text: text}
	}
	return outcome{ok: true}
}

const goodView = `{"kind":"design","schema_version":1,"record_ref":"d1","repo":"a/b","path":"p.md","body":"hello","design_status":"DRAFT"}`

func (f *structuredFixture) both(fields string, want outcome) {
	f.t.Helper()
	before := f.state()
	h, m := f.http(fields), f.mcp(fields)
	m.text = "" // the transports agree on the outcome; the MCP text is asserted where a case needs the reason
	if h != want || m != want {
		f.t.Errorf("%s: http %+v, mcp %+v, want %+v", fields, h, m, want)
	}
	if want.ok {
		return
	}
	if after := f.state(); after != before {
		f.t.Errorf("%s: a refused send changed the store: %v -> %v", fields, before, after)
	}
}

func TestStructuredSendShapeOnBothTransports(t *testing.T) {
	f := newStructuredFixture(t)
	k := func() string { return `"key":"` + uuid.NewString() + `"` }
	head := `"to":"ledger-export","subject":"S",`
	invalid := outcome{code: 400}

	// A valid structured send of a kind that needs no grant is accepted on both transports.
	f.both(`{`+head+k()+`,"structured":`+goodView+`}`, outcome{ok: true})
	// Exactly one of body and structured, and no intent with structured.
	f.both(`{`+head+k()+`,"body":"x","structured":`+goodView+`}`, invalid)
	f.both(`{`+head+k()+`,"intent":"request","structured":`+goodView+`}`, invalid)
	f.both(`{`+head+k()+`,"structured":null}`, invalid)
	// Presence, not value: an empty or null body or intent is still a member, in any spelling the HTTP decoder accepts.
	f.both(`{`+head+k()+`,"body":"","structured":`+goodView+`}`, invalid)
	f.both(`{`+head+k()+`,"body":null,"structured":`+goodView+`}`, invalid)
	f.both(`{`+head+k()+`,"intent":"","structured":`+goodView+`}`, invalid)
	f.both(`{`+head+k()+`,"intent":null,"structured":`+goodView+`}`, invalid)
	f.both(`{`+head+k()+`,"replyTo":"`+uuid.NewString()+`","structured":`+goodView+`}`, invalid)
	// An empty replyTo says nothing and is allowed, as in a legacy send.
	f.both(`{`+head+k()+`,"replyTo":"","structured":`+goodView+`}`, outcome{ok: true})
	f.both(`{`+head+k()+`,"structured":{}}`, invalid)
	f.both(`{`+head+k()+`,"structured":[]}`, invalid)
	f.both(`{`+head+k()+`,"structured":"`+strings.ReplaceAll(goodView, `"`, `\"`)+`"}`, invalid)
	// What the validator refuses is refused the same way on both.
	f.both(`{`+head+k()+`,"structured":`+strings.Replace(goodView, `"kind":"design"`, `"kind":"memo"`, 1)+`}`, invalid)
	f.both(`{`+head+k()+`,"structured":`+strings.Replace(goodView, `"schema_version":1`, `"schema_version":2`, 1)+`}`, invalid)
	f.both(`{`+head+k()+`,"structured":`+strings.Replace(goodView, `"body":"hello"`, `"body":"hello","body":"again"`, 1)+`}`, invalid)
	f.both(`{`+head+k()+`,"structured":`+strings.Replace(goodView, `"body":"hello"`, `"body":"\ud800"`, 1)+`}`, invalid)
	f.both(`{`+head+k()+`,"structured":`+strings.Replace(goodView, `"design_status":"DRAFT"`, `"design_status":"DRAFT","author_seat":"writer"`, 1)+`}`, invalid)
}

// HTTP matches member names without regard to case; MCP does not, and refuses the odd spelling before the handler.
func TestStructuredSendPresenceIsCaseInsensitiveOnHTTP(t *testing.T) {
	f := newStructuredFixture(t)
	for _, spelling := range []string{`"BODY":""`, `"Body":null`, `"INTENT":""`, `"Intent":null`} {
		before := f.state()
		got := f.http(`{"to":"ledger-export","subject":"S","key":"` + uuid.NewString() + `",` + spelling + `,"structured":` + goodView + `}`)
		if got != (outcome{code: 400}) {
			t.Errorf("%s: %+v", spelling, got)
		}
		if f.state() != before {
			t.Errorf("%s: store changed", spelling)
		}
	}
}

func TestLegacySendIsUnchangedAndJSONBodyStaysANote(t *testing.T) {
	f := newStructuredFixture(t)
	for _, body := range []string{"hello", strings.ReplaceAll(goodView, `"`, `\"`)} {
		got := f.http(`{"to":"ledger-export","subject":"S","body":"` + body + `","key":"` + uuid.NewString() + `"}`)
		if !got.ok {
			t.Errorf("legacy send of %q: %+v", body, got)
		}
		got = f.mcp(`{"to":"ledger-export","subject":"S","body":"` + body + `","key":"` + uuid.NewString() + `"}`)
		if !got.ok {
			t.Errorf("legacy MCP send of %q: %+v", body, got)
		}
	}
	// With neither body nor structured the existing field check refuses it.
	f.both(`{"to":"ledger-export","subject":"S","key":"`+uuid.NewString()+`"}`, outcome{code: 400})
}

func TestMCPAdvertisesBodyOrStructured(t *testing.T) {
	f := newStructuredFixture(t)
	out := f.mcpCall("tools/list", map[string]any{})
	tools := out["result"].(map[string]any)["tools"].([]any)
	var send map[string]any
	for _, tl := range tools {
		if m := tl.(map[string]any); m["name"] == "send" {
			send = m["inputSchema"].(map[string]any)
		}
	}
	if send == nil {
		t.Fatal("no send tool")
	}
	if got, want := send["required"], []any{"to", "subject", "key"}; !reflect.DeepEqual(got, want) {
		t.Errorf("required = %v, want %v", got, want)
	}
	want := []any{map[string]any{"required": []any{"body"}}, map[string]any{"required": []any{"structured"}}}
	if got := send["oneOf"]; !reflect.DeepEqual(got, want) {
		t.Errorf("oneOf = %v, want %v", got, want)
	}
	props := send["properties"].(map[string]any)
	if _, ok := props["structured"]; !ok {
		t.Error("structured is not an advertised property")
	}
}
