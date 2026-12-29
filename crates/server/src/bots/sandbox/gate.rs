// SPDX-License-Identifier: AGPL-3.0-only
//! The gate: which providers may start, and under what confinement.
//!
//! The rule of #254: every provider that runs a process is confined, and no
//! provider except the demo one starts when the sandbox is unavailable, unless
//! an administrator sets an explicit override that is written to a journal
//! first. A failure to write the journal refuses the start.

use super::helper::HELPER_ARG;
use super::launcher::{LaunchSpec, Launcher, SandboxError};
use super::policy::SandboxPolicy;
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::process::{Child, Command};

/// Environment variable of the administrator override.
pub const ENV_ALLOW_UNCONFINED: &str = "ARCULA_BOTS_ALLOW_UNCONFINED";

/// Whether the sandbox can be enforced on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Availability {
    Available,
    Unavailable(String),
}

impl Availability {
    pub fn is_available(&self) -> bool {
        matches!(self, Availability::Available)
    }
}

/// Ask the helper to apply every layer to itself. This is the real test: the
/// kernel either enforces the policy or it does not. Blocks for at most a few
/// seconds; call it once and keep the answer.
pub fn probe(helper: &Path) -> Availability {
    if !cfg!(target_os = "linux") {
        return Availability::Unavailable("process confinement needs Linux".into());
    }
    let child = StdCommand::new(helper)
        .arg(HELPER_ARG)
        .arg("probe")
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return Availability::Unavailable(format!("cannot start the helper {}", helper.display()));
    };
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Availability::Available,
            Ok(Some(_)) => {
                let mut text = String::new();
                if let Some(mut err) = child.stderr.take() {
                    let _ = std::io::Read::read_to_string(&mut err, &mut text);
                }
                let text = text.trim();
                return Availability::Unavailable(if text.is_empty() {
                    "the helper refused to confine itself".into()
                } else {
                    text.chars().take(300).collect()
                });
            }
            Ok(None) if started.elapsed() < Duration::from_secs(5) => {
                std::thread::sleep(Duration::from_millis(10))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Availability::Unavailable("the helper did not answer".into());
            }
        }
    }
}

/// What kind of provider asks to start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderKind {
    /// The scripted demo provider: no process, no network, no file.
    Demo,
    /// Any provider that runs a process of its own.
    External,
}

/// The administrator override flag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdminOverride {
    pub allow_unconfined: bool,
}

impl AdminOverride {
    pub fn from_env() -> Self {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let allow_unconfined = lookup(ENV_ALLOW_UNCONFINED).is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        });
        AdminOverride { allow_unconfined }
    }

    pub fn enabled() -> Self {
        AdminOverride {
            allow_unconfined: true,
        }
    }
}

/// One use of the override, as written to the journal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OverrideEntry {
    pub at_unix: u64,
    pub provider: String,
    pub flag: &'static str,
    pub reason: String,
}

/// Where uses of the override are recorded. A failure refuses the start.
pub trait OverrideJournal: Send + Sync {
    fn record(&self, entry: &OverrideEntry) -> Result<(), String>;
}

/// Journal in memory (tests, and callers that forward the entries elsewhere).
#[derive(Debug, Default)]
pub struct MemoryJournal {
    entries: Mutex<Vec<OverrideEntry>>,
}

impl MemoryJournal {
    pub fn entries(&self) -> Vec<OverrideEntry> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl OverrideJournal for MemoryJournal {
    fn record(&self, entry: &OverrideEntry) -> Result<(), String> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(entry.clone());
        Ok(())
    }
}

/// Append-only file, one JSON object per line, flushed to disk before the
/// provider starts.
#[derive(Debug)]
pub struct FileJournal {
    path: PathBuf,
}

impl FileJournal {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        FileJournal { path: path.into() }
    }
}

impl OverrideJournal for FileJournal {
    fn record(&self, entry: &OverrideEntry) -> Result<(), String> {
        let mut line = serde_json::to_string(entry).map_err(|e| e.to_string())?;
        line.push('\n');
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|e| e.kind().to_string())?;
        file.write_all(line.as_bytes())
            .map_err(|e| e.kind().to_string())?;
        file.sync_all().map_err(|e| e.kind().to_string())
    }
}

/// How a provider's processes are started.
#[derive(Clone, Debug)]
pub enum Confinement {
    /// The provider runs no process (the demo provider).
    InProcess,
    /// Every process is confined by the launcher.
    Sandboxed(Box<Launcher>),
    /// An administrator accepted to run without a sandbox; the decision was
    /// journaled. Only [`Confinement::decide`] creates this value.
    Unconfined(UnconfinedGrant),
}

/// Proof that the override was recorded.
#[derive(Clone, Debug)]
pub struct UnconfinedGrant {
    _recorded: (),
}

impl Confinement {
    /// Decide how a provider may start.
    ///
    /// - the demo provider needs none;
    /// - an external provider is sandboxed when `availability` says so;
    /// - otherwise it is refused, unless the override flag is set and the
    ///   journal accepted the entry.
    pub fn decide(
        provider: &str,
        kind: ProviderKind,
        policy: SandboxPolicy,
        helper: PathBuf,
        availability: &Availability,
        admin: AdminOverride,
        journal: &dyn OverrideJournal,
    ) -> Result<Confinement, SandboxError> {
        if kind == ProviderKind::Demo {
            return Ok(Confinement::InProcess);
        }
        match availability {
            Availability::Available => Ok(Confinement::Sandboxed(Box::new(Launcher::with_helper(
                policy, helper,
            )?))),
            Availability::Unavailable(reason) => {
                if !admin.allow_unconfined {
                    return Err(SandboxError::Unavailable(format!(
                        "{reason}; provider `{provider}` is refused (an administrator can set {ENV_ALLOW_UNCONFINED})"
                    )));
                }
                let entry = OverrideEntry {
                    at_unix: SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0),
                    provider: provider.to_string(),
                    flag: ENV_ALLOW_UNCONFINED,
                    reason: reason.clone(),
                };
                journal.record(&entry).map_err(|e| {
                    SandboxError::Unavailable(format!(
                        "the override could not be journaled ({e}); provider `{provider}` is refused"
                    ))
                })?;
                tracing::warn!(provider, reason = %reason, "provider starts WITHOUT a sandbox by administrator override");
                Ok(Confinement::Unconfined(UnconfinedGrant { _recorded: () }))
            }
        }
    }

    /// Build the command for one process.
    pub fn command(&self, spec: &LaunchSpec, cwd: &Path) -> Result<Command, SandboxError> {
        match self {
            Confinement::Sandboxed(launcher) => launcher.command(spec),
            Confinement::InProcess => Err(SandboxError::Unavailable(
                "an in-process provider has no process to start".into(),
            )),
            Confinement::Unconfined(_) => {
                crate::bots::memory_guard::check_declaration(spec.native_memory.as_ref(), false)?;
                let mut command = Command::new(&spec.program);
                command
                    .args(&spec.args)
                    .current_dir(cwd)
                    .env_clear()
                    .kill_on_drop(true)
                    .process_group(0);
                let names: Vec<String> = match &spec.env_pass {
                    Some(names) => names.clone(),
                    None => super::policy::DEFAULT_ENV_ALLOW
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                };
                for name in names {
                    if let Ok(value) = std::env::var(&name) {
                        command.env(name, value);
                    }
                }
                command.envs(&spec.env);
                Ok(command)
            }
        }
    }

    /// Start a command built by [`Confinement::command`].
    pub fn spawn(&self, command: &mut Command) -> Result<Child, SandboxError> {
        match self {
            Confinement::Sandboxed(launcher) => launcher.spawn(command),
            _ => command
                .spawn()
                .map_err(|e| SandboxError::Spawn(e.kind().to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Failing;
    impl OverrideJournal for Failing {
        fn record(&self, _: &OverrideEntry) -> Result<(), String> {
            Err("disk full".into())
        }
    }

    fn decide(
        kind: ProviderKind,
        availability: Availability,
        admin: AdminOverride,
        journal: &dyn OverrideJournal,
    ) -> Result<Confinement, SandboxError> {
        Confinement::decide(
            "acme",
            kind,
            SandboxPolicy::new("/tmp"),
            PathBuf::from("/nonexistent"),
            &availability,
            admin,
            journal,
        )
    }

    fn missing() -> Availability {
        Availability::Unavailable("no Landlock".into())
    }

    #[test]
    fn demo_needs_no_sandbox() {
        let journal = MemoryJournal::default();
        let c = decide(
            ProviderKind::Demo,
            missing(),
            AdminOverride::default(),
            &journal,
        )
        .unwrap();
        assert!(matches!(c, Confinement::InProcess));
        assert!(journal.entries().is_empty());
    }

    #[test]
    fn external_provider_is_sandboxed_when_available() {
        let journal = MemoryJournal::default();
        let c = decide(
            ProviderKind::External,
            Availability::Available,
            AdminOverride::default(),
            &journal,
        )
        .unwrap();
        assert!(matches!(c, Confinement::Sandboxed(_)));
    }

    #[test]
    fn external_provider_is_refused_without_sandbox() {
        let journal = MemoryJournal::default();
        let e = decide(
            ProviderKind::External,
            missing(),
            AdminOverride::default(),
            &journal,
        )
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("no Landlock") && e.contains(ENV_ALLOW_UNCONFINED),
            "{e}"
        );
        assert!(journal.entries().is_empty());
    }

    #[test]
    fn override_is_journaled_before_it_applies() {
        let journal = MemoryJournal::default();
        let c = decide(
            ProviderKind::External,
            missing(),
            AdminOverride::enabled(),
            &journal,
        )
        .unwrap();
        assert!(matches!(c, Confinement::Unconfined(_)));
        let entries = journal.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].provider, "acme");
        assert_eq!(entries[0].flag, ENV_ALLOW_UNCONFINED);
        assert!(entries[0].reason.contains("no Landlock"));
    }

    #[test]
    fn override_is_refused_when_the_journal_fails() {
        let e = decide(
            ProviderKind::External,
            missing(),
            AdminOverride::enabled(),
            &Failing,
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("journaled"), "{e}");
    }

    #[test]
    fn override_is_not_needed_and_not_recorded_when_the_sandbox_works() {
        let journal = MemoryJournal::default();
        decide(
            ProviderKind::External,
            Availability::Available,
            AdminOverride::enabled(),
            &journal,
        )
        .unwrap();
        assert!(journal.entries().is_empty());
    }

    #[test]
    fn override_flag_parsing() {
        let with = |v: Option<&'static str>| {
            AdminOverride::from_lookup(|n| {
                assert_eq!(n, ENV_ALLOW_UNCONFINED);
                v.map(str::to_string)
            })
        };
        assert!(!with(None).allow_unconfined);
        assert!(!with(Some("0")).allow_unconfined);
        assert!(!with(Some("")).allow_unconfined);
        assert!(with(Some(" TRUE ")).allow_unconfined);
        assert!(with(Some("1")).allow_unconfined);
    }

    #[test]
    fn file_journal_appends_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("override.jsonl");
        let journal = FileJournal::new(&path);
        let entry = OverrideEntry {
            at_unix: 1,
            provider: "a".into(),
            flag: ENV_ALLOW_UNCONFINED,
            reason: "r".into(),
        };
        journal.record(&entry).unwrap();
        journal.record(&entry).unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.lines().all(|l| l.contains("\"provider\":\"a\"")));
    }

    #[test]
    fn probe_reports_a_missing_helper() {
        let a = probe(Path::new("/nonexistent/helper"));
        assert!(matches!(a, Availability::Unavailable(_)));
    }
}
