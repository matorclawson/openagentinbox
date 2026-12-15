package upgrade

import (
	"bytes"
	"errors"
	"testing"
)

func TestRecoveryBindingRecord(t *testing.T) {
	b := RecoveryBinding{Epoch: 0x0102030405060708}
	b.Attempt[0], b.Store[31] = 1, 2
	raw, err := encodeRecoveryBinding(b)
	if err != nil {
		t.Fatal(err)
	}
	if len(raw) != 80 || string(raw[:8]) != "OAIBND01" || !bytes.Equal(raw[72:], []byte{1, 2, 3, 4, 5, 6, 7, 8}) {
		t.Fatalf("unexpected record %x", raw)
	}
	got, err := decodeRecoveryBinding(raw)
	if err != nil || got != b {
		t.Fatalf("round trip: %v %v", got, err)
	}
	for _, tc := range []struct {
		name string
		data []byte
	}{
		{"short", raw[:79]}, {"long", append(bytes.Clone(raw), 0)},
		{"magic", append([]byte("X"), raw[1:]...)},
		{"attempt", append(append(bytes.Clone(raw[:8]), make([]byte, 32)...), raw[40:]...)},
		{"store", append(append(bytes.Clone(raw[:40]), make([]byte, 32)...), raw[72:]...)},
		{"epoch", append(bytes.Clone(raw[:72]), make([]byte, 8)...)},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got, err := decodeRecoveryBinding(tc.data)
			if !errors.Is(err, errInvalidBindingRecord) || got != (RecoveryBinding{}) {
				t.Fatalf("accepted invalid record: %v %v", got, err)
			}
		})
	}
	if _, err := encodeRecoveryBinding(RecoveryBinding{}); !errors.Is(err, errInvalidBindingRecord) {
		t.Fatalf("empty binding: %v", err)
	}
}
