package upgrade

import "testing"

func TestMayRestoreSnapshotRequiresVerifiedPreAdmissionHold(t *testing.T) {
	for _, tc := range []struct {
		name  string
		state AdmissionState
		hold  bool
		want  bool
	}{
		{"closed and verified", AdmissionHeld, true, true},
		{"closed without hold", AdmissionHeld, false, false},
		{"unknown with hold", AdmissionUnknown, true, false},
		{"unknown without hold", AdmissionUnknown, false, false},
		{"admission possible even if reclosed", AdmissionPossible, true, false},
		{"admission possible", AdmissionPossible, false, false},
		{"unrecognized state", AdmissionState(255), true, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := MayRestoreSnapshot(tc.state, tc.hold); got != tc.want {
				t.Fatalf("MayRestoreSnapshot(%d, %t) = %t, want %t", tc.state, tc.hold, got, tc.want)
			}
		})
	}
}
