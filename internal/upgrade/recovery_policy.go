package upgrade

// AdmissionState is evidence from the independently durable upgrade authority.
// Zero and unknown values mean that public admission may have occurred.
type AdmissionState uint8

const (
	AdmissionUnknown AdmissionState = iota
	AdmissionHeld
	AdmissionPossible
)

// MayRestoreSnapshot permits restoration only before admission, when a live,
// independently verified hold excludes every ingress, egress and stale opener.
// Callers must bind both observations to the same attempt and store, and hold
// that exclusion through restoration. This function does not establish a hold.
func MayRestoreSnapshot(state AdmissionState, holdVerified bool) bool {
	return state == AdmissionHeld && holdVerified
}

// RecoveryBinding is an opaque identity supplied by an independently trusted
// authority. Equality does not authenticate the source or establish a hold.
type RecoveryBinding struct {
	Attempt [32]byte
	Store   [32]byte
	Epoch   uint64
}

// MayRestoreBoundSnapshot adds a fail-closed binding comparison to the policy.
// The caller must independently authenticate both observations and keep the
// verified hold active through restoration; this function cannot enforce that.
func MayRestoreBoundSnapshot(state AdmissionState, durable, live RecoveryBinding, holdVerified bool) bool {
	var zero [32]byte
	if durable.Attempt == zero || durable.Store == zero || durable.Epoch == 0 || durable != live {
		return false
	}
	return MayRestoreSnapshot(state, holdVerified)
}
