// SPDX-License-Identifier: AGPL-3.0-only
//! The launcher: turns a command into a confined command.

use super::helper::HELPER_ARG;
use super::policy::{PolicyError, SandboxPolicy};
use crate::bots::memory_guard::{self, MemoryRefusal, NativeMemory};
use crate::bots::provider::supervisor::{self, ProcessId, ProcessState};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};

/// Why a confined command could not be prepared or started.
#[derive(Debug, thiserror::Error)]
pub enum SandboxError {
    #[error("invalid sandbox policy: {0}")]
    Policy(#[from] PolicyError),
    #[error("the workspace {0} is not a directory")]
    Workspace(PathBuf),
    #[error("cannot resolve {0}")]
    Resolve(PathBuf),
    #[error("the sandbox is not available: {0}")]
    Unavailable(String),
    #[error("cannot start the process: {0}")]
    Spawn(String),
    #[error("the provider is refused: {0}")]
    Memory(#[from] MemoryRefusal),
    #[error("cannot prepare the guarded workspace: {0}")]
    Guard(String),
}

/// What to run. Stdio is left to the caller.
#[derive(Clone, Debug, Default)]
pub struct LaunchSpec {
    /// Executable. A bare name is looked up on `PATH` inside the sandbox.
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Extra locations to read, such as the directory of the plugin. They are
    /// checked against the forbidden list like every other grant.
    pub read_only: Vec<PathBuf>,
    /// Names the caller would like to inherit. Only those that the policy also
    /// allows are passed; `None` asks for all that the policy allows.
    pub env_pass: Option<Vec<String>>,
    /// Fixed variables of the manifest (never secrets).
    pub env: BTreeMap<String, String>,
    /// How the provider turns off its own memory features (#266). `None`
    /// means the descriptor does not say; see
    /// [`Launcher::require_native_memory_declaration`].
    pub native_memory: Option<NativeMemory>,
}

/// Starts processes under one policy.
#[derive(Clone, Debug)]
pub struct Launcher {
    policy: SandboxPolicy,
    helper: PathBuf,
    require_declaration: bool,
}

/// Resolve symbolic links of the paths that exist, so that grants and the
/// forbidden list are compared by what they really are.
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

impl Launcher {
    /// A launcher whose helper is the running executable. Use
    /// [`Launcher::with_helper`] where the running executable does not dispatch
    /// to the helper (tests point to the built server binary).
    pub fn new(policy: SandboxPolicy) -> Result<Self, SandboxError> {
        let helper =
            std::env::current_exe().map_err(|e| SandboxError::Unavailable(e.to_string()))?;
        Self::with_helper(policy, helper)
    }

    pub fn with_helper(policy: SandboxPolicy, helper: PathBuf) -> Result<Self, SandboxError> {
        policy.validate()?;
        Ok(Launcher { policy, helper, require_declaration: false })
    }

    /// Refuse every command whose descriptor does not declare how native
    /// memory is disabled (#266). Production launchers of real agent CLIs
    /// switch this on; a descriptor that says memory cannot be disabled is
    /// refused in every case.
    pub fn require_native_memory_declaration(mut self) -> Self {
        self.require_declaration = true;
        self
    }

    pub fn policy(&self) -> &SandboxPolicy {
        &self.policy
    }

    pub fn helper(&self) -> &Path {
        &self.helper
    }

    /// The policy of one launch: symbolic links resolved, extra grants added,
    /// and checked again.
    fn resolved(&self, spec: &LaunchSpec) -> Result<SandboxPolicy, SandboxError> {
        let mut policy = self.policy.clone();
        if !policy.workspace.is_dir() {
            return Err(SandboxError::Workspace(policy.workspace));
        }
        policy.workspace = canonical(&policy.workspace);
        policy.forbidden = policy.forbidden.iter().map(|p| canonical(p)).collect();
        policy.read_only = policy.read_only.iter().map(|p| canonical(p)).collect();
        for extra in &spec.read_only {
            if !extra.is_absolute() {
                return Err(SandboxError::Resolve(extra.clone()));
            }
            policy.read_only.insert(canonical(extra));
        }
        // The environment follows the workspace that was resolved.
        for name in ["HOME", "TMPDIR"] {
            if policy.env_set.get(name)
                == Some(&self.policy.workspace.to_string_lossy().into_owned())
            {
                policy
                    .env_set
                    .insert(name.into(), policy.workspace.to_string_lossy().into_owned());
            }
        }
        if let Some(guard) = &policy.guard {
            for dir in &guard.writable {
                let path = policy.workspace.join(dir);
                std::fs::create_dir_all(&path).map_err(|e| SandboxError::Guard(e.kind().to_string()))?;
                // A symbolic link must not lead the writable area out of the workspace.
                if !canonical(&path).starts_with(&policy.workspace) {
                    return Err(SandboxError::Resolve(path));
                }
            }
            policy.env_set.insert("TMPDIR".into(), policy.workspace.join("tmp").to_string_lossy().into_owned());
        }
        policy.validate()?;
        Ok(policy)
    }

    /// Build the confined command. The caller sets the stdio, then calls
    /// [`Launcher::spawn`].
    pub fn command(&self, spec: &LaunchSpec) -> Result<Command, SandboxError> {
        memory_guard::check_declaration(spec.native_memory.as_ref(), self.require_declaration)?;
        let policy = self.resolved(spec)?;
        let cwd = match &policy.guard {
            Some(guard) => policy.workspace.join(guard.working_dir()),
            None => policy.workspace.clone(),
        };
        let json =
            serde_json::to_string(&policy).map_err(|e| SandboxError::Spawn(e.to_string()))?;
        let mut command = Command::new(&self.helper);
        command
            .arg(HELPER_ARG)
            .arg("run")
            .arg(json)
            .arg(&spec.program)
            .args(&spec.args)
            .current_dir(&cwd)
            .env_clear()
            .kill_on_drop(true)
            // Own process group, so that the whole tree can be signalled.
            .process_group(0);
        for name in &policy.env_allow {
            let asked = spec
                .env_pass
                .as_ref()
                .is_none_or(|names| names.iter().any(|n| n == name));
            if asked {
                if let Some(value) = std::env::var_os(name) {
                    command.env(name, value);
                }
            }
        }
        command.envs(&policy.env_set).envs(&spec.env);
        Ok(command)
    }

    /// Start the command and arm the wall-clock limit: when the process is
    /// still alive at the deadline, its process group is killed.
    pub fn spawn(&self, command: &mut Command) -> Result<Child, SandboxError> {
        let child = command
            .spawn()
            .map_err(|e| SandboxError::Spawn(e.kind().to_string()))?;
        if let Some(id) = child.id().and_then(supervisor::identify) {
            watch_wall_clock(id, self.policy.limits.wall_clock());
        }
        Ok(child)
    }
}

/// Kill the process group of `id` at the deadline, if the process is still the
/// same one. The task ends as soon as the process is gone, and an unknown state
/// is never treated as gone.
pub fn watch_wall_clock(id: ProcessId, limit: Duration) {
    let started = Instant::now();
    tokio::spawn(async move {
        loop {
            let left = limit.saturating_sub(started.elapsed());
            if left.is_zero() {
                break;
            }
            tokio::time::sleep(left.min(Duration::from_millis(250))).await;
            if supervisor::state_of(&id) == ProcessState::Dead {
                return;
            }
        }
        if supervisor::state_of(&id) == ProcessState::Alive {
            kill_group(id.pid);
        }
    });
}

#[cfg(target_os = "linux")]
fn kill_group(pid: u32) {
    use rustix::process::{kill_process_group, Pid, Signal};
    if let Some(pgid) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
        let _ = kill_process_group(pgid, Signal::KILL);
    }
}

#[cfg(not(target_os = "linux"))]
fn kill_group(_pid: u32) {}
