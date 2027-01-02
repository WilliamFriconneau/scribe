// SPDX-License-Identifier: AGPL-3.0-only
//! Server side of the STDIO memory of a session (#263).
//!
//! [`MemorySession::start`] starts the scoped memory process
//! (`stdio_memory`) outside the agent sandbox and creates two named pipes in a
//! folder the agent can reach. The confined agent is only told to run the
//! relay command of [`MemorySession::entry`], which copies its stdin and
//! stdout to those pipes. Two server threads copy between the pipes and the
//! process. The agent therefore holds a pipe, nothing else: the database path,
//! the account and every other argument stay on the command line of a process
//! it cannot see (the sandbox does not grant `/proc`).
//!
//! One process per session: a second start with the same session id is
//! refused. Dropping or stopping the session kills the process, stops the
//! threads and removes the pipes.
//!
//! # Interface for provider plugins
//!
//! 1. Before starting the provider, call `MemorySession::start` with the data
//!    below, the folder inside the node workspace (it must be writable by the
//!    agent, for example `<workspace>/tmp`) and the session id.
//! 2. Render [`MemorySession::entry`] in the provider's own MCP configuration
//!    (a stdio command entry), written inside the workspace.
//! 3. Add [`MemorySession::sandbox_read_only`] to `LaunchSpec::read_only` so the
//!    relay executable can run inside the sandbox.
//! 4. Keep the session value alive as long as the provider session; drop it at
//!    the end.
//!
//! Nothing else about the memory is given to the provider.

use super::stdio_memory::{McpStdioEntry, Mode, MEMORY_RELAY_ARG, MEMORY_STDIO_ARG};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

/// What to start.
/// Comma separated folder names whose content stays inside them (see
/// [`super::stdio_memory::ScopedMemory::open_walled`]). Unset: no wall.
pub const ENV_WALLED_ROOTS: &str = "ARCULA_BOTS_WALLED_ROOTS";

#[derive(Clone, Debug)]
pub struct MemorySessionSpec {
    /// The server executable (it dispatches the memory and relay modes in `main`).
    pub exe: PathBuf,
    /// Database of the server; given to the memory process only.
    pub db: PathBuf,
    pub account: String,
    /// Space of the bot: root of its perimeter.
    pub space: String,
    pub mode: Mode,
    pub tools: Option<BTreeSet<String>>,
    /// The general folder of the instance (see [`super::stdio_memory::MemoryScope`]).
    pub general: String,
    pub session: String,
    /// Folder reachable by the agent where the two pipes are created.
    pub channel_parent: PathBuf,
    /// Journal file of the calls (outside the workspace).
    pub journal: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("a memory process already runs for this session")]
    Duplicate,
    #[error("invalid session identifier")]
    BadSession,
    #[error("cannot prepare the pipes: {0}")]
    Pipes(String),
    #[error("cannot start the memory process: {0}")]
    Spawn(String),
}

fn live() -> &'static Mutex<BTreeSet<String>> {
    static LIVE: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();
    LIVE.get_or_init(|| Mutex::new(BTreeSet::new()))
}

/// A running memory process and its two pipes.
pub struct MemorySession {
    child: Child,
    dir: PathBuf,
    entry: McpStdioEntry,
    exe: PathBuf,
    session: String,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

fn make_fifo(path: &Path) -> Result<(), SessionError> {
    use rustix::fs::{mknodat, FileType, Mode as FileMode, CWD};
    mknodat(CWD, path, FileType::Fifo, FileMode::from_raw_mode(0o600), 0).map_err(|e| SessionError::Pipes(e.to_string()))
}

/// Open a pipe for reading and writing without blocking: the server then
/// never sees an end of file when the agent side comes and goes.
fn open_nonblocking(path: &Path) -> Result<File, SessionError> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(path)
        .map_err(|e| SessionError::Pipes(e.to_string()))
}

fn wait(file: &File, flag: rustix::event::PollFlags, millis: i64) -> bool {
    use rustix::event::{poll, PollFd};
    use rustix::time::Timespec;
    let mut fds = [PollFd::new(file, flag)];
    let timeout = Timespec { tv_sec: 0, tv_nsec: millis * 1_000_000 };
    poll(&mut fds, Some(&timeout)).is_ok_and(|n| n > 0)
}

/// Agent pipe to the memory process.
fn pump_in(pipe: File, mut child_stdin: std::process::ChildStdin, stop: Arc<AtomicBool>) {
    let mut buffer = [0u8; 8192];
    let mut pipe = pipe;
    while !stop.load(Ordering::Relaxed) {
        if !wait(&pipe, rustix::event::PollFlags::IN, 200) {
            continue;
        }
        match pipe.read(&mut buffer) {
            Ok(0) => {}
            Ok(n) => {
                if child_stdin.write_all(&buffer[..n]).and_then(|()| child_stdin.flush()).is_err() {
                    return;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(_) => return,
        }
    }
}

/// Memory process to the agent pipe. Writes give up when the agent does not
/// read, so that a stalled agent cannot hold the thread forever.
fn pump_out(pipe: File, mut child_stdout: std::process::ChildStdout, stop: Arc<AtomicBool>) {
    let mut buffer = [0u8; 8192];
    let mut pipe = pipe;
    loop {
        let n = match child_stdout.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let mut sent = 0;
        let mut idle = 0;
        while sent < n {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            if !wait(&pipe, rustix::event::PollFlags::OUT, 200) {
                idle += 1;
                if idle > 150 {
                    return;
                }
                continue;
            }
            match pipe.write(&buffer[sent..n]) {
                Ok(written) => sent += written,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => return,
            }
        }
    }
}

impl MemorySession {
    pub fn start(spec: MemorySessionSpec) -> Result<MemorySession, SessionError> {
        let id_ok = !spec.session.is_empty()
            && spec.session.len() <= 64
            && spec.session.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !id_ok {
            return Err(SessionError::BadSession);
        }
        if !live().lock().map_err(|_| SessionError::Duplicate)?.insert(spec.session.clone()) {
            return Err(SessionError::Duplicate);
        }
        match Self::start_inner(&spec) {
            Ok(session) => Ok(session),
            Err(error) => {
                if let Ok(mut set) = live().lock() {
                    set.remove(&spec.session);
                }
                Err(error)
            }
        }
    }

    fn start_inner(spec: &MemorySessionSpec) -> Result<MemorySession, SessionError> {
        let dir = spec.channel_parent.join(format!("scribe-memory-{}", spec.session));
        std::fs::create_dir_all(&dir).map_err(|e| SessionError::Pipes(e.kind().to_string()))?;
        let (inbound, outbound) = (dir.join("in"), dir.join("out"));
        make_fifo(&inbound)?;
        make_fifo(&outbound)?;
        let mut command = Command::new(&spec.exe);
        command
            .arg(MEMORY_STDIO_ARG)
            .args(["--db"])
            .arg(&spec.db)
            .args(["--account", &spec.account, "--space", &spec.space, "--mode", spec.mode.as_str(), "--session", &spec.session])
            .args(["--general", &spec.general])
            .arg("--journal")
            .arg(&spec.journal);
        if let Some(tools) = &spec.tools {
            command.arg("--tools").arg(tools.iter().cloned().collect::<Vec<_>>().join(","));
        }
        if let Ok(walled) = std::env::var(ENV_WALLED_ROOTS) {
            command.args(["--walled", &walled]);
        }
        command.env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = command.spawn().map_err(|e| {
            let _ = std::fs::remove_dir_all(&dir);
            SessionError::Spawn(e.kind().to_string())
        })?;
        let stop = Arc::new(AtomicBool::new(false));
        let stdin = child.stdin.take().ok_or_else(|| SessionError::Spawn("no stdin".into()))?;
        let stdout = child.stdout.take().ok_or_else(|| SessionError::Spawn("no stdout".into()))?;
        let threads = vec![
            std::thread::spawn({
                let (pipe, stop) = (open_nonblocking(&inbound)?, stop.clone());
                move || pump_in(pipe, stdin, stop)
            }),
            std::thread::spawn({
                let (pipe, stop) = (open_nonblocking(&outbound)?, stop.clone());
                move || pump_out(pipe, stdout, stop)
            }),
        ];
        let entry = McpStdioEntry {
            name: "scribe".into(),
            command: spec.exe.clone(),
            args: vec![MEMORY_RELAY_ARG.into(), inbound.to_string_lossy().into_owned(), outbound.to_string_lossy().into_owned()],
            env: BTreeMap::new(),
        };
        Ok(MemorySession { child, dir, entry, exe: spec.exe.clone(), session: spec.session.clone(), stop, threads })
    }

    /// The entry to render in the provider's MCP configuration.
    pub fn entry(&self) -> &McpStdioEntry {
        &self.entry
    }

    /// Path to add to `LaunchSpec::read_only` so the relay can run.
    pub fn sandbox_read_only(&self) -> &Path {
        &self.exe
    }

    /// Whether the memory process is still running.
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Tear the session down: kill the process, stop the threads, remove the pipes.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
        if let Ok(mut set) = live().lock() {
            set.remove(&self.session);
        }
    }
}

impl Drop for MemorySession {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Wait a moment (tests).
pub fn settle(millis: u64) {
    std::thread::sleep(Duration::from_millis(millis));
}
