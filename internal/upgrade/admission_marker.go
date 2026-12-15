package upgrade

import (
	"fmt"
	"io"
	"os"
)

const admissionMarkerName = "admission-possible"

// MarkAdmissionPossible durably creates a one-way marker before any public
// route or worker may open. The root must be the exclusive, already-authorized
// directory for the durably bound attempt; callers must prevent concurrent
// writers and hold admission closed through this operation. Any error, including
// an existing marker, leaves the outcome uncertain and must prevent opening
// until the attempt is reconciled. This does not establish a live hold or make
// marker absence evidence that restoring a snapshot is safe.
func MarkAdmissionPossible(root *os.Root) error {
	file, err := root.OpenFile(admissionMarkerName, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return fmt.Errorf("create admission marker: %w", err)
	}
	n, writeErr := io.WriteString(file, "admission-possible-v1\n")
	if writeErr == nil && n != len("admission-possible-v1\n") {
		writeErr = io.ErrShortWrite
	}
	if writeErr == nil {
		writeErr = file.Sync()
	}
	closeErr := file.Close()
	if writeErr != nil {
		return fmt.Errorf("write admission marker: %w", writeErr)
	}
	if closeErr != nil {
		return fmt.Errorf("close admission marker: %w", closeErr)
	}
	dir, err := root.Open(".")
	if err != nil {
		return fmt.Errorf("open attempt directory: %w", err)
	}
	syncErr := dir.Sync()
	closeErr = dir.Close()
	if syncErr != nil {
		return fmt.Errorf("sync attempt directory: %w", syncErr)
	}
	if closeErr != nil {
		return fmt.Errorf("close attempt directory: %w", closeErr)
	}
	return nil
}
