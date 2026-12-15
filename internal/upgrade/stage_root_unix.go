//go:build darwin || linux

package upgrade

import (
	"os"
	"syscall"
)

// CheckStageRoot checks an already-open directory's owner and mode. It does not
// prove that the root was reached through trusted ancestors, that expectedUID
// is an authorized helper identity, or that same-UID processes cannot mutate
// it. Those properties must be established independently for every attempt.
func CheckStageRoot(root *os.Root, expectedUID uint32) error {
	if root == nil {
		return errInvalid
	}
	info, err := root.Stat(".")
	if err != nil || !info.IsDir() || info.Mode().Perm() != 0700 || info.Mode()&(os.ModeSetuid|os.ModeSetgid|os.ModeSticky) != 0 {
		return errInvalid
	}
	stat, ok := info.Sys().(*syscall.Stat_t)
	if !ok || stat.Uid != expectedUID {
		return errInvalid
	}
	return nil
}
