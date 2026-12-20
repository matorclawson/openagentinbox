package main

import (
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net/url"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/rodriveracom/openagentinbox/internal/bridge"
)

const bridgeHelp = `openagentinbox-client --seat NAME bridge --origin ORIGIN --transport-cmd "PROGRAM [ARG...]" --state-dir DIR [--max-concurrent N] [--max-attempts N] [--timeout DURATION]

Relays the seat's mail to a command on this host and posts what the command prints as a threaded reply. The command is
split on spaces (no quoting, no shell) and receives one JSON message on stdin and a minimal environment; it must print one
JSON object {reply_to,to,subject,body}. It may run again for a message after a crash, so make its effects idempotent
on the input_id it is given. Mail that arrived before the first run is not replayed. See docs/design/bridge.md.`

// mailSource and mailPoster adapt the client's own routes to the bridge's interfaces.
type mailSource struct{ p profile }

func (s mailSource) Page(ctx context.Context, before int64) ([]bridge.Row, int64, error) {
	route := "inbox?folder=inbox"
	if before > 0 {
		route += "&before=" + url.QueryEscape(strconv.FormatInt(before, 10))
	}
	b, err := request(ctx, s.p, route, nil)
	if err != nil {
		return nil, 0, err
	}
	var v struct {
		Rows []struct {
			Seq int64  `json:"seq"`
			ID  string `json:"id"`
			Src string `json:"src"`
		} `json:"rows"`
		Next any `json:"next"`
	}
	if err := json.Unmarshal(b, &v); err != nil {
		return nil, 0, err
	}
	rows := make([]bridge.Row, len(v.Rows))
	for i, r := range v.Rows {
		rows[i] = bridge.Row{Seq: r.Seq, ID: r.ID, Src: r.Src}
	}
	var next int64
	switch n := v.Next.(type) {
	case nil:
	case string:
		if next, err = strconv.ParseInt(n, 10, 64); err != nil {
			return nil, 0, errors.New("invalid inbox cursor")
		}
	case float64:
		next = int64(n)
	default:
		return nil, 0, errors.New("invalid inbox cursor")
	}
	return rows, next, nil
}

func (s mailSource) Read(ctx context.Context, id string) (*bridge.Message, error) {
	b, err := request(ctx, s.p, "message/"+url.PathEscape(id), nil)
	if err != nil {
		return nil, err
	}
	var v struct {
		ID, Src, Subject, Body, Thread string
	}
	if err := json.Unmarshal(b, &struct {
		ID      *string `json:"id"`
		Src     *string `json:"src"`
		Subject *string `json:"subject"`
		Body    *string `json:"body"`
		Thread  *string `json:"thread"`
	}{&v.ID, &v.Src, &v.Subject, &v.Body, &v.Thread}); err != nil {
		return nil, err
	}
	return &bridge.Message{ID: v.ID, From: v.Src, Subject: v.Subject, Body: v.Body, Thread: v.Thread}, nil
}

type mailPoster struct{ p profile }

// errAuth stops the bridge: the credential no longer works, which no message can fix.
var errAuth = errors.New("the daemon refused the seat's credential")

func (m mailPoster) Post(ctx context.Context, r bridge.Reply, key string) (string, error) {
	b, err := request(ctx, m.p, "send", map[string]any{"to": r.To, "subject": r.Subject, "body": r.Body, "key": key, "intent": "fyi", "replyTo": r.ReplyTo})
	if err != nil {
		var re remoteError
		if errors.As(err, &re) {
			switch {
			case re.status == 401 || re.status == 403:
				return "", fmt.Errorf("%w: %v", errAuth, err)
			case re.status == 408 || re.status == 425 || re.status == 429 || re.status >= 500:
				return "", err // the outcome is not known: the same request goes again
			case re.status >= 400:
				return "", fmt.Errorf("%w: %v", bridge.ErrRefused, err)
			}
		}
		return "", err
	}
	var v struct{ ID string }
	if err := json.Unmarshal(b, &v); err != nil || v.ID == "" {
		return "", errors.New("the daemon answered a send without a message id")
	}
	return v.ID, nil
}

// runBridge is the `bridge` seat command.
func runBridge(ctx context.Context, p profile, a []string, stderr io.Writer) error {
	fs := flag.NewFlagSet("bridge", flag.ContinueOnError)
	fs.SetOutput(stderr)
	origin := fs.String("origin", "", "origin of the daemon; must be the profile's")
	transportCmd := fs.String("transport-cmd", "", "program and arguments")
	stateDir := fs.String("state-dir", "", "private state directory")
	maxConc := fs.Int("max-concurrent", 1, "transport runs at once (1 to 16)")
	maxAttempts := fs.Int("max-attempts", 5, "transport runs per message before it is dead (1 to 50)")
	timeout := fs.Duration("timeout", 15*time.Minute, "per transport run (1s to 24h)")
	if err := fs.Parse(a); err != nil {
		return err
	}
	switch {
	case *origin != p.Origin:
		return errors.New("--origin must be the origin of the seat's profile")
	case strings.TrimSpace(*transportCmd) == "" || *stateDir == "":
		return errors.New(bridgeHelp)
	case *maxConc < 1 || *maxConc > 16 || *maxAttempts < 1 || *maxAttempts > 50 || *timeout < time.Second || *timeout > 24*time.Hour:
		return errors.New("--max-concurrent, --max-attempts or --timeout is out of range")
	}
	dir, err := filepath.Abs(*stateDir)
	if err != nil {
		return err
	}
	who, err := request(ctx, p, "whoami", nil)
	if err != nil {
		return err
	}
	var me struct {
		Name string
		ID   string `json:"mailbox_id"`
	}
	if json.Unmarshal(who, &me) != nil || me.Name != p.Name || len(me.ID) != 32 {
		return errors.New("authenticated mailbox identity differs from the seat's profile")
	}
	src := mailSource{p}
	rows, _, err := src.Page(ctx, 0)
	if err != nil {
		return err
	}
	var top int64
	if len(rows) > 0 {
		top = rows[0].Seq
	}
	ledger, err := bridge.Open(dir, bridge.Identity{Origin: p.Origin, Seat: p.Name, MailboxID: me.ID}, top)
	if err != nil {
		return err
	}
	defer ledger.Close()
	b := &bridge.Bridge{Ledger: ledger, Source: src, Poster: mailPoster{p}, Seat: p.Name, Origin: p.Origin,
		Command: strings.Fields(*transportCmd), Timeout: *timeout, MaxConcurrent: *maxConc, MaxAttempts: *maxAttempts,
		Log: func(f string, a ...any) { fmt.Fprintf(stderr, time.Now().UTC().Format(time.RFC3339)+" "+f+"\n", a...) }}
	return bridgeLoop(ctx, p, b, top, stderr)
}

// bridgeLoop scans and passes, then waits on the daemon's watch cursor. A wake only says to scan; the scan reads the
// inbox. Unknown outcomes and failures are retried with a growing delay; a refused credential or a mailbox behind the
// ledger stops the bridge.
func bridgeLoop(ctx context.Context, p profile, b *bridge.Bridge, cursor int64, stderr io.Writer) error {
	delay := time.Second
	for ctx.Err() == nil {
		_, scanErr := b.Scan(ctx)
		moved, passErr := b.Pass(ctx)
		if ctx.Err() != nil {
			return nil
		}
		for _, e := range []error{scanErr, passErr} {
			if errors.Is(e, bridge.ErrRollback) || errors.Is(e, errAuth) {
				return e
			}
		}
		if e := errors.Join(scanErr, passErr); e != nil {
			fmt.Fprintln(stderr, e)
			select {
			case <-ctx.Done():
				return nil
			case <-time.After(delay):
			}
			delay = min(30*time.Second, 2*delay)
			continue
		}
		delay = time.Second
		if moved {
			continue // more may be waiting, and a thread that was blocked can go on
		}
		w, err := request(ctx, p, "watch?wait=50&after="+strconv.FormatInt(cursor, 10), nil)
		if err != nil {
			var re remoteError
			if errors.As(err, &re) && (re.status == 401 || re.status == 403) {
				return err
			}
			fmt.Fprintln(stderr, err)
			select {
			case <-ctx.Done():
				return nil
			case <-time.After(delay):
			}
			delay = min(30*time.Second, 2*delay)
			continue
		}
		var v struct{ Cursor int64 }
		if err := json.Unmarshal(w, &v); err != nil {
			return err
		}
		cursor = max(cursor, v.Cursor)
	}
	return nil
}
