package upgrade

import (
	"encoding/binary"
	"errors"
)

const bindingRecordSize = 80
const bindingRecordMagic = "OAIBND01"

var errInvalidBindingRecord = errors.New("invalid recovery binding record")

// encodeRecoveryBinding defines a bounded candidate encoding only. It provides
// neither authentication nor durable, atomic attempt acceptance.
func encodeRecoveryBinding(b RecoveryBinding) ([]byte, error) {
	var zero [32]byte
	if b.Attempt == zero || b.Store == zero || b.Epoch == 0 {
		return nil, errInvalidBindingRecord
	}
	buf := make([]byte, bindingRecordSize)
	copy(buf[:8], bindingRecordMagic)
	copy(buf[8:40], b.Attempt[:])
	copy(buf[40:72], b.Store[:])
	binary.BigEndian.PutUint64(buf[72:], b.Epoch)
	return buf, nil
}

func decodeRecoveryBinding(buf []byte) (RecoveryBinding, error) {
	var b RecoveryBinding
	if len(buf) != bindingRecordSize || string(buf[:8]) != bindingRecordMagic {
		return b, errInvalidBindingRecord
	}
	copy(b.Attempt[:], buf[8:40])
	copy(b.Store[:], buf[40:72])
	b.Epoch = binary.BigEndian.Uint64(buf[72:])
	if _, err := encodeRecoveryBinding(b); err != nil {
		return RecoveryBinding{}, err
	}
	return b, nil
}
