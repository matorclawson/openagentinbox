package console

import (
	"bytes"
	"errors"

	"github.com/rodriveracom/openagentinbox/internal/structured"
)

// structuredRequest applies the request-shape rules of a structured send: exactly one of body and structured, no intent,
// and a sender view that passes the validator. It checks the sender's own bytes, in the one place HTTP and MCP share.
func structuredRequest(q *sendFields) error {
	if q.Body != "" || q.Intent != "" {
		return failure{400, "invalid_message: a structured send takes no body and no intent"}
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
