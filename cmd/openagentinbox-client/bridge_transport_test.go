package main

import (
	"context"
	"encoding/json"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestBridgeTransport(t *testing.T) {
	python, err := exec.LookPath("python3")
	if err != nil {
		t.Skip("python3 is unavailable")
	}
	fixture, err := filepath.Abs("testdata/bridge_transport.py")
	if err != nil {
		t.Fatal(err)
	}
	envelope := map[string]string{"message_id": "message-1", "from": "alice", "subject": "Hello", "body": "World"}
	for _, mode := range []string{"echo", "fail", "malformed", "extra", "hang"} {
		t.Run(mode, func(t *testing.T) {
			timeout := 5 * time.Second
			if mode == "hang" {
				timeout = 200 * time.Millisecond
			}
			reply, err := bridgeTransport(context.Background(), []string{python, fixture, mode}, envelope, timeout)
			if mode != "echo" {
				if err == nil {
					t.Fatal("expected transport failure")
				}
				return
			}
			if err != nil {
				t.Fatal(err)
			}
			var got struct {
				ReplyTo string `json:"reply_to"`
				To      string `json:"to"`
				Body    string `json:"body"`
			}
			if err := json.Unmarshal(reply, &got); err != nil {
				t.Fatal(err)
			}
			if got.ReplyTo != "message-1" || got.To != "alice" || got.Body != "World" {
				t.Fatalf("unexpected reply: %s", reply)
			}
		})
	}
}

func TestBridgeOutputLimit(t *testing.T) {
	var output boundedBridgeOutput
	input := strings.Repeat("a", 256*1024+1)
	n, err := output.Write([]byte(input))
	if err != nil || n != len(input) || !output.overflow || output.Len() != 256*1024 {
		t.Fatalf("write = %d, %v, overflow %v, length %d", n, err, output.overflow, output.Len())
	}
}
