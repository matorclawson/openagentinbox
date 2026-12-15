package upgrade

import "testing"

func TestMayRestoreSnapshotRequiresVerifiedPreAdmissionHold(t *testing.T) {
	binding := RecoveryBinding{Epoch: 1}
	binding.Attempt[0], binding.Store[0] = 1, 2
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
			if got := MayRestoreBoundSnapshot(tc.state, binding, binding, tc.hold); got != tc.want {
				t.Fatalf("MayRestoreBoundSnapshot(%d, %t) = %t, want %t", tc.state, tc.hold, got, tc.want)
			}
		})
	}
}

func TestMayRestoreBoundSnapshot(t *testing.T) {
	binding := RecoveryBinding{Epoch: 1}
	binding.Attempt[0], binding.Store[0] = 1, 2
	otherAttempt, otherStore, otherEpoch := binding, binding, binding
	otherAttempt.Attempt[0]++
	otherStore.Store[0]++
	otherEpoch.Epoch++
	noAttempt, noStore, noEpoch := binding, binding, binding
	noAttempt.Attempt, noStore.Store, noEpoch.Epoch = [32]byte{}, [32]byte{}, 0
	for _, tc := range []struct {
		name          string
		state         AdmissionState
		durable, live RecoveryBinding
		hold, want    bool
	}{
		{"matching held", AdmissionHeld, binding, binding, true, true},
		{"attempt differs", AdmissionHeld, binding, otherAttempt, true, false},
		{"store differs", AdmissionHeld, binding, otherStore, true, false},
		{"epoch differs", AdmissionHeld, binding, otherEpoch, true, false},
		{"empty attempt", AdmissionHeld, noAttempt, noAttempt, true, false},
		{"empty store", AdmissionHeld, noStore, noStore, true, false},
		{"empty epoch", AdmissionHeld, noEpoch, noEpoch, true, false},
		{"hold missing", AdmissionHeld, binding, binding, false, false},
		{"possible admission", AdmissionPossible, binding, binding, true, false},
		{"unknown admission", AdmissionUnknown, binding, binding, true, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := MayRestoreBoundSnapshot(tc.state, tc.durable, tc.live, tc.hold); got != tc.want {
				t.Fatalf("got %t, want %t", got, tc.want)
			}
		})
	}
}
