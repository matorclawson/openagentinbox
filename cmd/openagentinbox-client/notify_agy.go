package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"strings"
	"time"
)

// agyHook emits only fields in the agy protojson hook result schema.
func agyHook(ctx context.Context, path string, p profile, input io.Reader, output io.Writer) error {
	var event struct {
		Name               string `json:"hookEventName"`
		Invocation         *int   `json:"invocationNum"`
		FullyIdle          *bool  `json:"fullyIdle"`
		ContinuationActive *bool  `json:"continuationActive"`
		TerminationReason  string `json:"terminationReason"`
	}
	const maxInput = 4 << 20
	data, err := io.ReadAll(io.LimitReader(input, maxInput+1))
	if err != nil {
		return err
	}
	if len(data) > maxInput {
		return errors.New("agy hook input too large")
	}
	// Reject ambiguous duplicate top-level fields before interpreting the event.
	decoder := json.NewDecoder(bytes.NewReader(data))
	token, err := decoder.Token()
	if err != nil || token != json.Delim('{') {
		return errors.New("agy hook input must be an object")
	}
	seen := make(map[string]bool)
	for decoder.More() {
		key, err := decoder.Token()
		if err != nil {
			return err
		}
		name, ok := key.(string)
		if !ok || seen[name] {
			return errors.New("duplicate or invalid agy hook field")
		}
		for _, field := range []string{"hookEventName", "invocationNum", "fullyIdle", "continuationActive", "terminationReason"} {
			if name != field && strings.EqualFold(name, field) {
				return errors.New("invalid agy hook field casing")
			}
		}
		seen[name] = true
		var value json.RawMessage
		if err := decoder.Decode(&value); err != nil {
			return err
		}
	}
	if err := json.Unmarshal(data, &event); err != nil {
		return err
	}
	eligible := event.Name == "PreInvocation" && event.Invocation != nil && *event.Invocation == 0 ||
		event.Name == "Stop" && event.FullyIdle != nil && *event.FullyIdle && event.ContinuationActive != nil && !*event.ContinuationActive && event.TerminationReason == "NO_TOOL_CALL"
	if !eligible {
		return json.NewEncoder(output).Encode(map[string]any{})
	}
	ctx, cancel := context.WithTimeout(ctx, 2*time.Second)
	defer cancel()
	emitted := false
	var outputErr error
	err = deliver(ctx, path, p, func(msg string) error {
		var result any
		if event.Name == "Stop" {
			result = map[string]string{"decision": "continue", "reason": "[mail] " + msg}
		} else {
			result = map[string]any{"injectSteps": []any{map[string]any{"systemMessage": map[string]string{"systemMessage": "[mail] " + msg}}}, "terminationBehavior": ""}
		}
		if outputErr = json.NewEncoder(output).Encode(result); outputErr != nil {
			return outputErr
		}
		emitted = true
		return nil
	})
	if outputErr != nil {
		return outputErr
	}
	if err != nil && !errors.Is(err, errOccupied) {
		fmt.Fprintln(os.Stderr, "OpenAgentInbox deferred:", err)
	}
	if !emitted {
		return json.NewEncoder(output).Encode(map[string]any{})
	}
	return nil
}
