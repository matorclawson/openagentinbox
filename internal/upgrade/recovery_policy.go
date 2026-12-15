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
