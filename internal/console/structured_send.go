package console

import (
	"bytes"
	"encoding/json"
	"errors"
	"strings"

	"github.com/rodriveracom/openagentinbox/internal/structured"
)

// structuredRequest applies the request-shape rules of a structured send: exactly one of body and structured, no intent,
// and a sender view that passes the validator. It checks the sender's own bytes, in the one place HTTP and MCP share.
func structuredRequest(q *sendFields, raw []byte) error {
	// Presence, not value: an empty or null body or intent is still a member the sender wrote. The HTTP decoder matches
	// member names without regard to case, so the check does too.
	var members map[string]json.RawMessage
	if err := json.Unmarshal(raw, &members); err != nil {
		return failure{400, "Invalid JSON fields"}
	}
	for name := range members {
		if strings.EqualFold(name, "body") || strings.EqualFold(name, "intent") {
			return failure{400, "invalid_message: a structured send takes no body and no intent"}
		}
		if strings.EqualFold(name, "replyTo") && q.ReplyTo != "" {
			return failure{400, "invalid_message: replyTo is for an acknowledgement, which is not enabled"}
		}
	}
	if len(bytes.TrimSpace(q.Structured)) == 0 || bytes.Equal(bytes.TrimSpace(q.Structured), []byte("null")) {
		return failure{400, "invalid_message: structured is empty"}
	}
	if _, err := structured.Parse(q.Structured); err != nil {
		if errors.Is(err, structured.ErrInvalid) {
			return failure{400, err.Error()}
		}
		return err
	}
	return nil
}
