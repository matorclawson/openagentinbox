//go:build !linux

package releaseupdate

import "errors"

func Apply(string) error {
	return errors.New("staged upgrades require Linux systemd")
}
