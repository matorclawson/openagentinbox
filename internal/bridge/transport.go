package bridge

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"syscall"
	"time"
	"unicode/utf8"
)

// Limits on what a transport may print and how long it may run.
const (
	MaxOutputBytes = 256 << 10
	MaxStderrBytes = 16 << 10
	maxSubject     = 240   // runes, as the daemon
	maxBody        = 48000 // runes, as the daemon
)

// Envelope is the one JSON object a transport receives on stdin. It holds the message and nothing of the profile, the
// token or the origin's credentials.
type Envelope struct {
	Event     string `json:"event"`
	Seat      string `json:"seat"`
	MessageID string `json:"message_id"`
	ThreadID  string `json:"thread_id"`
	From      string `json:"from"`
	Subject   string `json:"subject"`
	Body      string `json:"body"`
	// InputID is stable for a message across attempts and restarts: a transport that can run twice for one message (the
	// bridge promises at least once) keys its side effects on it.
	InputID string `json:"input_id"`
	Attempt int    `json:"attempt"`
}

type limitBuf struct {
	b    bytes.Buffer
	max  int
	over bool
}

func (l *limitBuf) Write(p []byte) (int, error) {
	n := len(p) // always report the full length: a short write makes os/exec stop draining the pipe
	if l.b.Len()+len(p) > l.max {
		l.over = true
		p = p[:max(0, l.max-l.b.Len())]
	}
	l.b.Write(p)
	return n, nil // keep draining so the child is never blocked on a full pipe
}

// run starts argv with env scrubbed to PATH, the input on stdin, a private working directory, and kills its whole
// process group at the timeout or when ctx ends. It returns stdout when the command exited 0 within the limits.
func run(ctx context.Context, argv []string, workdir string, input []byte, timeout time.Duration) ([]byte, error) {
	if len(argv) == 0 {
		return nil, errors.New("no transport command")
	}
	ctx, cancel := context.WithTimeout(ctx, timeout)
	defer cancel()
	cmd := exec.Command(argv[0], argv[1:]...)
	cmd.Dir = workdir
	cmd.Env = []string{"PATH=" + os.Getenv("PATH"), "LANG=C"}
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	out, errb := &limitBuf{max: MaxOutputBytes}, &limitBuf{max: MaxStderrBytes}
	cmd.Stdout, cmd.Stderr = out, errb
	in, err := cmd.StdinPipe()
	if err != nil {
		return nil, err
	}
	if err := cmd.Start(); err != nil {
		return nil, err
	}
	go func() {
		in.Write(input)
		in.Close()
	}()
	done := make(chan error, 1)
	go func() { done <- cmd.Wait() }()
	var werr error
	select {
	case werr = <-done:
	case <-ctx.Done():
		syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL)
		<-done
		if errors.Is(ctx.Err(), context.DeadlineExceeded) {
			return nil, fmt.Errorf("transport timed out after %s", timeout)
		}
		return nil, ctx.Err()
	}
	syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL) // anything the command left behind
	if werr != nil {
		return nil, fmt.Errorf("transport failed: %v: %.200s", werr, errb.b.String())
	}
	if out.over {
		return nil, fmt.Errorf("transport printed more than %d bytes", MaxOutputBytes)
	}
	return out.b.Bytes(), nil
}

// StructuredUnsupported is the dead-letter reason for output that carries structured data with a reply (v1 rule).
const StructuredUnsupported = "structured_with_reply_unsupported"

// errStructured marks output rejected for the v1 structured rule: deterministic, so it is not retried.
var errStructured = errors.New(StructuredUnsupported)

// parseOutput accepts exactly one JSON object with the known members and checks it against the triggering message: a
// plain threaded reply, from this seat, to the message's sender. Anything else is refused and nothing is posted.
func parseOutput(out []byte, in Envelope) (*Reply, error) {
	dec := json.NewDecoder(bytes.NewReader(out))
	dec.DisallowUnknownFields()
	var o struct {
		ReplyTo    string          `json:"reply_to"`
		To         string          `json:"to"`
		Subject    string          `json:"subject"`
		Body       string          `json:"body"`
		Structured json.RawMessage `json:"structured"`
	}
	if err := dec.Decode(&o); err != nil {
		return nil, fmt.Errorf("transport output is not one valid JSON object: %v", err)
	}
	if _, err := dec.Token(); err != io.EOF {
		return nil, errors.New("transport output has more than one JSON value")
	}
	if len(bytes.TrimSpace(o.Structured)) > 0 && !bytes.Equal(bytes.TrimSpace(o.Structured), []byte("null")) {
		return nil, errStructured
	}
	switch {
	case o.ReplyTo != in.MessageID:
		return nil, fmt.Errorf("reply_to %q is not the triggering message", o.ReplyTo)
	case o.To != in.From:
		return nil, fmt.Errorf("to %q is not the sender of the triggering message", o.To)
	case o.Subject == "" || utf8.RuneCountInString(o.Subject) > maxSubject || !utf8.ValidString(o.Subject):
		return nil, errors.New("subject is empty, too long or not UTF-8")
	case o.Body == "" || utf8.RuneCountInString(o.Body) > maxBody || !utf8.ValidString(o.Body):
		return nil, errors.New("body is empty, too long or not UTF-8")
	}
	return &Reply{ReplyTo: o.ReplyTo, To: o.To, Subject: o.Subject, Body: o.Body}, nil
}
