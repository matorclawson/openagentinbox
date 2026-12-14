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
}

impl StartupPolicy {
    // The caller must serialize this operation and select with the same lock.
    pub fn signal(&mut self) -> Action {
        match self.policy {
            None => {
                self.pending = true;
                Action::None
            }
            Some(Policy::Lifecycle) => Action::Cancel,
            Some(Policy::Ordinary) => Action::OrdinarySignal,
        }
    }

    // Policy selection is a one-time transition. A repeated selection is rejected.
    pub fn select(&mut self, policy: Policy) -> Option<Action> {
        if self.policy.is_some() {
            return None;
        }
        self.policy = Some(policy);
        Some(if std::mem::take(&mut self.pending) {
            match policy {
                Policy::Lifecycle => Action::Cancel,
                Policy::Ordinary => Action::OrdinarySignal,
            }
        } else {
            Action::None
        })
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
}
