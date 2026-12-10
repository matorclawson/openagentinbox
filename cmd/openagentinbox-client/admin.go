package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strings"
	"unicode/utf8"
)

const adminUsage = "use admin archive|unarchive ORIGIN NAME... [--dry-run], with the OpenPassword delegation on standard input"

type adminReply struct {
	Action    string
	Preview   string
	Count     int
	Conflicts int
	Applied   bool
	Rows      []struct {
		Name      string
		MailboxID string `json:"mailbox_id"`
		Status    string
	}
}

// admin archives or unarchives mailboxes by name. The delegation is read from standard input and never taken as an
// argument. A first call without a preview token changes nothing and returns the per-name status; --dry-run stops
// there, otherwise the preview token from that answer is sent to apply the same list.
func admin(ctx context.Context, a []string, in io.Reader, out io.Writer) error {
	if len(a) < 3 || a[0] != "archive" && a[0] != "unarchive" || !validOrigin(a[1]) {
		return errors.New(adminUsage)
	}
	action, origin, names, dry := a[0], a[1], a[2:], false
	if names[len(names)-1] == "--dry-run" {
		dry, names = true, names[:len(names)-1]
	}
	if len(names) == 0 {
		return errors.New(adminUsage)
	}
	for _, n := range names {
		if n == "" || strings.HasPrefix(n, "-") {
			return errors.New(adminUsage)
		}
	}
	raw, e := io.ReadAll(io.LimitReader(in, 8193))
	if e != nil {
		return e
	}
	delegation := strings.TrimSpace(string(raw))
	if !utf8.Valid(raw) || delegation == "" || len(delegation) > 8192 || strings.ContainsAny(delegation, " \t\r\n") {
		return errors.New("invalid delegation on standard input")
	}
	call := func(body map[string]any) (adminReply, error) {
		var reply adminReply
		data, e := json.Marshal(body)
		if e != nil {
			return reply, e
		}
		r, e := http.NewRequestWithContext(ctx, "POST", origin+"/api/admin/"+action, bytes.NewReader(data))
		if e != nil {
			return reply, e
		}
		r.Header.Set("Authorization", "Bearer "+delegation)
		r.Header.Set("Content-Type", "application/json")
		resp, e := client.Do(r)
		if e != nil {
			return reply, e
		}
		defer resp.Body.Close()
		b, e := io.ReadAll(io.LimitReader(resp.Body, 2<<20))
		if e != nil {
			return reply, e
		}
		if resp.StatusCode != 200 {
			return reply, remoteError{resp.StatusCode, strings.TrimSpace(string(b))}
		}
		return reply, json.Unmarshal(b, &reply)
	}
	preview, e := call(map[string]any{"names": names})
	if e != nil {
		return e
	}
	if preview.Preview == "" {
		return errors.New("the daemon's answer has no preview token")
	}
	for _, row := range preview.Rows {
		fmt.Fprintf(out, "%s\t%s\t%s\n", row.Name, row.MailboxID, row.Status)
	}
	if preview.Conflicts > 0 {
		return fmt.Errorf("%d names cannot be changed; nothing was changed", preview.Conflicts)
	}
	if dry {
		fmt.Fprintf(out, "dry run: %d would %s\n", preview.Count, action)
		return nil
	}
	done, e := call(map[string]any{"names": names, "preview": preview.Preview})
	if e != nil {
		return e
	}
	if !done.Applied {
		return errors.New("the daemon did not apply the change")
	}
	fmt.Fprintf(out, "%sd %d\n", action, done.Count)
	return nil
}
