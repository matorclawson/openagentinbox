//! Experimental direct-child ownership; not connected to the CLI.
use std::io;
use std::time::Duration;

// Experimental scheduling component only; callers supply monotonic elapsed time.
struct DrainSchedule {
    next_poll: Option<Duration>,
    next_kill: Option<Duration>,
}

impl DrainSchedule {
    fn new(now: Duration) -> Self {
        Self {
            next_poll: Some(now),
            next_kill: Some(now),
        }
    }

    fn poll_due(&mut self, now: Duration) -> bool {
        if self.next_poll.is_none_or(|deadline| now < deadline) {
            return false;
        }
        self.next_poll = now.checked_add(Duration::from_millis(100));
        true
    }

    fn kill_due(&mut self, now: Duration) -> bool {
        if self.next_kill.is_none_or(|deadline| now < deadline) {
            return false;
        }
        self.next_kill = now.checked_add(Duration::from_secs(1));
        true
    }
}

trait ChildHandle {
    type Exit;
    fn terminate(&mut self) -> io::Result<()>;
    fn poll(&mut self) -> io::Result<Option<Self::Exit>>;
}

impl ChildHandle for std::process::Child {
    type Exit = std::process::ExitStatus;

    fn terminate(&mut self) -> io::Result<()> {
        self.kill()
    }

    fn poll(&mut self) -> io::Result<Option<Self::Exit>> {
        self.try_wait()
    }
}

#[derive(Debug, PartialEq)]
enum Shutdown<E> {
    Empty,
    Pending,
    Reaped(E),
}

/// A single occupied slot provides backpressure until a poll proves reaping.
struct Owner<C> {
    child: Option<C>,
    kill_requested: bool,
    ownership_lost: bool,
    admission_closed: bool,
}

impl<C: ChildHandle> Owner<C> {
    fn new() -> Self {
        Self {
            child: None,
            kill_requested: false,
            ownership_lost: false,
            admission_closed: false,
        }
    }

    fn start(&mut self, spawn: impl FnOnce() -> io::Result<C>) -> io::Result<()> {
        if self.admission_closed {
            return Err(io::Error::other("child admission closed"));
        }
        if self.child.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "child cleanup pending",
            ));
        }
        self.child = Some(spawn()?);
        self.kill_requested = false;
        Ok(())
    }

    fn terminate(&mut self) -> io::Result<()> {
        if self.ownership_lost {
            return Err(io::Error::other("child ownership lost; refusing to signal"));
        }
        match self.child.as_mut() {
            Some(child) if !self.kill_requested => {
                self.kill_requested = true;
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| child.terminate())) {
                    Ok(result) => result,
                    Err(payload) => {
                        // A payload destructor can panic. Quarantine admits no further
                        // child operations, so at most one payload leaks per owner.
                        std::mem::forget(payload);
                        self.ownership_lost = true;
                        Err(io::Error::other(
                            "child termination panicked; ownership uncertain",
                        ))
                    }
                }
            }
            _ => Ok(()),
        }
    }

    // An explicit retry permits recovery after a failed termination. The caller
    // decides when to retry; polling alone never loops on kill.
    fn retry_terminate(&mut self) -> io::Result<()> {
        if self.child.is_some() {
            self.kill_requested = false;
        }
        self.terminate()
    }

    // A caller must keep this owner alive and call again until it reports an exit.
    // An error never releases the slot. This function does not bound OS call latency.
    fn shutdown_step(&mut self) -> io::Result<Shutdown<C::Exit>> {
        if self.child.is_none() {
            return Ok(Shutdown::Empty);
        }
        self.terminate()?;
        Ok(match self.poll()? {
            Some(exit) => Shutdown::Reaped(exit),
            None => Shutdown::Pending,
        })
    }

    fn poll(&mut self) -> io::Result<Option<C::Exit>> {
        if self.ownership_lost {
            return Err(io::Error::other("child ownership lost; refusing to wait"));
        }
        let result = match self.child.as_mut() {
            Some(child) => {
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| child.poll())) {
                    Ok(Ok(result)) => result,
                    Err(payload) => {
                        // A payload destructor can panic. Quarantine admits no further
                        // child operations, so at most one payload leaks per owner.
                        std::mem::forget(payload);
                        self.ownership_lost = true;
                        return Err(io::Error::other("child poll panicked; ownership uncertain"));
                    }
                    Ok(Err(error)) => {
                        // ECHILD is 10 on the supported Linux and Darwin targets.
                        // A different waiter may have reaped it; its PID may be reused.
                        if error.raw_os_error() == Some(10) {
                            self.ownership_lost = true;
                        }
                        return Err(error);
                    }
                }
            }
            None => return Ok(None),
        };
        if result.is_some() {
            self.child = None;
            self.kill_requested = false;
        }
        Ok(result)
    }
}

// One nonblocking scheduling step. The caller must retain this driver and
// arrange the outer drain loop; dropping it while occupied is still possible.
struct DrainDriver<C> {
    owner: Owner<C>,
    schedule: DrainSchedule,
    can_signal: bool,
    first_error: Option<String>,
    latest_error: Option<String>,
}

enum DrainStep<E> {
    Empty,
    Reaped(E),
    Lost,
    Pending {
        poll_error: Option<io::Error>,
        kill_error: Option<io::Error>,
    },
}

impl<C: ChildHandle> DrainDriver<C> {
    fn record_error(&mut self, operation: &str, error: &io::Error) {
        let detail = format!("{operation}: {error}");
        if self.first_error.is_none() {
            self.first_error = Some(detail.clone());
        }
        self.latest_error = Some(detail);
    }

    fn step(&mut self, now: Duration) -> DrainStep<C::Exit> {
        if self.owner.child.is_none() {
            return DrainStep::Empty;
        }
        if self.owner.ownership_lost {
            return DrainStep::Lost;
        }
        let mut poll_error = None;
        if self.schedule.poll_due(now) {
            match self.owner.poll() {
                Ok(Some(exit)) => return DrainStep::Reaped(exit),
                Ok(None) => self.can_signal = true,
                Err(error) => {
                    self.can_signal = false;
                    self.record_error("poll", &error);
                    if self.owner.ownership_lost {
                        return DrainStep::Lost;
                    }
                    poll_error = Some(error);
                }
            }
        }
        let mut kill_error = None;
        if self.can_signal && self.schedule.kill_due(now) {
            kill_error = self.owner.retry_terminate().err();
            if let Some(error) = &kill_error {
                self.record_error("terminate", error);
            }
        }
        DrainStep::Pending {
            poll_error,
            kill_error,
        }
    }

    // A normal return is possible only after the slot is empty. The caller
    // supplies monotonic time and a wait; panic and forced exit remain outside
    // this prototype's guarantee. Lost ownership is reported once and held.
    fn drain(
        &mut self,
        mut now: impl FnMut() -> Duration,
        mut wait: impl FnMut(),
        mut report_pending: impl FnMut(Option<&str>, Option<&str>),
        mut report_lost: impl FnMut(Option<&str>, Option<&str>),
    ) -> Option<C::Exit> {
        let mut reported_lost = false;
        let mut reported_pending = false;
        let started = now();
        loop {
            let current = now();
            match self.step(current) {
                DrainStep::Empty => return None,
                DrainStep::Reaped(exit) => return Some(exit),
                DrainStep::Lost if !reported_lost => {
                    report_lost(self.first_error.as_deref(), self.latest_error.as_deref());
                    reported_lost = true;
                }
                DrainStep::Pending { .. }
                    if !reported_pending
                        && current.saturating_sub(started) >= Duration::from_secs(1) =>
                {
                    report_pending(self.first_error.as_deref(), self.latest_error.as_deref());
                    reported_pending = true;
                }
                DrainStep::Lost | DrainStep::Pending { .. } => {}
            }
            wait();
        }
    }
}

// Experimental boundary: its caller must retain the driver in every state.
// Quarantined does not mean the child was reaped or that process exit is safe.
#[derive(Debug, PartialEq)]
enum RecoveryOutcome {
    Completed,
    Pending,
    Recovered,
    Quarantined,
}

fn try_recover<C: ChildHandle>(
    driver: &mut DrainDriver<C>,
    operation: impl FnOnce(&mut DrainDriver<C>),
    recovery: impl FnOnce(&mut DrainDriver<C>),
) -> RecoveryOutcome {
    let failure = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| operation(driver)))
    {
        Ok(()) => {
            return if driver.owner.child.is_some() {
                RecoveryOutcome::Pending
            } else {
                RecoveryOutcome::Completed
            }
        }
        Err(payload) => payload,
    };
    driver.owner.admission_closed = true;
    // The owner remains with the caller. Never run a panic payload destructor here.
    std::mem::forget(failure);
    if driver.owner.child.is_none() {
        return RecoveryOutcome::Recovered;
    }
    if driver.owner.ownership_lost {
        return RecoveryOutcome::Quarantined;
    }
    if let Err(payload) =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| recovery(driver)))
    {
        std::mem::forget(payload);
        return RecoveryOutcome::Quarantined;
    }
    if driver.owner.child.is_some() {
        RecoveryOutcome::Quarantined
    } else {
        RecoveryOutcome::Recovered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    struct Fake {
        kills: Arc<AtomicUsize>,
        results: VecDeque<io::Result<Option<i32>>>,
    }

    #[test]
    fn drain_schedule_rate_limits_independent_actions() {
        let mut schedule = DrainSchedule::new(Duration::ZERO);
        assert!(schedule.poll_due(Duration::ZERO));
        assert!(schedule.kill_due(Duration::ZERO));
        assert!(!schedule.poll_due(Duration::from_millis(99)));
        assert!(!schedule.kill_due(Duration::from_millis(999)));
        assert!(schedule.poll_due(Duration::from_millis(100)));
        assert!(!schedule.kill_due(Duration::from_millis(100)));
        assert!(schedule.kill_due(Duration::from_secs(1)));
        assert!(!schedule.kill_due(Duration::from_secs(1)));
        let mut overflow = DrainSchedule::new(Duration::MAX);
        assert!(overflow.poll_due(Duration::MAX));
        assert!(!overflow.poll_due(Duration::MAX));
        assert!(overflow.kill_due(Duration::MAX));
        assert!(!overflow.kill_due(Duration::MAX));
    }

    #[test]
    fn driver_retains_errors_and_stops_after_lost_ownership() {
        let kills = Arc::new(AtomicUsize::new(0));
        let mut owner = Owner::new();
        owner
            .start(|| {
                Ok(Fake {
                    kills: kills.clone(),
                    results: VecDeque::from([
                        Err(io::Error::other("temporary poll failure")),
                        Ok(None),
                        Err(io::Error::from_raw_os_error(10)),
                    ]),
                })
            })
            .unwrap();
        let mut driver = DrainDriver {
            owner,
            schedule: DrainSchedule::new(Duration::ZERO),
            can_signal: false,
            first_error: None,
            latest_error: None,
        };
        match driver.step(Duration::ZERO) {
            DrainStep::Pending {
                poll_error,
                kill_error,
            } => {
                assert!(poll_error.is_some());
                assert!(kill_error.is_none());
            }
            _ => panic!("expected pending poll error"),
        }
        assert_eq!(kills.load(Ordering::SeqCst), 0);
        assert!(matches!(
            driver.step(Duration::from_millis(1)),
            DrainStep::Pending { .. }
        ));
        assert_eq!(kills.load(Ordering::SeqCst), 0);
        match driver.step(Duration::from_millis(100)) {
            DrainStep::Pending {
                poll_error,
                kill_error,
            } => {
                assert!(poll_error.is_none());
                assert!(kill_error.is_some());
            }
            _ => panic!("expected pending kill error"),
        }
        assert_eq!(kills.load(Ordering::SeqCst), 1);
        assert!(matches!(
            driver.step(Duration::from_millis(200)),
            DrainStep::Lost
        ));
        assert!(matches!(
            driver.step(Duration::from_secs(10)),
            DrainStep::Lost
        ));
        assert!(driver
            .first_error
            .as_deref()
            .unwrap()
            .contains("temporary poll failure"));
        assert!(driver.latest_error.as_deref().unwrap().starts_with("poll:"));
        assert_eq!(kills.load(Ordering::SeqCst), 1);
        assert!(driver.owner.child.is_some());
    }

    #[test]
    fn driver_retries_on_schedule_and_stops_after_reap() {
        use std::sync::Mutex;

        struct Recorded {
            calls: Arc<Mutex<Vec<&'static str>>>,
            polls: VecDeque<Option<i32>>,
        }
        impl ChildHandle for Recorded {
            type Exit = i32;
            fn terminate(&mut self) -> io::Result<()> {
                self.calls.lock().unwrap().push("kill");
                Ok(())
            }
            fn poll(&mut self) -> io::Result<Option<i32>> {
                self.calls.lock().unwrap().push("poll");
                Ok(self.polls.pop_front().expect("unexpected poll"))
            }
        }
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut owner = Owner::new();
        owner
            .start(|| {
                Ok(Recorded {
                    calls: calls.clone(),
                    polls: VecDeque::from([None, None, None, Some(0)]),
                })
            })
            .unwrap();
        let mut driver = DrainDriver {
            owner,
            schedule: DrainSchedule::new(Duration::ZERO),
            can_signal: false,
            first_error: None,
            latest_error: None,
        };
        assert!(matches!(
            driver.step(Duration::ZERO),
            DrainStep::Pending { .. }
        ));
        assert!(matches!(
            driver.step(Duration::from_millis(999)),
            DrainStep::Pending { .. }
        ));
        assert!(matches!(
            driver.step(Duration::from_millis(1099)),
            DrainStep::Pending { .. }
        ));
        assert!(matches!(
            driver.step(Duration::from_millis(1199)),
            DrainStep::Reaped(0)
        ));
        assert!(matches!(
            driver.step(Duration::from_secs(10)),
            DrainStep::Empty
        ));
        assert_eq!(
            *calls.lock().unwrap(),
            ["poll", "kill", "poll", "poll", "kill", "poll"]
        );
    }

    #[test]
    fn drain_returns_only_after_reap_and_retains_lost_slot() {
        use std::cell::Cell;
        use std::panic::{catch_unwind, AssertUnwindSafe};

        let kills = Arc::new(AtomicUsize::new(0));
        let mut owner = Owner::new();
        owner
            .start(|| {
                Ok(Fake {
                    kills: kills.clone(),
                    results: VecDeque::from([Ok(None), Ok(Some(7))]),
                })
            })
            .unwrap();
        let mut driver = DrainDriver {
            owner,
            schedule: DrainSchedule::new(Duration::ZERO),
            can_signal: false,
            first_error: None,
            latest_error: None,
        };
        let time = Cell::new(Duration::ZERO);
        assert_eq!(
            driver.drain(
                || time.get(),
                || time.set(time.get() + Duration::from_millis(100)),
                |_, _| panic!("unexpected pending report"),
                |_, _| panic!("unexpected ownership loss"),
            ),
            Some(7)
        );
        assert!(driver.owner.child.is_none());

        driver
            .owner
            .start(|| {
                Ok(Fake {
                    kills,
                    results: VecDeque::from([Err(io::Error::from_raw_os_error(10))]),
                })
            })
            .unwrap();
        driver.schedule = DrainSchedule::new(time.get());
        driver.can_signal = false;
        let reports = Cell::new(0);
        let waits = Cell::new(0);
        // Stop the otherwise deliberately non-returning lost-owner loop.
        let stopped = catch_unwind(AssertUnwindSafe(|| {
            driver.drain(
                || time.get(),
                || {
                    waits.set(waits.get() + 1);
                    if waits.get() == 3 {
                        panic!("stop test");
                    }
                },
                |_, _| panic!("unexpected pending report"),
                |first, latest| {
                    assert!(first.unwrap().starts_with("terminate:"));
                    assert!(latest.unwrap().starts_with("poll:"));
                    reports.set(reports.get() + 1);
                },
            );
        }));
        assert!(stopped.is_err());
        assert_eq!(reports.get(), 1);
        assert!(driver.owner.child.is_some());
        assert!(driver.owner.ownership_lost);
    }

    #[test]
    fn drain_reports_pending_once_with_retained_errors() {
        use std::cell::Cell;

        let mut results: VecDeque<io::Result<Option<i32>>> = (0..11).map(|_| Ok(None)).collect();
        results.push_back(Ok(Some(0)));
        let mut owner = Owner::new();
        owner
            .start(|| {
                Ok(Fake {
                    kills: Arc::new(AtomicUsize::new(0)),
                    results,
                })
            })
            .unwrap();
        let mut driver = DrainDriver {
            owner,
            schedule: DrainSchedule::new(Duration::ZERO),
            can_signal: false,
            first_error: None,
            latest_error: None,
        };
        let time = Cell::new(Duration::ZERO);
        let reports = Cell::new(0);
        assert_eq!(
            driver.drain(
                || time.get(),
                || time.set(time.get() + Duration::from_millis(100)),
                |first, latest| {
                    assert_eq!(time.get(), Duration::from_secs(1));
                    assert!(first.unwrap().contains("kill failed"));
                    assert!(latest.unwrap().contains("kill failed"));
                    reports.set(reports.get() + 1);
                },
                |_, _| panic!("unexpected ownership loss"),
            ),
            Some(0)
        );
        assert_eq!(reports.get(), 1);
    }
    impl ChildHandle for Fake {
        type Exit = i32;
        fn terminate(&mut self) -> io::Result<()> {
            self.kills.fetch_add(1, Ordering::SeqCst);
            Err(io::Error::other("kill failed"))
        }
        fn poll(&mut self) -> io::Result<Option<i32>> {
            self.results.pop_front().expect("unexpected poll")
        }
    }

    #[test]
    fn panicking_payload_is_forgotten_and_child_stays_quarantined() {
        struct Payload(Arc<AtomicUsize>);
        impl Drop for Payload {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
                panic!("payload drop panic");
            }
        }
        struct Child {
            calls: Arc<AtomicUsize>,
            payload_drops: Arc<AtomicUsize>,
            panic_on_poll: bool,
        }
        impl ChildHandle for Child {
            type Exit = ();
            fn terminate(&mut self) -> io::Result<()> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                if !self.panic_on_poll {
                    std::panic::panic_any(Payload(self.payload_drops.clone()));
                }
                Ok(())
            }
            fn poll(&mut self) -> io::Result<Option<()>> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                if self.panic_on_poll {
                    std::panic::panic_any(Payload(self.payload_drops.clone()));
                }
                Ok(None)
            }
        }
        for panic_on_poll in [true, false] {
            let calls = Arc::new(AtomicUsize::new(0));
            let payload_drops = Arc::new(AtomicUsize::new(0));
            let mut owner = Owner::new();
            owner
                .start(|| {
                    Ok(Child {
                        calls: calls.clone(),
                        payload_drops: payload_drops.clone(),
                        panic_on_poll,
                    })
                })
                .unwrap();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if panic_on_poll {
                    owner.poll().map(|_| ())
                } else {
                    owner.terminate()
                }
            }));
            assert!(result.unwrap().is_err());
            assert_eq!(payload_drops.load(Ordering::SeqCst), 0);
            assert!(owner.ownership_lost);
            assert!(owner.child.is_some());
            assert!(owner.poll().is_err());
            assert!(owner.retry_terminate().is_err());
            assert_eq!(
                owner.start(|| panic!("must not spawn")).unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn handle_panic_quarantines_slot_and_refuses_further_calls() {
        struct PanickingChild {
            calls: Arc<AtomicUsize>,
            panic_on_poll: bool,
        }
        impl ChildHandle for PanickingChild {
            type Exit = ();
            fn terminate(&mut self) -> io::Result<()> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                assert!(self.panic_on_poll, "terminate panic");
                Ok(())
            }
            fn poll(&mut self) -> io::Result<Option<()>> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                assert!(!self.panic_on_poll, "poll panic");
                Ok(None)
            }
        }
        for panic_on_poll in [true, false] {
            let calls = Arc::new(AtomicUsize::new(0));
            let mut owner = Owner::new();
            owner
                .start(|| {
                    Ok(PanickingChild {
                        calls: calls.clone(),
                        panic_on_poll,
                    })
                })
                .unwrap();
            let error = if panic_on_poll {
                owner.poll().unwrap_err()
            } else {
                owner.terminate().unwrap_err()
            };
            assert!(error.to_string().contains("panicked"));
            assert!(owner.ownership_lost);
            assert!(owner.child.is_some());
            assert!(owner.poll().is_err());
            assert!(owner.retry_terminate().is_err());
            assert_eq!(
                owner.start(|| panic!("must not spawn")).unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn boundary_never_reports_completion_for_an_occupied_slot_and_latches_admission() {
        let kills = Arc::new(AtomicUsize::new(0));
        let mut owner = Owner::new();
        owner
            .start(|| {
                Ok(Fake {
                    kills,
                    results: VecDeque::from([Ok(Some(3))]),
                })
            })
            .unwrap();
        let mut driver = DrainDriver {
            owner,
            schedule: DrainSchedule::new(Duration::ZERO),
            can_signal: false,
            first_error: None,
            latest_error: None,
        };
        assert_eq!(
            try_recover(&mut driver, |_| {}, |_| panic!("unexpected recovery")),
            RecoveryOutcome::Pending
        );
        assert_eq!(
            try_recover(
                &mut driver,
                |_| panic!("operation"),
                |d| {
                    assert!(matches!(d.step(Duration::ZERO), DrainStep::Reaped(3)));
                }
            ),
            RecoveryOutcome::Recovered
        );
        assert!(driver.owner.child.is_none());
        assert!(driver
            .owner
            .start(|| panic!("admission stayed closed"))
            .is_err());
    }

    #[test]
    fn boundary_quarantines_after_recovery_panic_with_owner_retained() {
        let kills = Arc::new(AtomicUsize::new(0));
        let mut owner = Owner::new();
        owner
            .start(|| {
                Ok(Fake {
                    kills: kills.clone(),
                    results: VecDeque::new(),
                })
            })
            .unwrap();
        let mut driver = DrainDriver {
            owner,
            schedule: DrainSchedule::new(Duration::ZERO),
            can_signal: false,
            first_error: None,
            latest_error: None,
        };
        let result = try_recover(&mut driver, |_| panic!("operation"), |_| panic!("recovery"));
        assert_eq!(result, RecoveryOutcome::Quarantined);
        assert!(driver.owner.child.is_some());
        assert_eq!(kills.load(Ordering::SeqCst), 0);
        assert_eq!(
            driver
                .owner
                .start(|| panic!("must not spawn"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Other
        );
    }

    #[test]
    fn caller_can_retain_owner_after_wait_panic_and_rebuild_driver() {
        let kills = Arc::new(AtomicUsize::new(0));
        let mut owner = Owner::new();
        owner
            .start(|| {
                Ok(Fake {
                    kills: kills.clone(),
                    results: VecDeque::from([Ok(None), Ok(None), Ok(Some(7))]),
                })
            })
            .unwrap();
        let mut interrupted = DrainDriver {
            owner,
            schedule: DrainSchedule::new(Duration::ZERO),
            can_signal: false,
            first_error: None,
            latest_error: None,
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            interrupted.drain(
                || Duration::ZERO,
                || panic!("wait failure"),
                |_, _| {},
                |_, _| {},
            );
        }));
        assert!(result.is_err());
        assert!(interrupted.owner.child.is_some());
        assert_eq!(
            interrupted
                .owner
                .start(|| panic!("slot occupied"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::WouldBlock
        );
        let mut recovery = DrainDriver {
            owner: interrupted.owner,
            schedule: DrainSchedule::new(Duration::ZERO),
            can_signal: false,
            first_error: None,
            latest_error: None,
        };
        assert!(matches!(
            recovery.step(Duration::ZERO),
            DrainStep::Pending { .. }
        ));
        assert!(recovery.owner.child.is_some());
        assert!(matches!(
            recovery.step(Duration::from_millis(100)),
            DrainStep::Reaped(7)
        ));
        assert!(recovery.owner.child.is_none());
    }

    #[test]
    fn panic_in_caller_scope_drops_an_occupied_owner() {
        struct PendingChild(Arc<AtomicUsize>);
        impl ChildHandle for PendingChild {
            type Exit = ();
            fn terminate(&mut self) -> io::Result<()> {
                Ok(())
            }
            fn poll(&mut self) -> io::Result<Option<()>> {
                Ok(None)
            }
        }
        impl Drop for PendingChild {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }

        let drops = Arc::new(AtomicUsize::new(0));
        let result = std::panic::catch_unwind({
            let drops = drops.clone();
            move || {
                let mut owner = Owner::new();
                owner.start(|| Ok(PendingChild(drops))).unwrap();
                let mut driver = DrainDriver {
                    owner,
                    schedule: DrainSchedule::new(Duration::ZERO),
                    can_signal: false,
                    first_error: None,
                    latest_error: None,
                };
                driver.drain(
                    || Duration::ZERO,
                    || panic!("callback failed"),
                    |_, _| {},
                    |_, _| {},
                );
            }
        });
        assert!(result.is_err());
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn caller_retains_child_when_cancellation_arrives_inside_spawn() {
        use std::sync::atomic::AtomicBool;

        let cancelled = AtomicBool::new(false);
        let kills = Arc::new(AtomicUsize::new(0));
        let mut owner = Owner::new();
        owner
            .start(|| {
                cancelled.store(true, Ordering::SeqCst);
                Ok(Fake {
                    kills: kills.clone(),
                    results: VecDeque::from([Ok(None), Ok(Some(0))]),
                })
            })
            .unwrap();
        assert!(cancelled.load(Ordering::SeqCst));
        assert!(owner.child.is_some());
        assert!(owner.terminate().is_err());
        assert_eq!(kills.load(Ordering::SeqCst), 1);
        assert_eq!(owner.poll().unwrap(), None);
        assert_eq!(
            owner
                .start(|| panic!("slot must remain occupied"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(owner.poll().unwrap(), Some(0));
    }

    #[test]
    fn failed_cleanup_keeps_slot_until_reaped() {
        let kills = Arc::new(AtomicUsize::new(0));
        let mut owner = Owner::new();
        owner
            .start(|| {
                Ok(Fake {
                    kills: kills.clone(),
                    results: VecDeque::from([
                        Err(io::Error::other("wait failed")),
                        Ok(None),
                        Ok(Some(7)),
                    ]),
                })
            })
            .unwrap();
        assert!(owner.terminate().is_err());
        assert!(owner.terminate().is_ok());
        assert_eq!(kills.load(Ordering::SeqCst), 1);
        assert!(owner.poll().is_err());
        let blocked = owner.start(|| panic!("must not spawn while occupied"));
        assert_eq!(blocked.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(owner.poll().unwrap(), None);
        assert_eq!(owner.poll().unwrap(), Some(7));
        owner
            .start(|| {
                Ok(Fake {
                    kills,
                    results: VecDeque::new(),
                })
            })
            .unwrap();
    }

    #[test]
    fn readiness_panic_recovers_owned_real_child() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        use std::time::Instant;

        let mut owner = Owner::new();
        owner
            .start(|| {
                Command::new("/bin/sh")
                    .args(["-c", "echo unexpected; exec /bin/cat"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()
            })
            .unwrap();
        let mut driver = DrainDriver {
            owner,
            schedule: DrainSchedule::new(Duration::ZERO),
            can_signal: false,
            first_error: None,
            latest_error: None,
        };
        let result = try_recover(
            &mut driver,
            |d| {
                let stdout = d.owner.child.as_mut().unwrap().stdout.take().unwrap();
                let mut line = String::new();
                BufReader::new(stdout).read_line(&mut line).unwrap();
                assert_eq!(line, "ready\n", "injected readiness mismatch");
            },
            |d| {
                d.schedule = DrainSchedule::new(Duration::ZERO);
                d.can_signal = false;
                let start = Instant::now();
                loop {
                    match d.step(start.elapsed()) {
                        DrainStep::Reaped(_) => break,
                        DrainStep::Pending { .. } => {}
                        _ => panic!("lost child ownership"),
                    }
                    assert!(
                        start.elapsed() < Duration::from_secs(5),
                        "child did not reap"
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
            },
        );
        assert_eq!(result, RecoveryOutcome::Recovered);
        assert!(driver.owner.child.is_none());
        assert!(driver
            .owner
            .start(|| panic!("admission stayed closed"))
            .is_err());
    }

    #[test]
    fn caught_clock_panic_retains_and_reaps_a_real_child() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        use std::time::Instant;

        let mut owner = Owner::new();
        owner
            .start(|| {
                Command::new("/bin/sh")
                    .args(["-c", "echo ready; exec /bin/cat"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()
            })
            .unwrap();
        let mut interrupted = DrainDriver {
            owner,
            schedule: DrainSchedule::new(Duration::ZERO),
            can_signal: false,
            first_error: None,
            latest_error: None,
        };
        let mut ready = false;
        let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let stdout = interrupted
                .owner
                .child
                .as_mut()
                .unwrap()
                .stdout
                .take()
                .unwrap();
            let mut line = String::new();
            BufReader::new(stdout).read_line(&mut line).unwrap();
            assert_eq!(line, "ready\n");
            ready = true;
            interrupted.drain(|| panic!("clock failed"), || {}, |_, _| {}, |_, _| {});
        }));
        assert!(failure.is_err());
        assert!(ready, "failure occurred before readiness");
        assert!(interrupted
            .owner
            .child
            .as_mut()
            .unwrap()
            .try_wait()
            .unwrap()
            .is_none());
        assert_eq!(
            interrupted
                .owner
                .start(|| panic!("must not spawn"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::WouldBlock
        );
        let mut recovery = DrainDriver {
            owner: interrupted.owner,
            schedule: DrainSchedule::new(Duration::ZERO),
            can_signal: false,
            first_error: None,
            latest_error: None,
        };
        let start = Instant::now();
        loop {
            match recovery.step(start.elapsed()) {
                DrainStep::Reaped(_) => break,
                DrainStep::Pending { .. } => {}
                _ => panic!("lost real child ownership"),
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "child did not reap"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(recovery.owner.child.is_none());
    }

    #[test]
    fn real_direct_child_is_terminated_and_reaped() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        let mut owner = Owner::new();
        owner
            .start(|| {
                let mut child = Command::new("/bin/sh")
                    .args(["-c", "echo ready; exec /bin/cat"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()?;
                let mut line = String::new();
                BufReader::new(child.stdout.take().expect("stdout pipe")).read_line(&mut line)?;
                if line != "ready\n" {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io::Error::other("child failed readiness"));
                }
                Ok(child)
            })
            .unwrap();
        owner.terminate().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if owner.poll().unwrap().is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "child did not reap");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(owner.child.is_none());
    }

    #[test]
    fn direct_child_kill_does_not_kill_descendant() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }

        // The outer watchdog owns this process group and kills it on every exit.
        let mut descendant = String::new();
        let mut owner = Owner::new();
        owner
            .start(|| {
                let mut child = Command::new("/bin/sh")
                    .args(["-c", "/bin/sleep 30 & echo $!; exec /bin/cat"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()?;
                BufReader::new(child.stdout.take().unwrap()).read_line(&mut descendant)?;
                Ok(child)
            })
            .unwrap();
        let pid: i32 = descendant.trim().parse().unwrap();
        assert!(pid > 1);
        owner.terminate().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while owner.poll().unwrap().is_none() {
            assert!(Instant::now() < deadline, "direct child did not reap");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(unsafe { kill(pid, 0) }, 0, "descendant did not survive");
        assert_eq!(unsafe { kill(pid, 9) }, 0, "descendant cleanup failed");
    }

    #[test]
    fn shutdown_retains_child_across_kill_and_poll_errors() {
        let kills = Arc::new(AtomicUsize::new(0));
        let mut owner = Owner::new();
        owner
            .start(|| {
                Ok(Fake {
                    kills: kills.clone(),
                    results: VecDeque::from([
                        Err(io::Error::other("wait failed")),
                        Ok(None),
                        Ok(Some(0)),
                    ]),
                })
            })
            .unwrap();
        assert!(owner.shutdown_step().is_err());
        assert!(owner.shutdown_step().is_err());
        assert_eq!(owner.shutdown_step().unwrap(), Shutdown::Pending);
        assert!(owner.start(|| panic!("occupied during shutdown")).is_err());
        assert_eq!(owner.shutdown_step().unwrap(), Shutdown::Reaped(0));
        assert_eq!(owner.shutdown_step().unwrap(), Shutdown::Empty);
        assert!(owner.child.is_none());
        assert_eq!(kills.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn termination_retry_is_explicit_and_keeps_slot() {
        let kills = Arc::new(AtomicUsize::new(0));
        let mut owner = Owner::new();
        owner
            .start(|| {
                Ok(Fake {
                    kills: kills.clone(),
                    results: VecDeque::from([Ok(None), Ok(Some(0))]),
                })
            })
            .unwrap();
        assert!(owner.terminate().is_err());
        assert_eq!(owner.poll().unwrap(), None);
        assert_eq!(kills.load(Ordering::SeqCst), 1);
        assert!(owner.retry_terminate().is_err());
        assert_eq!(kills.load(Ordering::SeqCst), 2);
        assert!(owner.start(|| panic!("slot still occupied")).is_err());
        assert_eq!(owner.poll().unwrap(), Some(0));
        assert!(owner.retry_terminate().is_ok());
        assert_eq!(kills.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn failed_spawn_releases_slot() {
        let mut owner = Owner::<Fake>::new();
        assert!(owner
            .start(|| Err(io::Error::other("spawn failed")))
            .is_err());
        assert!(owner.child.is_none());
    }

    #[test]
    fn competing_waiter_keeps_slot_after_echild() {
        use std::process::Command;
        unsafe extern "C" {
            fn probe_reap_child(pid: i32) -> i32;
        }
        let mut owner = Owner::new();
        owner
            .start(|| Command::new("/bin/sh").args(["-c", "exit 0"]).spawn())
            .unwrap();
        let pid = owner.child.as_ref().unwrap().id() as i32;
        assert_eq!(unsafe { probe_reap_child(pid) }, 1);
        assert_eq!(owner.poll().unwrap_err().raw_os_error(), Some(10));
        assert!(owner.retry_terminate().is_err());
        assert!(owner
            .start(|| panic!("lost child must retain slot"))
            .is_err());
    }

    #[test]
    fn echild_permanently_disables_termination_retry() {
        let kills = Arc::new(AtomicUsize::new(0));
        let mut owner = Owner::new();
        owner
            .start(|| {
                Ok(Fake {
                    kills: kills.clone(),
                    results: VecDeque::from([Err(io::Error::from_raw_os_error(10))]),
                })
            })
            .unwrap();
        assert!(owner.poll().is_err());
        assert!(owner.retry_terminate().is_err());
        assert!(owner.terminate().is_err());
        assert!(owner.poll().is_err());
        assert_eq!(kills.load(Ordering::SeqCst), 0);
        assert!(owner.child.is_some());
    }

    // Run separately with SIGCHLD ignored before exec; signal state is process-wide.
    #[test]
    #[ignore]
    fn inherited_ignored_sigchld_observes_wait_outcome() {
        use std::process::Command;
        use std::time::{Duration, Instant};

        unsafe extern "C" {
            fn probe_sigchld_ignored(flags: *mut i32) -> i32;
        }
        let mut flags = 0;
        let ignored = unsafe { probe_sigchld_ignored(&mut flags) };
        eprintln!("SIGCHLD ignored={ignored}, flags={flags:#x}");
        assert_eq!(ignored, 1, "SIGCHLD was not ignored at test entry");

        let mut owner = Owner::new();
        owner
            .start(|| Command::new("/bin/sh").args(["-c", "exit 0"]).spawn())
            .unwrap();
        // Give the short-lived child time to exit before polling. This is not
        // proof of termination; the bounded loop and watchdog remain necessary.
        std::thread::sleep(Duration::from_millis(200));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match owner.poll() {
                Err(error) => {
                    assert_eq!(error.raw_os_error(), Some(10)); // ECHILD on Linux and Darwin
                    eprintln!("wait outcome=ECHILD");
                    assert!(owner
                        .start(|| panic!("lost child must retain slot"))
                        .is_err());
                    break;
                }
                Ok(None) => {}
                Ok(Some(status)) => {
                    eprintln!("wait outcome=status {status}");
                    assert!(status.success());
                    assert!(owner.child.is_none());
                    break;
                }
            }
            assert!(Instant::now() < deadline, "child did not auto-reap");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
