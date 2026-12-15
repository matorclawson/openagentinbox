//go:build !notification_fixture

package main

// Normal builds have no fixture control channel.
func fixtureBarrier(_ string, _, _ int64, _ int) error { return nil }
