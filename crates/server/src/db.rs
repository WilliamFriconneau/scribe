// SPDX-License-Identifier: AGPL-3.0-only
//! Access to the meta database: a single writer, a pool of WAL readers.
//!
//! Before, a single `Mutex<Store>` served reads and writes: a slow operation
//! (journal replay, import, janitor pass) blocked all others and the watchdog probe.
//! guard. Now:
//! - `lock()` gives the single writer (writes, settings);
//! - `read()` gives a read-only connection from a pool: in WAL mode it never waits for
//!   the writer and never blocks it;
//! - `probe_read()` is used by the watchdog: it touches no store lock.
//!
//! An in-memory database (tests) has no separate reader: `read()` falls back to the writer.

use std::ops::Deref;
use std::sync::{LockResult, Mutex, MutexGuard, TryLockResult};
use std::time::{Duration, Instant};

use arcula_core::Store;

/// Idle readers kept in reserve.
const POOL_MAX: usize = 8;

pub struct Db {
    writer: Mutex<Store>,
    pool: Mutex<Vec<Store>>,
    /// Reader dedicated to the watchdog probe: never shared with requests.
    probe: Mutex<Option<Store>>,
    /// Template to open new readers (a read-only connection).
    seed: Option<Mutex<Store>>,
}

/// Borrowed reader: returned to the pool at the end, or simple access to the writer (in-memory database).
pub enum Reader<'a> {
    Pooled { db: &'a Db, store: Option<Store> },
    Writer(MutexGuard<'a, Store>),
}

impl Deref for Reader<'_> {
    type Target = Store;
    fn deref(&self) -> &Store {
        match self {
            Reader::Pooled { store, .. } => store.as_ref().expect("reader present until drop"),
            Reader::Writer(guard) => guard,
        }
    }
}

impl Drop for Reader<'_> {
    fn drop(&mut self) {
        if let Reader::Pooled { db, store } = self {
            if let Some(store) = store.take() {
                let mut pool = db.pool.lock().unwrap_or_else(|e| e.into_inner());
                if pool.len() < POOL_MAX {
                    pool.push(store);
                }
            }
        }
    }
}

impl Db {
    pub fn new(store: Store) -> Self {
        let seed = store.open_reader().ok().flatten().map(Mutex::new);
        Db { writer: Mutex::new(store), pool: Mutex::new(Vec::new()), probe: Mutex::new(None), seed }
    }

    /// The single writer. Hold it as briefly as possible: no computation nor reading from the
    /// journal under this lock, use `read()`.
    pub fn lock(&self) -> LockResult<MutexGuard<'_, Store>> {
        self.writer.lock()
    }

    pub fn try_lock(&self) -> TryLockResult<MutexGuard<'_, Store>> {
        self.writer.try_lock()
    }

    /// The writer, with bounded wait: `None` if the lock stays taken, the caller then replies
    /// "busy" (503) instead of blocking indefinitely.
    pub fn lock_for(&self, wait: Duration) -> Option<MutexGuard<'_, Store>> {
        let deadline = Instant::now() + wait;
        loop {
            match self.writer.try_lock() {
                Ok(guard) => return Some(guard),
                Err(std::sync::TryLockError::Poisoned(poisoned)) => return Some(poisoned.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) => {
                    if Instant::now() >= deadline {
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        }
    }

    /// A read-only connection: never waits for the writer.
    pub fn read(&self) -> Reader<'_> {
        if self.seed.is_none() {
            return Reader::Writer(self.writer.lock().unwrap_or_else(|e| e.into_inner()));
        }
        let pooled = self.pool.lock().unwrap_or_else(|e| e.into_inner()).pop();
        let store = pooled.or_else(|| self.open_reader());
        match store {
            Some(store) => Reader::Pooled { db: self, store: Some(store) },
            None => Reader::Writer(self.writer.lock().unwrap_or_else(|e| e.into_inner())),
        }
    }

    fn open_reader(&self) -> Option<Store> {
        let seed = self.seed.as_ref()?.lock().unwrap_or_else(|e| e.into_inner());
        seed.open_reader().ok().flatten()
    }

    /// Watchdog probe: a real read on the dedicated reader, without write lock.
    /// Returns the duration; `Err(())` if the database does not answer within `limit`.
    pub fn probe_read(&self, limit: Duration) -> Result<Duration, ()> {
        let started = Instant::now();
        if self.seed.is_none() {
            // In-memory database (tests): no separate reader.
            let guard = self.lock_for(limit).ok_or(())?;
            let _ = guard.accounts();
            return Ok(started.elapsed());
        }
        let mut slot = self.probe.try_lock().map_err(|_| ())?;
        if slot.is_none() {
            *slot = self.open_reader();
        }
        let reader = slot.as_ref().ok_or(())?;
        match reader.accounts() {
            Ok(_) if started.elapsed() <= limit => Ok(started.elapsed()),
            _ => {
                // Suspicious connection: drop it, the next probe opens a fresh one.
                *slot = None;
                Err(())
            }
        }
    }
}
