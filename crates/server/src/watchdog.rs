//! Built-in watchdog: the service proves to systemd that it really works.
//!
//! Under `Type=notify` with `WatchdogSec=`, systemd kills and restarts the process if it stops
//! sending `WATCHDOG=1`. Here the heartbeat is sent only if a real probe succeeds:
//! a read on a dedicated database reader completes in less than 5 s (heartbeat cut after 2 consecutive failures) (without any
//! store lock: a slow writer does not cut the heartbeat) and the async executor still runs.
//! The delay stays strict: no tolerance for background work nor host load.
//! Without `NOTIFY_SOCKET` (tests, manual launch), everything is inert.

#[cfg(unix)]
use std::os::unix::net::UnixDatagram;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::db::Db;
use axum::{extract::Request, middleware::Next, response::Response};

const NEVER: u64 = u64::MAX;
/// Maximum probe read duration.
pub const LOCK_LIMIT: Duration = Duration::from_secs(5);
/// Consecutive read failures before cutting the heartbeat (one occasional slow disk must
/// not kill the service; a frozen executor cuts immediately).
pub const READ_FAILS_MAX: u64 = 2;
/// Maximum age of the last async executor turn before cutting the heartbeat.
pub const RUNTIME_LIMIT: Duration = Duration::from_secs(5);

static ENABLED: AtomicBool = AtomicBool::new(false);
static LAST_BEAT: AtomicU64 = AtomicU64::new(NEVER);
static LAST_RUNTIME: AtomicU64 = AtomicU64::new(NEVER);
static LOCK_WAIT_MS: AtomicU64 = AtomicU64::new(0);
static FAILURES: AtomicU64 = AtomicU64::new(0);
static READ_STREAK: AtomicU64 = AtomicU64::new(0);
static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
fn now_ms() -> u64 {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    ORIGIN.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn age_ms(stamp: &AtomicU64) -> Option<u64> {
    match stamp.load(Ordering::Relaxed) {
        NEVER => None,
        at => Some(now_ms().saturating_sub(at)),
    }
}

/// Why the probe refused to beat.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Read,
    Runtime,
}

/// Real probe: database read on a dedicated reader (no store lock) and live async
/// executor. Returns the read duration.
pub fn probe(db: &Db, read_limit: Duration, runtime_limit: Duration) -> Result<Duration, Failure> {
    let waited = db.probe_read(read_limit).map_err(|()| Failure::Read)?;
    if age_ms(&LAST_RUNTIME).is_some_and(|age| age > runtime_limit.as_millis() as u64) {
        return Err(Failure::Runtime);
    }
    Ok(waited)
}

/// Sends a message to the systemd notification socket (`@` = abstract space, Linux).
#[cfg(unix)]
pub fn notify_to(socket: &str, message: &str) -> std::io::Result<()> {
    let datagram = UnixDatagram::unbound()?;
    if let Some(name) = socket.strip_prefix('@') {
        #[cfg(target_os = "linux")]
        {
            use std::os::linux::net::SocketAddrExt;
            let address = std::os::unix::net::SocketAddr::from_abstract_name(name.as_bytes())?;
            datagram.send_to_addr(message.as_bytes(), &address)?;
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = name;
            return Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
        }
    } else {
        datagram.send_to(message.as_bytes(), socket)?;
    }
    Ok(())
}

/// Without systemd (macOS, Windows) there is nothing to notify.
#[cfg(not(unix))]
pub fn notify_to(_socket: &str, _message: &str) -> std::io::Result<()> {
    Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
}

fn notify(message: &str) {
    if let Ok(socket) = std::env::var("NOTIFY_SOCKET") {
        let _ = notify_to(&socket, message);
    }
}

/// `READY=1` after opening the ports (`Type=notify` unit).
pub fn ready() {
    notify("READY=1");
}

/// One beat: probe then `WATCHDOG=1` only if it succeeds. `true` if beat.
fn verdict(result: &Result<Duration, Failure>, streak: &AtomicU64) -> bool {
    match result {
        Ok(waited) => {
            streak.store(0, Ordering::Relaxed);
            LOCK_WAIT_MS.store(waited.as_millis() as u64, Ordering::Relaxed);
            true
        }
        Err(Failure::Read) => {
            FAILURES.fetch_add(1, Ordering::Relaxed);
            let count = streak.fetch_add(1, Ordering::Relaxed) + 1;
            eprintln!("watchdog: lecture de sonde trop lente ({count} de suite)");
            count < READ_FAILS_MAX
        }
        Err(Failure::Runtime) => {
            FAILURES.fetch_add(1, Ordering::Relaxed);
            eprintln!("watchdog: executeur async fige, battement coupe");
            false
        }
    }
}

pub fn beat_once(db: &Db, socket: Option<&str>, read_limit: Duration) -> bool {
    let beat = verdict(&probe(db, read_limit, RUNTIME_LIMIT), &READ_STREAK);
    if beat {
        LAST_BEAT.store(now_ms(), Ordering::Relaxed);
        if let Some(socket) = socket {
            let _ = notify_to(socket, "WATCHDOG=1");
        }
    }
    beat
}

/// Starts the heartbeat if systemd armed the watchdog (`WATCHDOG_USEC`).
/// The thread runs outside the async executor, so it survives its starvation.
pub fn start(store: Arc<Db>) -> bool {
    let Some(micros) = std::env::var("WATCHDOG_USEC").ok().and_then(|v| v.parse::<u64>().ok()) else {
        return false;
    };
    if let Ok(pid) = std::env::var("WATCHDOG_PID") {
        if pid.parse::<u32>().ok() != Some(std::process::id()) {
            return false;
        }
    }
    let Ok(socket) = std::env::var("NOTIFY_SOCKET") else {
        return false;
    };
    let every = Duration::from_micros(micros / 3).max(Duration::from_secs(1));
    ENABLED.store(true, Ordering::Relaxed);
    let _ = std::thread::Builder::new().name("watchdog".into()).spawn(move || loop {
        beat_once(&store, Some(&socket), LOCK_LIMIT);
        std::thread::sleep(every);
    });
    true
}

/// Async task that timestamps each executor turn; the probe cuts the heartbeat if it goes silent.
pub fn spawn_runtime_tick() {
    LAST_RUNTIME.store(now_ms(), Ordering::Relaxed);
    tokio::spawn(async {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            LAST_RUNTIME.store(now_ms(), Ordering::Relaxed);
        }
    });
}

/// Counts requests in progress (queue seen from outside).
pub async fn track(request: Request, next: Next) -> Response {
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            IN_FLIGHT.fetch_sub(1, Ordering::Relaxed);
        }
    }
    IN_FLIGHT.fetch_add(1, Ordering::Relaxed);
    let _guard = Guard;
    next.run(request).await
}

/// Detailed state for `/healthz`: never a lock, only counters.
pub fn report() -> serde_json::Value {
    serde_json::json!({
        "armed": ENABLED.load(Ordering::Relaxed),
        "last_beat_age_ms": age_ms(&LAST_BEAT),
        "store_lock_wait_ms": LOCK_WAIT_MS.load(Ordering::Relaxed),
        "runtime_tick_age_ms": age_ms(&LAST_RUNTIME),
        "probe_failures": FAILURES.load(Ordering::Relaxed),
        "requests_in_flight": IN_FLIGHT.load(Ordering::Relaxed),
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn receiver() -> (UnixDatagram, String) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "wd-{}-{}.sock",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_file(&path);
        let socket = UnixDatagram::bind(&path).unwrap();
        socket.set_read_timeout(Some(Duration::from_millis(1500))).unwrap();
        (socket, path.to_string_lossy().into_owned())
    }

    #[test]
    fn a_healthy_store_sends_the_heartbeat() {
        let db = Db::new(arcula_core::Store::in_memory().unwrap());
        let (socket, path) = receiver();
        assert!(beat_once(&db, Some(&path), Duration::from_millis(200)));
        let mut buffer = [0u8; 32];
        let size = socket.recv(&mut buffer).unwrap();
        assert_eq!(&buffer[..size], b"WATCHDOG=1");
        let _ = std::fs::remove_file(path);
    }

    /// A writer holding its lock for a long time (background work, import) no longer cuts the
    /// heartbeat: the probe reads on its own reader and takes no store lock.
    #[test]
    fn a_long_write_lock_does_not_cut_the_heartbeat() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Db::new(arcula_core::Store::open(dir.path().join("m.db")).unwrap()));
        let (socket, path) = receiver();
        let held = db.clone();
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _guard = held.lock().unwrap();
            locked_tx.send(()).unwrap();
            let _ = release_rx.recv();
        });
        locked_rx.recv().unwrap();
        assert!(beat_once(&db, Some(&path), Duration::from_millis(500)));
        let mut buffer = [0u8; 32];
        let size = socket.recv(&mut buffer).unwrap();
        assert_eq!(&buffer[..size], b"WATCHDOG=1");
        release_tx.send(()).unwrap();
        holder.join().unwrap();
        let _ = std::fs::remove_file(path);
    }

    /// An isolated slow read is tolerated; two in a row cut the heartbeat; a frozen
    /// executor cuts immediately.
    #[test]
    fn two_stalled_reads_in_a_row_cut_the_heartbeat() {
        let streak = AtomicU64::new(0);
        assert!(verdict(&Err(Failure::Read), &streak));
        assert!(!verdict(&Err(Failure::Read), &streak));
        assert!(verdict(&Ok(Duration::from_millis(1)), &streak));
        assert!(verdict(&Err(Failure::Read), &streak), "la serie repart a zero apres un succes");
        assert!(!verdict(&Err(Failure::Runtime), &AtomicU64::new(0)));
    }

    #[test]
    fn the_report_never_takes_a_lock() {
        let value = report();
        assert!(value.get("requests_in_flight").is_some());
        assert!(value.get("last_beat_age_ms").is_some());
    }
}

