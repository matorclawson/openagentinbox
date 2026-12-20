// Package structured checks the sender view of a structured message and computes its canonical form and digest.
//
// It implements the rules of docs/design/structured-messages.md and the schema
// contracts/v1/proposed/messages/oai-message-v1.schema.json. It is pure: it reads bytes and answers, and knows nothing of
// transports, grants, recipients or the store. Those checks belong to the send path.
package structured

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"unicode/utf16"
	"unicode/utf8"
)

// Limits, counted on the parsed value and not on transport framing (see "Bytes, not characters" in the design).
const (
	MaxBodyRunes = 48000
	MaxBodyBytes = 192000
	MaxViewBytes = 200000
	// MaxRequestBytes is the transport's own cap on a request body (internal/console/server.go and mcp.go). It is
	// repeated here only as a defence: the transports refuse such a request before it reaches Parse.
	MaxRequestBytes = 240000
)

// ErrInvalid is wrapped by every refusal; the send path answers it with the closed code invalid_message.
var ErrInvalid = errors.New("invalid_message")

func bad(format string, a ...any) error {
	return fmt.Errorf("%w: %s", ErrInvalid, fmt.Sprintf(format, a...))
}

// Record is a checked sender view.
type Record struct {
	Kind      string
	RecordRef string
	// Canonical is the RFC 8785 form of the sender view.
	Canonical []byte
	// Body is the human text, the sender view's body member after decoding.
	Body string
	// SowID and Revision are set for a sow.
	SowID    string
	Revision int64
	// ReviewerSeat and DecidedBy are the sender's claims in a review-final and a ruling.
	ReviewerSeat, DecidedBy string
	// Repo and Path are the target the sender names; the daemon only compares them with a delegation, the sync service
	// decides where a record is stored.
	Repo, Path string
	// Host is a receipt's claimed host.
	Host string
	// Answers is set for the acknowledgement, a status with an answers member.
	Answers *Answers
}

// Answers names the record an acknowledgement answers.
type Answers struct{ AuthorSeat, RecordRef, RequestDigest string }

type kind int

const (
	str kind = iota
	integer
	array
	object
)

type field struct {
	kind     kind
	required bool
	max      int // string: characters; array: items; integer: largest value
	min      int // integer: smallest value
	re       *regexp.Regexp
	enum     []string
	konst    string
	item     *field
	fields   map[string]field // object
}

var (
	seatRE   = regexp.MustCompile(`^[a-z0-9][a-z0-9-]{0,63}$`)
	refRE    = regexp.MustCompile(`^[a-z0-9][a-z0-9._:/#-]{0,127}$`)
	repoRE   = regexp.MustCompile(`^[a-z0-9-]+/[A-Za-z0-9._-]+$`)
	sowIDRE  = regexp.MustCompile(`^[a-z0-9][a-z0-9._-]{0,95}$`)
	hex40RE  = regexp.MustCompile(`^[0-9a-f]{40}$`)
	hex64RE  = regexp.MustCompile(`^[0-9a-f]{64}$`)
	timeRE   = regexp.MustCompile(`^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$`)
	refField = field{kind: str, required: true, max: 128, re: refRE}
)

func s(max int, re *regexp.Regexp) field { return field{kind: str, required: true, max: max, re: re} }
func opt(f field) field                  { f.required = false; return f }
func enum(v ...string) field             { return field{kind: str, required: true, enum: v} }
func konst(v string) field               { return field{kind: str, required: true, konst: v} }
func num(min, max int) field             { return field{kind: integer, required: true, min: min, max: max} }
func arr(max int, item field) field      { return field{kind: array, required: true, max: max, item: &item} }
func obj(f map[string]field) field       { return field{kind: object, required: true, fields: f} }

// common holds the fields every kind carries; the kinds add to it.
func common(k string, extra map[string]field) map[string]field {
	m := map[string]field{
		"kind":           konst(k),
		"schema_version": num(1, 1),
		"record_ref":     refField,
		"repo":           s(140, repoRE),
		"path":           s(512, nil),
		"body":           s(MaxBodyRunes, nil),
	}
	for n, f := range extra {
		m[n] = f
	}
	return m
}

var kinds = map[string]map[string]field{
	"sow": common("sow", map[string]field{
		"sow_id": s(96, sowIDRE), "revision": num(1, 1000000), "status": enum("OPEN", "SHIPPED", "HELD", "CLOSED")}),
	"ruling": common("ruling", map[string]field{
		"decided_by": s(64, seatRE), "supersedes": opt(arr(32, s(128, nil)))}),
	"design": common("design", map[string]field{
		"design_status": enum("DRAFT", "PROPOSED", "APPROVED", "REJECTED")}),
	"review-final": common("review-final", map[string]field{
		"pr": num(1, 1000000), "head": s(40, hex40RE), "tree": s(40, hex40RE),
		"verdict": enum("APPROVE", "CHANGES", "REFUSE"), "high": num(0, 1000000), "medium": num(0, 1000000),
		"low": num(0, 1000000), "reviewer_seat": s(64, seatRE), "vendor": s(64, nil), "receipt_sha256": s(64, hex64RE)}),
	"status": common("status", map[string]field{
		"state": enum("ACTIVE", "IDLE", "HELD", "WAITING"), "open_prs": opt(arr(64, num(1, 1000000))),
		"bottleneck": opt(s(1024, nil)),
		"answers":    opt(obj(map[string]field{"author_seat": s(64, seatRE), "record_ref": refField, "request_digest": s(64, hex64RE)}))}),
	"receipt": common("receipt", map[string]field{
		"schema": konst("zeocouncil.gate-receipt/v1"), "repo_id": num(1, 1<<31), "pr": num(1, 1000000),
		"head": s(40, hex40RE), "tree": s(40, hex40RE), "base_sha": s(40, hex40RE), "result": konst("PASS"),
		"host": s(128, nil), "finished_at": s(40, timeRE),
		"logs": arr(32, obj(map[string]field{"name": s(128, nil), "sha256": s(64, hex64RE)}))}),
}

// Parse checks raw, the sender view as received, and returns its canonical form.
func Parse(raw []byte) (*Record, error) {
	if len(raw) > MaxRequestBytes {
		return nil, bad("request over %d bytes", MaxRequestBytes)
	}
	if !utf8.Valid(raw) {
		return nil, bad("not valid UTF-8")
	}
	if err := noLoneSurrogates(raw); err != nil {
		return nil, err
	}
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	v, err := value(dec)
	if err != nil {
		return nil, err
	}
	if _, err := dec.Token(); err != io.EOF {
		return nil, bad("trailing data after the message")
	}
	top, ok := v.(map[string]any)
	if !ok {
		return nil, bad("a message is an object")
	}
	k, _ := top["kind"].(string)
	spec, known := kinds[k]
	if !known {
		return nil, bad("unknown kind")
	}
	if err := checkObject(top, spec, ""); err != nil {
		return nil, err
	}
	body := top["body"].(string)
	if len(body) > MaxBodyBytes {
		return nil, bad("body over %d bytes", MaxBodyBytes)
	}
	canon, err := canonical(top)
	if err != nil {
		return nil, err
	}
	if err := checkViewSize(canon); err != nil {
		return nil, err
	}
	rec := &Record{Kind: k, RecordRef: top["record_ref"].(string), Canonical: canon, Body: body}
	str := func(n string) string { v, _ := top[n].(string); return v }
	rec.SowID, rec.ReviewerSeat, rec.DecidedBy = str("sow_id"), str("reviewer_seat"), str("decided_by")
	rec.Repo, rec.Path, rec.Host = str("repo"), str("path"), str("host")
	if n, ok := top["revision"].(json.Number); ok {
		rec.Revision, _ = strconv.ParseInt(string(n), 10, 64)
	}
	if k == "sow" && rec.RecordRef != rec.SowID+"#"+strconv.FormatInt(rec.Revision, 10) {
		return nil, bad("record_ref of a sow must be sow_id#revision")
	}
	if a, ok := top["answers"].(map[string]any); ok {
		rec.Answers = &Answers{a["author_seat"].(string), a["record_ref"].(string), a["request_digest"].(string)}
	}
	return rec, nil
}

// Digest is the request digest: SHA-256 of the RFC 8785 form of the sender view with the resolved recipient added.
func Digest(r *Record, recipient string) (string, error) {
	var top map[string]any
	dec := json.NewDecoder(bytes.NewReader(r.Canonical))
	dec.UseNumber()
	if err := dec.Decode(&top); err != nil {
		return "", err
	}
	top["recipient"] = recipient
	c, err := canonical(top)
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256(c)
	return hex.EncodeToString(sum[:]), nil
}

func checkObject(m map[string]any, spec map[string]field, at string) error {
	for n := range m {
		if _, ok := spec[n]; !ok {
			return bad("unknown field %s%s", at, n)
		}
	}
	for n, f := range spec {
		v, present := m[n]
		if !present {
			if f.required {
				return bad("missing field %s%s", at, n)
			}
			continue
		}
		if err := check(v, f, at+n); err != nil {
			return err
		}
	}
	return nil
}

func check(v any, f field, name string) error {
	switch f.kind {
	case str:
		x, ok := v.(string)
		if !ok {
			return bad("%s is not a string", name)
		}
		if f.konst != "" && x != f.konst {
			return bad("%s must be %q", name, f.konst)
		}
		if f.enum != nil && !contains(f.enum, x) {
			return bad("%s is not an allowed value", name)
		}
		if f.max > 0 && utf8.RuneCountInString(x) > f.max {
			return bad("%s is over %d characters", name, f.max)
		}
		if f.re != nil && !f.re.MatchString(x) {
			return bad("%s has the wrong form", name)
		}
		if name == "path" {
			if x == "" || strings.HasPrefix(x, "/") || strings.ContainsAny(x, "\\\x00") || hasDotDot(x) {
				return bad("path must be relative, without .. segments, backslash or NUL")
			}
		}
		if name == "body" && x == "" {
			return bad("body is empty")
		}
	case integer:
		n, ok := v.(json.Number)
		if !ok {
			return bad("%s is not a number", name)
		}
		i, err := strconv.ParseInt(string(n), 10, 64)
		if err != nil || i < int64(f.min) || i > int64(f.max) {
			return bad("%s is not a whole number from %d to %d", name, f.min, f.max)
		}
	case array:
		a, ok := v.([]any)
		if !ok {
			return bad("%s is not an array", name)
		}
		if len(a) > f.max {
			return bad("%s has more than %d items", name, f.max)
		}
		for i, e := range a {
			if err := check(e, *f.item, name+"["+strconv.Itoa(i)+"]"); err != nil {
				return err
			}
		}
	case object:
		m, ok := v.(map[string]any)
		if !ok {
			return bad("%s is not an object", name)
		}
		return checkObject(m, f.fields, name+".")
	}
	return nil
}

func contains(l []string, x string) bool {
	for _, e := range l {
		if e == x {
			return true
		}
	}
	return false
}

func hasDotDot(p string) bool {
	for _, seg := range strings.Split(p, "/") {
		if seg == ".." {
			return true
		}
	}
	return false
}

// value decodes one JSON value, refusing a duplicate member name at any depth.
func value(dec *json.Decoder) (any, error) {
	t, err := dec.Token()
	if err != nil {
		return nil, bad("not valid JSON")
	}
	d, isDelim := t.(json.Delim)
	if !isDelim {
		return t, nil
	}
	switch d {
	case '{':
		m := map[string]any{}
		for dec.More() {
			kt, err := dec.Token()
			if err != nil {
				return nil, bad("not valid JSON")
			}
			key, _ := kt.(string)
			if _, dup := m[key]; dup {
				return nil, bad("duplicate member %q", key)
			}
			if m[key], err = value(dec); err != nil {
				return nil, err
			}
		}
		if _, err := dec.Token(); err != nil {
			return nil, bad("not valid JSON")
		}
		return m, nil
	case '[':
		a := []any{}
		for dec.More() {
			e, err := value(dec)
			if err != nil {
				return nil, err
			}
			a = append(a, e)
		}
		if _, err := dec.Token(); err != nil {
			return nil, bad("not valid JSON")
		}
		return a, nil
	}
	return nil, bad("not valid JSON")
}

// canonical renders v as RFC 8785. Numbers are whole numbers by now; there is no float to render.
func canonical(v any) ([]byte, error) {
	var b bytes.Buffer
	if err := render(&b, v); err != nil {
		return nil, err
	}
	return b.Bytes(), nil
}

func render(b *bytes.Buffer, v any) error {
	switch x := v.(type) {
	case nil:
		b.WriteString("null")
	case bool:
		b.WriteString(strconv.FormatBool(x))
	case json.Number:
		i, err := strconv.ParseInt(string(x), 10, 64)
		if err != nil {
			return bad("not a whole number")
		}
		b.WriteString(strconv.FormatInt(i, 10))
	case string:
		quote(b, x)
	case []any:
		b.WriteByte('[')
		for i, e := range x {
			if i > 0 {
				b.WriteByte(',')
			}
			if err := render(b, e); err != nil {
				return err
			}
		}
		b.WriteByte(']')
	case map[string]any:
		keys := make([]string, 0, len(x))
		for k := range x {
			keys = append(keys, k)
		}
		sort.Slice(keys, func(i, j int) bool { return less16(keys[i], keys[j]) })
		b.WriteByte('{')
		for i, k := range keys {
			if i > 0 {
				b.WriteByte(',')
			}
			quote(b, k)
			b.WriteByte(':')
			if err := render(b, x[k]); err != nil {
				return err
			}
		}
		b.WriteByte('}')
	default:
		return bad("unsupported value")
	}
	return nil
}

// less16 orders by UTF-16 code units, as RFC 8785 requires.
func less16(a, b string) bool {
	x, y := utf16.Encode([]rune(a)), utf16.Encode([]rune(b))
	for i := 0; i < len(x) && i < len(y); i++ {
		if x[i] != y[i] {
			return x[i] < y[i]
		}
	}
	return len(x) < len(y)
}

func quote(b *bytes.Buffer, s string) {
	b.WriteByte('"')
	for _, r := range s {
		switch {
		case r == '"':
			b.WriteString(`\"`)
		case r == '\\':
			b.WriteString(`\\`)
		case r == '\b':
			b.WriteString(`\b`)
		case r == '\t':
			b.WriteString(`\t`)
		case r == '\n':
			b.WriteString(`\n`)
		case r == '\f':
			b.WriteString(`\f`)
		case r == '\r':
			b.WriteString(`\r`)
		case r < 0x20:
			fmt.Fprintf(b, `\u%04x`, r)
		default:
			b.WriteRune(r)
		}
	}
	b.WriteByte('"')
}

// checkViewSize applies the sender-view limit to the canonical form, which is what the design counts. Escapes make the
// raw request longer or shorter than this, so the raw length decides nothing here.
func checkViewSize(canon []byte) error {
	if len(canon) > MaxViewBytes {
		return bad("sender view over %d bytes", MaxViewBytes)
	}
	return nil
}

// noLoneSurrogates refuses an escaped UTF-16 surrogate that is not half of a valid pair. Go's decoder would replace it
// with U+FFFD, and RFC 8785 requires the message to be rejected. A literal U+FFFD is ordinary text and is accepted.
// A backslash can appear only inside a JSON string (the decoder refuses it elsewhere), and an escaped backslash is
// skipped as a pair, so `\\ud800` is text, not an escape.
func noLoneSurrogates(raw []byte) error {
	hex4 := func(i int) (rune, bool) {
		if i+4 > len(raw) {
			return 0, false
		}
		var r rune
		for _, c := range raw[i : i+4] {
			switch {
			case c >= '0' && c <= '9':
				r = r<<4 | rune(c-'0')
			case c >= 'a' && c <= 'f':
				r = r<<4 | rune(c-'a'+10)
			case c >= 'A' && c <= 'F':
				r = r<<4 | rune(c-'A'+10)
			default:
				return 0, false
			}
		}
		return r, true
	}
	for i := 0; i < len(raw); i++ {
		if raw[i] != '\\' {
			continue
		}
		if i+1 >= len(raw) {
			return nil // the decoder refuses a dangling backslash
		}
		if raw[i+1] != 'u' {
			i++
			continue
		}
		r, ok := hex4(i + 2)
		if !ok {
			return nil // a malformed escape is the decoder's to refuse
		}
		i += 5
		switch {
		case r >= 0xDC00 && r <= 0xDFFF:
			return bad("a lone low surrogate escape")
		case r >= 0xD800 && r <= 0xDBFF:
			if i+2 < len(raw) && raw[i+1] == '\\' && raw[i+2] == 'u' {
				if lo, ok := hex4(i + 3); ok && lo >= 0xDC00 && lo <= 0xDFFF {
					i += 6
					continue
				}
			}
			return bad("a lone high surrogate escape")
		}
	}
	return nil
}

// Identity is the identity of a record: the SHA-256 of the RFC 8785 form of {author_seat, record_ref, request_digest}.
// An acknowledgement's record_ref is "ack/" + Identity + "/" + n.
func Identity(authorSeat, recordRef, requestDigest string) (string, error) {
	c, err := canonical(map[string]any{"author_seat": authorSeat, "record_ref": recordRef, "request_digest": requestDigest})
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256(c)
	return hex.EncodeToString(sum[:]), nil
}
