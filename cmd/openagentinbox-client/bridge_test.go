package main

import (
	"context"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/rodriveracom/openagentinbox/internal/bridge"
)

func bridgeServer(t *testing.T, h http.HandlerFunc) profile {
	t.Helper()
	srv := httptest.NewServer(h)
	t.Cleanup(srv.Close)
	return profile{Origin: srv.URL, Name: "worker", Token: strings.Repeat("a", 43)}
}

func TestPosterClassifiesTheDaemonsAnswers(t *testing.T) {
	var got string
	status := 200
	p := bridgeServer(t, func(w http.ResponseWriter, r *http.Request) {
		b, _ := io.ReadAll(r.Body)
		got = r.URL.Path + " " + string(b)
		w.WriteHeader(status)
		io.WriteString(w, `{"id":"d1"}`)
	})
	post := mailPoster{p}.Post
	r := bridge.Reply{ReplyTo: "m1", To: "sparring", Subject: "Re: s", Body: "b"}
	id, err := post(context.Background(), r, "11111111-1111-4111-8111-111111111111")
	if err != nil || id != "d1" {
		t.Fatalf("%q %v", id, err)
	}
	for _, want := range []string{`/api/agent/send`, `"replyTo":"m1"`, `"to":"sparring"`, `"key":"11111111-1111-4111-8111-111111111111"`, `"intent":"fyi"`} {
		if !strings.Contains(got, want) {
			t.Fatalf("request %s lacks %s", got, want)
		}
	}
	for _, c := range []struct {
		status  int
		refused bool
		auth    bool
	}{{400, true, false}, {404, true, false}, {409, true, false}, {410, true, false}, {413, true, false},
		{401, false, true}, {403, false, true}, {408, false, false}, {429, false, false}, {500, false, false}, {503, false, false}} {
		status = c.status
		_, err := post(context.Background(), r, "11111111-1111-4111-8111-111111111111")
		if err == nil || errors.Is(err, bridge.ErrRefused) != c.refused || errors.Is(err, errAuth) != c.auth {
			t.Errorf("status %d: %v (refused %v, auth %v)", c.status, err, errors.Is(err, bridge.ErrRefused), errors.Is(err, errAuth))
		}
	}
	status = 200
	p2 := bridgeServer(t, func(w http.ResponseWriter, r *http.Request) { io.WriteString(w, `{}`) })
	if _, err := (mailPoster{p2}).Post(context.Background(), r, "k"); err == nil || errors.Is(err, bridge.ErrRefused) {
		t.Errorf("a send answered without an id: %v", err)
	}
}

func TestSourceReadsInboxPagesAndMessages(t *testing.T) {
	p := bridgeServer(t, func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.URL.Path == "/api/agent/inbox" && r.URL.Query().Get("before") == "":
			io.WriteString(w, `{"next":"7","rows":[{"seq":9,"id":"m9","src":"a"},{"seq":8,"id":"m8","src":"b"}]}`)
		case r.URL.Path == "/api/agent/inbox" && r.URL.Query().Get("before") == "7":
			io.WriteString(w, `{"next":null,"rows":[{"seq":6,"id":"m6","src":"a"}]}`)
		case r.URL.Path == "/api/agent/message/m9":
			io.WriteString(w, `{"id":"m9","src":"a","subject":"S","body":"B","thread":"T"}`)
		default:
			w.WriteHeader(404)
		}
	})
	s := mailSource{p}
	rows, next, err := s.Page(context.Background(), 0)
	if err != nil || next != 7 || len(rows) != 2 || rows[0] != (bridge.Row{Seq: 9, ID: "m9", Src: "a"}) {
		t.Fatalf("%v %d %v", rows, next, err)
	}
	if rows, next, err = s.Page(context.Background(), 7); err != nil || next != 0 || len(rows) != 1 {
		t.Fatalf("%v %d %v", rows, next, err)
	}
	m, err := s.Read(context.Background(), "m9")
	if err != nil || *m != (bridge.Message{ID: "m9", From: "a", Subject: "S", Body: "B", Thread: "T"}) {
		t.Fatalf("%+v %v", m, err)
	}
	if _, err := s.Read(context.Background(), "nope"); err == nil {
		t.Fatal("a missing message was read")
	}
}

func TestBridgeCommandRefusesBadFlagsBeforeTouchingTheDaemon(t *testing.T) {
	calls := 0
	p := bridgeServer(t, func(w http.ResponseWriter, r *http.Request) { calls++ })
	dir := t.TempDir()
	for _, args := range [][]string{
		{"--origin", "http://127.0.0.1:1", "--transport-cmd", "x", "--state-dir", dir},
		{"--origin", p.Origin, "--state-dir", dir},
		{"--origin", p.Origin, "--transport-cmd", "x"},
		{"--origin", p.Origin, "--transport-cmd", "x", "--state-dir", dir, "--max-concurrent", "0"},
		{"--origin", p.Origin, "--transport-cmd", "x", "--state-dir", dir, "--max-concurrent", "17"},
		{"--origin", p.Origin, "--transport-cmd", "x", "--state-dir", dir, "--timeout", "1ms"},
		{"--origin", p.Origin, "--transport-cmd", "x", "--state-dir", dir, "--max-attempts", "0"},
	} {
		if err := runBridge(context.Background(), p, args, io.Discard); err == nil {
			t.Errorf("%v accepted", args)
		}
	}
	if calls != 0 {
		t.Fatalf("the daemon was called %d times", calls)
	}
}

func TestBridgeCommandRefusesAnotherMailbox(t *testing.T) {
	p := bridgeServer(t, func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"name":"someone-else","mailbox_id":"0123456789abcdef0123456789abcdef"}`)
	})
	err := runBridge(context.Background(), p, []string{"--origin", p.Origin, "--transport-cmd", "x", "--state-dir", t.TempDir()}, io.Discard)
	if err == nil || !strings.Contains(err.Error(), "identity differs") {
		t.Fatalf("%v", err)
	}
}
