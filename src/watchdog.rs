// Exactly one projector and one dedicated event reader per daemon process.
use serde_json::{Value, json};
use std::{
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};
pub const DEADLINE: u64 = 5000;
pub static PROJECT: Clock = Clock::new();
pub static READ: Clock = Clock::new();
fn tick() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}
pub struct Clock {
    start: AtomicU64,
    slow: AtomicU64,
}
pub struct Guard(&'static Clock);
impl Clock {
    const fn new() -> Self {
        Self {
            start: AtomicU64::new(0),
            slow: AtomicU64::new(0),
        }
    }
    pub fn enter(&'static self) -> Guard {
        self.start.store(tick(), Ordering::Release);
        Guard(self)
    }
    fn age(&self) -> u64 {
        let started = self.start.load(Ordering::Acquire);
        if started == 0 {
            0
        } else {
            tick().saturating_sub(started)
        }
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        if self.0.age() >= DEADLINE {
            self.0.slow.fetch_add(1, Ordering::Relaxed);
        }
        self.0.start.store(0, Ordering::Release);
    }
}
pub fn stalled() -> bool {
    PROJECT.age() >= DEADLINE || READ.age() >= DEADLINE
}
pub fn health() -> Value {
    let write = PROJECT.age();
    let read = READ.age();
    json!({"fatalMs":FATAL,"fatal":!heartbeat_allowed(write.max(read)),"stalled":write>=DEADLINE||read>=DEADLINE,"batchMs":write,"readerMs":read,"deadlineMs":DEADLINE,
 "slowCalls":PROJECT.slow.load(Ordering::Relaxed)+READ.slow.load(Ordering::Relaxed)})
}

const FATAL: u64 = 120000;
fn heartbeat_allowed(age: u64) -> bool {
    age < FATAL
}

#[cfg(target_os = "linux")]
pub fn supervise() -> std::io::Result<()> {
    use std::{
        env,
        os::{
            linux::net::SocketAddrExt,
            unix::{
                ffi::OsStrExt,
                net::{SocketAddr, UnixDatagram},
            },
        },
        time::Duration,
    };
    let Some(path) = env::var_os("NOTIFY_SOCKET") else {
        return Ok(());
    };
    if let Ok(pid) = env::var("WATCHDOG_PID") {
        if pid.parse::<u32>().ok() != Some(std::process::id()) {
            return Ok(());
        }
    }
    let micros = env::var("WATCHDOG_USEC")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let address = if let Some(bytes) = path.as_bytes().strip_prefix(b"@") {
        SocketAddr::from_abstract_name(bytes)?
    } else {
        SocketAddr::from_pathname(path)?
    };
    let socket = UnixDatagram::unbound()?;
    socket.set_nonblocking(true)?;
    socket.send_to_addr(b"READY=1", &address)?;
    if micros > 0 {
        let period = Duration::from_micros((micros / 3).clamp(1000, 1_000_000));
        tokio::spawn(async move {
            loop {
                let age = PROJECT.age().max(READ.age());
                if !heartbeat_allowed(age) {
                    let _ = socket.send_to_addr(
                        b"STATUS=Event log stalled; supervisor recovery required",
                        &address,
                    );
                    return;
                }
                if let Err(e) = socket.send_to_addr(b"WATCHDOG=1", &address) {
                    eprintln!("watchdog notify: {e}");
                }
                tokio::time::sleep(period).await;
            }
        });
    }
    Ok(())
}
#[test]
fn slow_is_not_fatal() {
    assert!(heartbeat_allowed(DEADLINE));
    assert!(heartbeat_allowed(FATAL - 1));
    assert!(!heartbeat_allowed(FATAL));
}
