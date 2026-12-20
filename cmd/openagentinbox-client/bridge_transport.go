package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os/exec"
	"time"
)

// bridgeTransport invokes an adapter without passing the client's environment.
// The caller must persist the returned reply before posting it to the daemon.
func bridgeTransport(ctx context.Context, argv []string, envelope any, timeout time.Duration) (json.RawMessage, error) {
	if len(argv) == 0 || timeout <= 0 {
		return nil, errors.New("transport command and positive timeout are required")
	}
	input, err := json.Marshal(envelope)
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, timeout)
	defer cancel()
	cmd := exec.CommandContext(ctx, argv[0], argv[1:]...)
	cmd.Env = []string{}
	cmd.Stdin = bytes.NewReader(input)
	var stdout, stderr boundedBridgeOutput
	cmd.Stdout = &stdout
	cmd.Stderr = &stderr
	if err := cmd.Run(); err != nil {
		return nil, fmt.Errorf("transport failed: %w", err)
	}
	if stdout.overflow || stderr.overflow {
		return nil, errors.New("transport output exceeded limit")
	}
	decoder := json.NewDecoder(bytes.NewReader(stdout.Bytes()))
	var reply json.RawMessage
	if err := decoder.Decode(&reply); err != nil {
		return nil, fmt.Errorf("transport reply: %w", err)
	}
	if len(reply) == 0 || reply[0] != '{' {
		return nil, errors.New("transport reply must be an object")
	}
	var extra any
	if err := decoder.Decode(&extra); err != io.EOF {
		return nil, errors.New("transport produced extra output")
	}
	return reply, nil
}

type boundedBridgeOutput struct {
	bytes.Buffer
	overflow bool
}

func (b *boundedBridgeOutput) Write(p []byte) (int, error) {
	const limit = 256 * 1024
	n := len(p)
	remaining := limit - b.Len()
	if n > remaining {
		b.overflow = true
		p = p[:remaining]
	}
	_, _ = b.Buffer.Write(p)
	return n, nil
}
