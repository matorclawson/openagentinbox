//go:build notification_fixture

package main

import "errors"

// Fail closed until the independently reviewed fixture controller is implemented.
func fixtureBarrier(_ string, _, _ int64, _ int) error {
	return errors.New("notification fixture controller is not implemented")
}
