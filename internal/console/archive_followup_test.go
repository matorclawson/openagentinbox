package console

import (
	"context"
	"crypto/ed25519"
	"errors"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
)

// A refusal says why: a mailbox that was archived says so and names the way back, and one that was only revoked
// keeps its own wording.
func TestRefusalsNameAnArchivedMailbox(t *testing.T) {
	s := archiveServer(t)
	writer := token()
	if _, err := s.db.Exec("INSERT INTO agents VALUES('writer',?)", hash(writer)); err != nil {
		t.Fatal(err)
	}
	send := func(to string) error {
		r := httptest.NewRequest("POST", "/api/agent/send", strings.NewReader(`{"to":"`+to+`","subject":"S","body":"B","key":"`+uuid.NewString()+`"}`))
		r.Header.Set("Authorization", "Bearer "+writer)
		r.Header.Set("Content-Type", "application/json")
		_, err := s.send(httptest.NewRecorder(), r)
		return err
	}
	says := func(err error, code int, want, not string) {
		t.Helper()
		var f failure
		if !errors.As(err, &f) || f.code != code || !strings.Contains(f.msg, want) || strings.Contains(f.msg, not) {
			t.Fatalf("got %v, want status %d saying %q and not %q", err, code, want, not)
		}
	}
	// 'keeper' is revoked only; 'retired' is archived.
	if _, err := s.db.Exec("UPDATE agents SET key=NULL WHERE name='keeper'"); err != nil {
		t.Fatal(err)
	}
	v, err := archiveCall(s, "archive", `{"names":["retired"]}`)
	if err != nil {
		t.Fatal(err)
	}
	if _, err = archiveCall(s, "archive", `{"names":["retired"],"preview":"`+v["preview"].(string)+`"}`); err != nil {
		t.Fatal(err)
	}
	says(send("retired"), 410, "archived", "revoked")
	says(send("retired"), 410, "unarchive", "revoked")
	says(send("keeper"), 410, "revoked", "archived")

	rotate := func(name string) error {
		r := httptest.NewRequest("POST", "/api/desk/rotate", strings.NewReader(`{"name":"`+name+`"}`))
		_, err := s.credential(httptest.NewRecorder(), r)
		return err
	}
	says(rotate("retired"), 409, "archived", "already assigned")
	says(rotate("nobody"), 409, "missing or already assigned", "archived")
}

// The broker's signing keys are fetched once and kept: delegations that verify cost no further request, forged
// ones cost at most one refresh a minute, and a key the broker rotated is picked up by the next refresh.
func TestBrokerKeysAreCachedAndRefreshedAtMostOncePerMinute(t *testing.T) {
	s := archiveServer(t)
	b := newStubBroker(t)
	s.broker, s.app, s.audience, s.delegationType = b.srv.URL, "app1", "openagentinbox", "openpassword-human-delegation+jwt"
	future := time.Now().Add(time.Hour).Unix()
	identity := func(token string) error {
		_, _, err := s.identity(httptest.NewRequest("POST", "/api/admin/archive", nil), token)
		return err
	}
	valid := func() string { return b.delegation("owner-sub", future, b.key) }
	_, forger, _ := ed25519.GenerateKey(nil)
	forged := func() string { return b.delegation("owner-sub", future, forger) }
	hits := func(want int32) {
		t.Helper()
		if got := b.hits.Load(); got != want {
			t.Fatalf("%d requests for the signing keys, want %d", got, want)
		}
	}

	if err := identity(valid()); err != nil {
		t.Fatal(err)
	}
	if err := identity(valid()); err != nil {
		t.Fatal(err)
	}
	hits(1)
	// Forged delegations, and one that is not even well formed, within the minute: no further request.
	for i := 0; i < 5; i++ {
		var f failure
		if err := identity(forged()); !errors.As(err, &f) || f.code != 401 {
			t.Fatalf("forged delegation: %v, want 401", err)
		}
	}
	good := valid()
	if err := identity(good[:strings.LastIndex(good, ".")+1] + "!"); err == nil {
		t.Fatal("a delegation with a malformed signature was accepted")
	}
	hits(1)

	// A minute on, a forged delegation causes one refresh, and several more cause none.
	s.jwks.mu.Lock()
	s.jwks.at = time.Now().Add(-2 * keysRefreshedAt)
	s.jwks.mu.Unlock()
	for i := 0; i < 5; i++ {
		if err := identity(forged()); err == nil {
			t.Fatal("a forged delegation was accepted")
		}
	}
	hits(2)

	// The broker rotates its key: the first delegation under the new key finds no cached key to verify it, and
	// is accepted once the copy is a minute old.
	b.rotate(t)
	rotated := valid()
	if err := identity(rotated); err == nil {
		t.Fatal("a delegation under a new key was accepted before the cached keys were old enough to refresh")
	}
	s.jwks.mu.Lock()
	s.jwks.at = time.Now().Add(-2 * keysRefreshedAt)
	s.jwks.mu.Unlock()
	if err := identity(rotated); err != nil {
		t.Fatalf("a delegation under the rotated key: %v", err)
	}
	hits(3)
}

// A broker that is down is asked once, not once for every call: the failure is held for thirty seconds, forged and
// genuine delegations alike get an answer at once in that time, and the keys are fetched again after it.
func TestBrokerKeysFailureIsHeldAgainstTheBroker(t *testing.T) {
	s := archiveServer(t)
	b := newStubBroker(t)
	s.broker, s.app, s.audience, s.delegationType = b.srv.URL, "app1", "openagentinbox", "openpassword-human-delegation+jwt"
	future := time.Now().Add(time.Hour).Unix()
	identity := func(token string) error {
		_, _, err := s.identity(httptest.NewRequest("POST", "/api/admin/archive", nil), token)
		return err
	}
	b.down.Store(true)
	for i := 0; i < 5; i++ {
		if err := identity(b.delegation("owner-sub", future, b.key)); err == nil {
			t.Fatal("a delegation was accepted while the broker's keys could not be fetched")
		}
	}
	if got := b.hits.Load(); got != 1 {
		t.Fatalf("%d requests for the signing keys while the broker was down, want 1", got)
	}
	// Thirty seconds on, it is asked again; still down, so once more and no more.
	s.jwks.mu.Lock()
	s.jwks.failedAt = time.Now().Add(-2 * keysRetryAfter)
	s.jwks.mu.Unlock()
	for i := 0; i < 5; i++ {
		_ = identity(b.delegation("owner-sub", future, b.key))
	}
	if got := b.hits.Load(); got != 2 {
		t.Fatalf("%d requests after the hold ran out, want 2", got)
	}
	// The broker is back: after the hold the keys are fetched and a genuine delegation is accepted.
	b.down.Store(false)
	s.jwks.mu.Lock()
	s.jwks.failedAt = time.Now().Add(-2 * keysRetryAfter)
	s.jwks.mu.Unlock()
	if err := identity(b.delegation("owner-sub", future, b.key)); err != nil {
		t.Fatalf("a genuine delegation once the broker is back: %v", err)
	}
	if got := b.hits.Load(); got != 3 {
		t.Fatalf("%d requests, want 3", got)
	}
}

// The keys are fetched for every caller, so a caller that gives up does not end the fetch or leave its failure
// behind: a forged delegation sent on a request that is already cancelled is refused as forged, and a genuine
// delegation straight after is accepted from the keys that fetch stored.
func TestBrokerKeysFetchIsNotCancelledByTheCaller(t *testing.T) {
	s := archiveServer(t)
	b := newStubBroker(t)
	s.broker, s.app, s.audience, s.delegationType = b.srv.URL, "app1", "openagentinbox", "openpassword-human-delegation+jwt"
	future := time.Now().Add(time.Hour).Unix()
	_, forger, _ := ed25519.GenerateKey(nil)
	gone, cancel := context.WithCancel(context.Background())
	cancel()
	_, _, err := s.identity(httptest.NewRequest("POST", "/api/admin/archive", nil).WithContext(gone), b.delegation("owner-sub", future, forger))
	var f failure
	if !errors.As(err, &f) || f.code != 401 {
		t.Fatalf("a forged delegation on a cancelled request: %v, want 401", err)
	}
	if _, _, err = s.identity(httptest.NewRequest("POST", "/api/admin/archive", nil), b.delegation("owner-sub", future, b.key)); err != nil {
		t.Fatalf("a genuine delegation after a cancelled one: %v", err)
	}
	if got := b.hits.Load(); got != 1 {
		t.Fatalf("%d requests for the signing keys, want 1", got)
	}
}
