package console

import (
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"os"

	"github.com/rodriveracom/openagentinbox/internal/releaseupdate"
)

const upgradeRecordPath = "/opt/openagentinbox/state/upgrade.json"
const upgradeRecordLimit = 1024

type upgradeRecord struct {
	From       string `json:"from"`
	To         string `json:"to"`
	At         int64  `json:"at"`
	RolledBack *bool  `json:"rolledBack"`
}

// The system installer updates this file by rename in the root-owned install
// directory. The inbox service can read it without writing upgrade history.
func readUpgradeRecord(path string) (*upgradeRecord, error) {
	info, err := os.Lstat(path)
	if errors.Is(err, os.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() {
		return nil, errors.New("upgrade record is not a regular file")
	}
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	data, err := io.ReadAll(io.LimitReader(file, upgradeRecordLimit+1))
	if err != nil {
		return nil, err
	}
	var record upgradeRecord
	if len(data) > upgradeRecordLimit || json.Unmarshal(data, &record) != nil ||
		!releaseupdate.Tag.MatchString("v"+record.From) || !releaseupdate.Tag.MatchString("v"+record.To) ||
		record.From == record.To || record.At <= 0 || record.At > 253402300799 || record.RolledBack == nil {
		return nil, errors.New("invalid upgrade record")
	}
	return &record, nil
}

func (s *server) upgradeHistory(_ http.ResponseWriter, _ *http.Request) (any, error) {
	record, err := readUpgradeRecord(upgradeRecordPath)
	if err != nil {
		return nil, failure{503, "Upgrade history unavailable"}
	}
	return object{"last": record}, nil
}
