//! Experimental startup policy model. Not connected to signal handling.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    Lifecycle,
    Ordinary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Cancel,
    OrdinarySignal,
}

#[derive(Default)]
pub struct StartupPolicy {
    policy: Option<Policy>,
    pending: bool,
    cancelled: bool,
}

impl StartupPolicy {
    // The caller must serialize this operation and select with the same lock.
    pub fn signal(&mut self) -> Action {
        match self.policy {
            None => {
                self.pending = true;
                Action::None
            }
            Some(Policy::Lifecycle) => {
                self.cancelled = true;
                Action::Cancel
            }
            Some(Policy::Ordinary) => Action::OrdinarySignal,
        }
    }

    // Admission and this check must use the same lock as signal and select.
    pub fn may_admit(&self) -> bool {
        self.policy == Some(Policy::Lifecycle) && !self.cancelled
    }

    // Policy selection is a one-time transition. A repeated selection is rejected.
    pub fn select(&mut self, policy: Policy) -> Option<Action> {
        if self.policy.is_some() {
            return None;
        }
        self.policy = Some(policy);
        Some(if std::mem::take(&mut self.pending) {
            match policy {
                Policy::Lifecycle => {
                    self.cancelled = true;
                    Action::Cancel
                }
                Policy::Ordinary => Action::OrdinarySignal,
            }
        } else {
            Action::None
        })
    }
}

// Experimental admission state. All methods must be called under the same
// lock as cancellation; a successful check does not make OS spawn atomic.
#[derive(Default)]
pub struct Reservation {
    occupied: bool,
}

impl Reservation {
    pub fn reserve(&mut self, policy: &StartupPolicy) -> bool {
        if self.occupied || !policy.may_admit() {
            return false;
        }
        self.occupied = true;
        true
    }

    // Call immediately before the spawn attempt; false frees the empty slot.
    pub fn pre_spawn(&mut self, policy: &StartupPolicy) -> bool {
        if !self.occupied {
            return false;
        }
        if !policy.may_admit() {
            self.occupied = false;
            return false;
        }
        true
    }

    // A returned child remains represented by this slot until reap. The caller
    // must install the actual handle before doing any fallible work.
    pub fn release_after_reap_or_failed_spawn(&mut self) {
        self.occupied = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signals_straddling_selection_are_delivered_to_selected_policy() {
        for (policy, expected) in [
            (Policy::Lifecycle, Action::Cancel),
            (Policy::Ordinary, Action::OrdinarySignal),
        ] {
            let mut before = StartupPolicy::default();
            assert_eq!(before.signal(), Action::None);
            assert_eq!(before.select(policy), Some(expected));
            assert_eq!(before.select(policy), None);
            assert_eq!(before.signal(), expected);

            let mut after = StartupPolicy::default();
            assert_eq!(after.select(policy), Some(Action::None));
            assert_eq!(after.signal(), expected);
        }
    }

    #[test]
    fn undecided_signals_coalesce() {
        let mut state = StartupPolicy::default();
        assert_eq!(state.signal(), Action::None);
        assert_eq!(state.signal(), Action::None);
        assert_eq!(state.select(Policy::Lifecycle), Some(Action::Cancel));
    }
    #[test]
    fn cancellation_is_latched_before_admission_can_observe_selection() {
        use std::sync::{Arc, Barrier, Mutex};
        use std::thread;

        let state = Arc::new(Mutex::new(StartupPolicy::default()));
        let observed = Arc::new(Barrier::new(2));
        let worker_state = Arc::clone(&state);
        let worker_observed = Arc::clone(&observed);
        let worker = thread::spawn(move || {
            assert_eq!(worker_state.lock().unwrap().signal(), Action::None);
            worker_observed.wait();
        });
        observed.wait();
        {
            let mut selected = state.lock().unwrap();
            assert_eq!(selected.select(Policy::Lifecycle), Some(Action::Cancel));
            assert!(!selected.may_admit());
        }
        worker.join().unwrap();

        let mut state = StartupPolicy::default();
        assert!(!state.may_admit());
        assert_eq!(state.select(Policy::Lifecycle), Some(Action::None));
        assert!(state.may_admit());
        assert_eq!(state.signal(), Action::Cancel);
        assert!(!state.may_admit());
    }
    #[test]
    fn cancellation_on_either_side_of_last_check_keeps_admission_closed() {
        let mut policy = StartupPolicy::default();
        policy.select(Policy::Lifecycle);
        let mut slot = Reservation::default();
        policy.signal();
        assert!(!slot.reserve(&policy));

        let mut policy = StartupPolicy::default();
        policy.select(Policy::Lifecycle);
        assert!(slot.reserve(&policy));
        policy.signal();
        assert!(!slot.pre_spawn(&policy));
        assert!(!slot.occupied);
        assert!(!slot.reserve(&policy));

        let mut policy = StartupPolicy::default();
        policy.select(Policy::Lifecycle);
        assert!(slot.reserve(&policy));
        assert!(slot.pre_spawn(&policy));
        policy.signal(); // A concurrent spawn may now return a child.
        assert!(slot.occupied);
        assert!(!slot.reserve(&policy));
        slot.release_after_reap_or_failed_spawn();
        assert!(!slot.reserve(&policy));
    }
    #[test]
    fn cancellation_at_barriers_controls_reserved_spawn() {
        use std::sync::{Arc, Barrier, Mutex};
        use std::thread;

        for after_final_check in [false, true] {
            let shared = Arc::new(Mutex::new((
                StartupPolicy::default(),
                Reservation::default(),
            )));
            {
                let mut state = shared.lock().unwrap();
                state.0.select(Policy::Lifecycle);
                let (policy, slot) = &mut *state;
                assert!(slot.reserve(policy));
                if after_final_check {
                    assert!(slot.pre_spawn(policy));
                }
            }
            let before_signal = Arc::new(Barrier::new(2));
            let after_signal = Arc::new(Barrier::new(2));
            let worker = {
                let state = Arc::clone(&shared);
                let before = Arc::clone(&before_signal);
                let after = Arc::clone(&after_signal);
                thread::spawn(move || {
                    before.wait();
                    assert_eq!(state.lock().unwrap().0.signal(), Action::Cancel);
                    after.wait();
                })
            };
            before_signal.wait();
            after_signal.wait();
            let mut state = shared.lock().unwrap();
            let (policy, slot) = &mut *state;
            if after_final_check {
                // A previously checked spawn may return a child; keep the slot.
                assert!(slot.occupied);
            } else {
                assert!(!slot.pre_spawn(policy));
                assert!(!slot.occupied);
            }
            assert!(!slot.reserve(policy));
            drop(state);
            worker.join().unwrap();
        }
    }
}
