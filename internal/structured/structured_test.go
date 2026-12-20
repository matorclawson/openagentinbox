package structured

import (
	"errors"
	"strings"
	"testing"
)

const goodSOW = `{"kind":"sow","schema_version":1,"record_ref":"openagentinbox-sow-03#174","repo":"rodriveracom/org-rodriveracom","path":"projects/openagentinbox/x.md","body":"hello","sow_id":"openagentinbox-sow-03","revision":174,"status":"OPEN"}`

func refused(t *testing.T, name, in string) {
	t.Helper()
	if _, err := Parse([]byte(in)); !errors.Is(err, ErrInvalid) {
		t.Errorf("%s: want invalid_message, got %v", name, err)
	}
}

func TestParseAccepts(t *testing.T) {
	r, err := Parse([]byte(goodSOW))
	if err != nil {
		t.Fatal(err)
	}
	if r.Kind != "sow" || r.RecordRef != "openagentinbox-sow-03#174" {
		t.Fatalf("got %+v", r)
	}
}

func TestSowRecordRefMustBeSowIDAndRevision(t *testing.T) {
	refused(t, "wrong revision in the reference", strings.Replace(goodSOW, `"revision":174`, `"revision":175`, 1))
	refused(t, "wrong sow id in the reference", strings.Replace(goodSOW, `"sow_id":"openagentinbox-sow-03"`, `"sow_id":"openagentinbox-sow-04"`, 1))
	r, err := Parse([]byte(goodSOW))
	if err != nil || r.SowID != "openagentinbox-sow-03" || r.Revision != 174 || r.Body != "hello" {
		t.Fatalf("%+v %v", r, err)
	}
}

func TestCanonicalIgnoresOrderAndSpace(t *testing.T) {
	a, _ := Parse([]byte(goodSOW))
	b, err := Parse([]byte(`{ "status":"OPEN", "revision":174, "sow_id":"openagentinbox-sow-03", "body":"hello", "path":"projects/openagentinbox/x.md",
	"repo":"rodriveracom/org-rodriveracom", "record_ref":"openagentinbox-sow-03#174", "schema_version":1, "kind":"sow" }`))
	if err != nil {
		t.Fatal(err)
	}
	if string(a.Canonical) != string(b.Canonical) {
		t.Fatalf("canonical forms differ:\n%s\n%s", a.Canonical, b.Canonical)
	}
	if !strings.HasPrefix(string(a.Canonical), `{"body":"hello","kind":"sow",`) {
		t.Fatalf("keys not sorted: %s", a.Canonical)
	}
}

func TestDigestBindsRecipientAndEveryField(t *testing.T) {
	a, _ := Parse([]byte(goodSOW))
	b, _ := Parse([]byte(strings.Replace(goodSOW, `"hello"`, `"hellp"`, 1)))
	d1, _ := Digest(a, "ledger-export")
	d2, _ := Digest(a, "ledger-export")
	d3, _ := Digest(a, "someone-else")
	d4, _ := Digest(b, "ledger-export")
	if d1 != d2 || d1 == d3 || d1 == d4 || len(d1) != 64 {
		t.Fatalf("digests: %s %s %s %s", d1, d2, d3, d4)
	}
}

func TestRefusals(t *testing.T) {
	for name, in := range map[string]string{
		"duplicate member":     strings.Replace(goodSOW, `"revision":174`, `"revision":174,"revision":175`, 1),
		"duplicate nested":     `{"kind":"status","schema_version":1,"record_ref":"s1","repo":"a/b","path":"p","body":"x","state":"IDLE","answers":{"author_seat":"a","author_seat":"b","record_ref":"r","request_digest":"` + strings.Repeat("a", 64) + `"}}`,
		"unknown kind":         strings.Replace(goodSOW, `"sow"`, `"memo"`, 1),
		"no kind":              `{"body":"x"}`,
		"unknown field":        strings.Replace(goodSOW, `"revision":174`, `"revision":174,"author_seat":"a"`, 1),
		"missing field":        strings.Replace(goodSOW, `"sow_id":"openagentinbox-sow-03",`, ``, 1),
		"schema version":       strings.Replace(goodSOW, `"schema_version":1`, `"schema_version":2`, 1),
		"revision zero":        strings.Replace(goodSOW, `"revision":174`, `"revision":0`, 1),
		"revision fraction":    strings.Replace(goodSOW, `"revision":174`, `"revision":174.5`, 1),
		"revision exponent":    strings.Replace(goodSOW, `"revision":174`, `"revision":1.74e2`, 1),
		"revision string":      strings.Replace(goodSOW, `"revision":174`, `"revision":"174"`, 1),
		"bad status":           strings.Replace(goodSOW, `"OPEN"`, `"DONE"`, 1),
		"upper case ref":       strings.Replace(goodSOW, `"record_ref":"openagentinbox-sow-03#174"`, `"record_ref":"Bad"`, 1),
		"path traversal":       strings.Replace(goodSOW, `projects/openagentinbox/x.md`, `projects/../x.md`, 1),
		"absolute path":        strings.Replace(goodSOW, `projects/openagentinbox/x.md`, `/etc/x`, 1),
		"backslash path":       strings.Replace(goodSOW, `projects/openagentinbox/x.md`, `a\\b`, 1),
		"empty body":           strings.Replace(goodSOW, `"body":"hello"`, `"body":""`, 1),
		"repo form":            strings.Replace(goodSOW, `rodriveracom/org-rodriveracom`, `nope`, 1),
		"trailing data":        goodSOW + ` {}`,
		"not an object":        `[]`,
		"not json":             `{"kind":`,
		"too many open prs":    `{"kind":"status","schema_version":1,"record_ref":"s1","repo":"a/b","path":"p","body":"x","state":"IDLE","open_prs":[` + strings.TrimSuffix(strings.Repeat("1,", 65), ",") + `]}`,
		"answers extra":        `{"kind":"status","schema_version":1,"record_ref":"s1","repo":"a/b","path":"p","body":"x","state":"IDLE","answers":{"author_seat":"a","record_ref":"r","request_digest":"` + strings.Repeat("a", 64) + `","x":1}}`,
		"answers short digest": `{"kind":"status","schema_version":1,"record_ref":"s1","repo":"a/b","path":"p","body":"x","state":"IDLE","answers":{"author_seat":"a","record_ref":"r","request_digest":"abc"}}`,
		"invalid utf8":         "{\"kind\":\"design\",\"body\":\"\xff\"}",
	} {
		refused(t, name, in)
	}
}

func design(body string) string {
	return `{"kind":"design","schema_version":1,"record_ref":"d1","repo":"a/b","path":"p.md","body":"` + body + `","design_status":"DRAFT"}`
}

func TestByteAndCharacterLimits(t *testing.T) {
	if _, err := Parse([]byte(design(strings.Repeat("a", MaxBodyRunes)))); err != nil {
		t.Errorf("48000 ASCII characters: %v", err)
	}
	refused(t, "48001 characters", design(strings.Repeat("a", MaxBodyRunes+1)))
	if _, err := Parse([]byte(design(strings.Repeat("\U0001F600", MaxBodyRunes)))); err != nil {
		t.Errorf("48000 four-byte characters (192000 bytes): %v", err)
	}
	refused(t, "request over the transport cap", design(strings.Repeat("a", 48000))+strings.Repeat(" ", MaxRequestBytes))
}

// The view limit counts the canonical form, not the raw request: escapes make a raw request longer than its canonical
// form, so a valid message can pass 200000 raw bytes.
func TestViewLimitCountsCanonicalNotRaw(t *testing.T) {
	raw := design(strings.Repeat(`\u0061`, 36000)) // 216000 raw bytes, 36000 characters
	if len(raw) <= MaxViewBytes || len(raw) > MaxRequestBytes {
		t.Fatalf("fixture is %d bytes", len(raw))
	}
	r, err := Parse([]byte(raw))
	if err != nil {
		t.Fatalf("escaped body with a small canonical form: %v", err)
	}
	if len(r.Canonical) >= MaxViewBytes {
		t.Fatalf("canonical is %d", len(r.Canonical))
	}
	if err := checkViewSize(make([]byte, MaxViewBytes)); err != nil {
		t.Errorf("exactly 200000: %v", err)
	}
	if err := checkViewSize(make([]byte, MaxViewBytes+1)); !errors.Is(err, ErrInvalid) {
		t.Errorf("200001: %v", err)
	}
}

// Each U+0001 is one character and one byte of body, so the body limits pass, but it canonicalizes to six bytes. That
// reaches the view limit exactly without padding the raw request past the transports' cap.
func TestCanonicalViewBoundaryExactly200000(t *testing.T) {
	x, err := Parse([]byte(design("x")))
	if err != nil {
		t.Fatal(err)
	}
	target := MaxViewBytes - (len(x.Canonical) - 1) // canonical bytes the body must take
	body := strings.Repeat(`\u0001`, target/6) + strings.Repeat("a", target%6)
	raw := design(body)
	if len(raw) > MaxRequestBytes {
		t.Fatalf("fixture is %d raw bytes, over the transport cap", len(raw))
	}
	r, err := Parse([]byte(raw))
	if err != nil {
		t.Fatalf("canonical form of exactly %d bytes: %v", MaxViewBytes, err)
	}
	if len(r.Canonical) != MaxViewBytes {
		t.Fatalf("canonical form is %d bytes, want %d", len(r.Canonical), MaxViewBytes)
	}
	refused(t, "canonical form of 200001 bytes", design(body+"a"))
}

func TestSurrogates(t *testing.T) {
	for name, body := range map[string]string{
		"lone high":               `a\ud800b`,
		"lone low":                `a\udc00b`,
		"high then non-surrogate": `\ud83d\u0041`,
		"high then high":          `\ud83d\ud83d`,
		"low then high":           `\ude00\ud83d`,
		"high at the end":         `x\ud83d`,
		"uppercase hex lone high": `\uD800`,
	} {
		refused(t, name, design(body))
	}
	r, err := Parse([]byte(design(`\ud83d\ude00`)))
	if err != nil {
		t.Fatalf("valid pair: %v", err)
	}
	if !strings.Contains(string(r.Canonical), "\U0001F600") {
		t.Errorf("pair not canonicalized to the character: %s", r.Canonical)
	}
	if _, err := Parse([]byte(design("\uFFFD"))); err != nil {
		t.Errorf("literal U+FFFD: %v", err)
	}
	if _, err := Parse([]byte(design(`\\ud800`))); err != nil {
		t.Errorf("escaped backslash then text ud800 is only text: %v", err)
	}
	if _, err := Parse([]byte(design(`\ud83d\ude00\ud83d\ude00`))); err != nil {
		t.Errorf("two pairs: %v", err)
	}
}

func TestCanonicalEscapesAndOrder(t *testing.T) {
	r, err := Parse([]byte(design(`a\u0001\n\"<>&\u2028`)))
	if err != nil {
		t.Fatal(err)
	}
	want := `"body":"a\u0001\n\"<>&` + "\u2028" + `"`
	if !strings.Contains(string(r.Canonical), want) {
		t.Fatalf("canonical escapes: %s", r.Canonical)
	}
}

func TestReceiptAndReviewFinal(t *testing.T) {
	h := strings.Repeat("a", 40)
	d := strings.Repeat("b", 64)
	rec := `{"kind":"receipt","schema_version":1,"record_ref":"r1","repo":"a/b","path":"p","body":"x","schema":"zeocouncil.gate-receipt/v1","repo_id":1468017427,"pr":111,"head":"` + h + `","tree":"` + h + `","base_sha":"` + h + `","result":"PASS","host":"h","finished_at":"2026-12-20T03:00:00Z","logs":[{"name":"n","sha256":"` + d + `"}]}`
	if _, err := Parse([]byte(rec)); err != nil {
		t.Fatalf("receipt: %v", err)
	}
	refused(t, "receipt FAIL", strings.Replace(rec, `"PASS"`, `"FAIL"`, 1))
	refused(t, "receipt log extra", strings.Replace(rec, `"name":"n"`, `"name":"n","x":1`, 1))
	rf := `{"kind":"review-final","schema_version":1,"record_ref":"v1","repo":"a/b","path":"p","body":"x","pr":111,"head":"` + h + `","tree":"` + h + `","verdict":"APPROVE","high":0,"medium":0,"low":0,"reviewer_seat":"openagentinbox-sparring","vendor":"cx","receipt_sha256":"` + d + `"}`
	if _, err := Parse([]byte(rf)); err != nil {
		t.Fatalf("review-final: %v", err)
	}
	refused(t, "negative count", strings.Replace(rf, `"high":0`, `"high":-1`, 1))
}
