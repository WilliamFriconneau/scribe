// SPDX-License-Identifier: AGPL-3.0-only
//! Supervision of provider child processes.
//!
//! A process is identified by its pid **and** its start time, because a pid can
//! be reused once the process is gone. The state of an identity is three
//! valued: [`ProcessState::Unknown`] (the system could not tell) is never
//! treated as dead, so nothing is signalled or forgotten on a guess.
//!
//! Each child started by the plugin loader is written to a record directory.
//! At startup [`reap_orphans`] reads it and terminates the children left by a
//! previous server process that is itself gone.
//!
//! The crate forbids `unsafe`, so signals are sent with the system `kill`
//! command and the start time is read from `/proc` (Linux). On other systems
//! every state is `Unknown`, which makes reaping a no-op and never wrong.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::PathBuf;
use std::time::Duration;

/// Identity of a process: pid plus start time (clock ticks since boot).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProcessId {
    pub pid: u32,
    pub start_ticks: u64,
}

/// What is known about a process identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessState {
    /// A process with this pid and this start time exists.
    Alive,
    /// No process has this identity (gone, reused pid, or zombie).
    Dead,
    /// The system could not answer. Never treat this as dead.
    Unknown,
}

/// Extract the start time (field 22) from the content of `/proc/<pid>/stat`
/// together with the one letter process state. The command name is in
/// parentheses and may contain spaces and parentheses, so parsing starts after
/// the last closing one.
pub fn parse_stat(stat: &str) -> Option<(char, u64)> {
    let rest = &stat[stat.rfind(')')? + 1..];
    let mut fields = rest.split_whitespace();
    let state = fields.next()?.chars().next()?;
    // After the name, fields start at number 3 (state); start time is number 22.
    let start = fields.nth(22 - 3 - 1)?.parse().ok()?;
    Some((state, start))
}

/// Read the identity of a live process.
pub fn identify(pid: u32) -> Option<ProcessId> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, start_ticks) = parse_stat(&stat)?;
    Some(ProcessId { pid, start_ticks })
}

/// Current state of a process identity.
pub fn state_of(id: &ProcessId) -> ProcessState {
    if !cfg!(target_os = "linux") {
        return ProcessState::Unknown;
    }
    // If /proc itself is unreadable (not mounted, restricted), nothing can be
    // concluded: a missing entry would then not mean a missing process.
    if std::fs::metadata("/proc/self/stat").is_err() {
        return ProcessState::Unknown;
    }
    match std::fs::read_to_string(format!("/proc/{}/stat", id.pid)) {
        Ok(stat) => match parse_stat(&stat) {
            Some(('Z' | 'X', _)) => ProcessState::Dead,
            Some((_, start)) if start == id.start_ticks => ProcessState::Alive,
            Some(_) => ProcessState::Dead,
            None => ProcessState::Unknown,
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => ProcessState::Dead,
        Err(_) => ProcessState::Unknown,
    }
}

/// One supervised child as written to the record directory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// Plugin name, for reports only.
    pub name: String,
    pub child: ProcessId,
    /// The server process that started the child.
    pub owner: ProcessId,
}

/// Directory of child records. One small JSON file per child.
#[derive(Clone, Debug)]
pub struct RecordDir {
    dir: PathBuf,
}

impl RecordDir {
    pub fn new(dir: impl Into<PathBuf>) -> io::Result<Self> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)?;
        Ok(RecordDir { dir })
    }

    fn path(&self, id: &ProcessId) -> PathBuf {
        self.dir.join(format!("{}-{}.json", id.pid, id.start_ticks))
    }

    /// Write the record of a new child (atomically, with a temporary file).
    pub fn write(&self, record: &Record) -> io::Result<()> {
        let path = self.path(&record.child);
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(record)?)?;
        std::fs::rename(&tmp, &path)
    }

    /// Remove the record of a child that was stopped by its owner.
    pub fn remove(&self, id: &ProcessId) {
        let _ = std::fs::remove_file(self.path(id));
    }

    fn all(&self) -> Vec<(PathBuf, Option<Record>)> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .map(|p| {
                let record = std::fs::read(&p)
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok());
                (p, record)
            })
            .collect()
    }
}

/// Outcome of one reaping pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReapReport {
    /// Orphans that were alive and were terminated.
    pub terminated: Vec<ProcessId>,
    /// Records whose child was already gone; the record was deleted.
    pub already_gone: Vec<ProcessId>,
    /// Records kept because the state could not be determined.
    pub unknown: Vec<ProcessId>,
    /// Records of another server process that is still running (or whose state
    /// is unknown): left alone.
    pub owner_active: Vec<ProcessId>,
    /// Orphans still alive after the termination attempt; record kept.
    pub survivors: Vec<ProcessId>,
    /// Record files that could not be read; left in place.
    pub unreadable: usize,
}

/// Send a signal to a process group (the child leads its own group), falling
/// back to the single process. Returns whether the command succeeded.
async fn signal(pid: u32, name: &str) -> bool {
    for target in [format!("-{pid}"), pid.to_string()] {
        let status = tokio::process::Command::new("kill")
            .args(["-s", name, "--", &target])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await;
        if matches!(status, Ok(s) if s.success()) {
            return true;
        }
    }
    false
}

/// Terminate a process that is verified to be the recorded one: polite signal,
/// wait up to `grace`, then a forced one. The identity is checked again before
/// each signal, so a reused pid is never signalled. Returns true when the
/// process is confirmed gone.
pub async fn terminate(id: &ProcessId, grace: Duration) -> bool {
    if state_of(id) != ProcessState::Alive {
        return state_of(id) == ProcessState::Dead;
    }
    signal(id.pid, "TERM").await;
    let step = Duration::from_millis(25);
    let mut waited = Duration::ZERO;
    while waited < grace {
        if state_of(id) == ProcessState::Dead {
            return true;
        }
        tokio::time::sleep(step).await;
        waited += step;
    }
    if state_of(id) == ProcessState::Alive {
        signal(id.pid, "KILL").await;
        for _ in 0..40 {
            if state_of(id) == ProcessState::Dead {
                return true;
            }
            tokio::time::sleep(step).await;
        }
    }
    state_of(id) == ProcessState::Dead
}

/// Reap the children recorded by previous server processes. Call once at
/// startup, before any plugin is started.
///
/// `me` is the identity of the current server process (see [`identify`]).
pub async fn reap_orphans(dir: &RecordDir, me: &ProcessId, grace: Duration) -> ReapReport {
    let mut report = ReapReport::default();
    for (path, record) in dir.all() {
        let Some(record) = record else {
            report.unreadable += 1;
            continue;
        };
        if record.owner == *me {
            // Started by this very process: not an orphan.
            report.owner_active.push(record.child);
            continue;
        }
        match state_of(&record.owner) {
            ProcessState::Dead => {}
            ProcessState::Alive | ProcessState::Unknown => {
                report.owner_active.push(record.child);
                continue;
            }
        }
        match state_of(&record.child) {
            ProcessState::Dead => {
                let _ = std::fs::remove_file(&path);
                report.already_gone.push(record.child);
            }
            ProcessState::Unknown => report.unknown.push(record.child),
            ProcessState::Alive => {
                if terminate(&record.child, grace).await {
                    let _ = std::fs::remove_file(&path);
                    report.terminated.push(record.child);
                } else {
                    report.survivors.push(record.child);
                }
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_parsing_survives_odd_command_names() {
        // Field n of the line holds the value n, so field 22 (start time) is 22.
        let fields: Vec<String> = (4..=52).map(|n| n.to_string()).collect();
        let stat = format!("123 (a b) c) S {}", fields.join(" "));
        let (state, start) = parse_stat(&stat).unwrap();
        assert_eq!(state, 'S');
        assert_eq!(start, 22);
        assert!(parse_stat("garbage").is_none());
        assert!(parse_stat("1 (x) S 1 2").is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn own_identity_is_alive_and_a_wrong_start_time_is_dead() {
        let me = identify(std::process::id()).expect("own identity");
        assert_eq!(state_of(&me), ProcessState::Alive);
        let reused = ProcessId {
            start_ticks: me.start_ticks + 1,
            ..me
        };
        assert_eq!(state_of(&reused), ProcessState::Dead);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_pid_is_dead() {
        // Pids above the kernel maximum never exist.
        let id = ProcessId {
            pid: u32::MAX - 1,
            start_ticks: 1,
        };
        assert_eq!(state_of(&id), ProcessState::Dead);
    }

    #[test]
    fn records_round_trip_and_are_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = RecordDir::new(tmp.path()).unwrap();
        let record = Record {
            name: "p".into(),
            child: ProcessId {
                pid: 1,
                start_ticks: 2,
            },
            owner: ProcessId {
                pid: 3,
                start_ticks: 4,
            },
        };
        dir.write(&record).unwrap();
        assert_eq!(dir.all().len(), 1);
        assert_eq!(dir.all()[0].1.as_ref(), Some(&record));
        dir.remove(&record.child);
        assert!(dir.all().is_empty());
    }
}
