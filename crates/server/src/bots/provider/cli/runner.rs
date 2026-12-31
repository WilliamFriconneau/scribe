// SPDX-License-Identifier: AGPL-3.0-only
//! The provider that drives an agent CLI: one confined process per session.
//!
//! This is the same kind of provider as the plugins of `provider::plugin`
//! (supervised child process, bounded lines, timeouts, restart policy), except
//! that the program is an agent CLI that already speaks its own line protocol,
//! so there is no adapter program in between: the [`Dialect`] of the CLI turns
//! its lines into the normalized events inside the server, and the process is
//! started through the sandbox of #254.
//!
//! What this layer adds to a plain plugin:
//! - the version probe and policy (#256) before the first start;
//! - a staged session directory with the credentials copied in and a
//!   refreshed token copied back (see [`super::stage`]);
//! - the MCP file of the session in the format of the CLI;
//! - a spending cap per session, from the cost the CLI reports.

use super::dialect::{
    Dialect, Parsed, ParserCtx, Plan, PlanCtx, StartInfo, Startup, StreamParser, CREDENTIAL_MISSING,
    OVER_BUDGET, UNAUTHENTICATED,
};
use super::mcp::{McpConfig, McpServerSpec, McpSource, StaticMcp};
use super::stage::{missing_credentials, CredentialSource, Staged};
use super::version::{check, PolicyMode, Verdict, Version};
use crate::bots::memory_guard::{
    check_declaration, check_probe, FileGuardJournal, GuardJournal, ProbeReport, RootKind,
    RunContext, RunFailure, RunGuard, WatchRoot, WriteGuard,
};
use crate::bots::memory_session::{MemorySession, MemorySessionSpec};
use crate::bots::provider::plugin::{LineError, LineReader, RestartPolicy};
use crate::bots::stdio_memory::Mode;
use crate::bots::provider::supervisor::{self, ProcessId, Record, RecordDir};
use crate::bots::provider::{
    BoxFuture, CancelToken, Emitter, ErrorCode, Event, Flow, Limits, Provider, ProviderError,
    Redactor, Session, SessionRequest, StopReason, Turn, TurnPermit, TurnSlot, UsageMeter,
    UsageReport, UserMessage, TURN_CHANNEL_CAPACITY,
};
use crate::bots::sandbox::{
    Confinement, LaunchSpec, NetworkPolicy, ResourceLimits, SandboxError, SandboxPolicy,
};
use serde_json::Value;
use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout};
use tokio::sync::{mpsc, oneshot, OnceCell, OwnedSemaphorePermit, Semaphore};

/// Prefixes of start-up failures (the turn-time ones are in `dialect`).
pub const SANDBOX_UNAVAILABLE: &str = "sandbox_unavailable";
pub const VERSION_REFUSED: &str = "version_refused";
pub const MODEL_UNAVAILABLE: &str = "model_unavailable";
pub const EXECUTABLE_UNAVAILABLE: &str = "executable_unavailable";
pub const NATIVE_MEMORY: &str = "native_memory";
/// Code of a run that kept something outside Scribe memory (#266).
pub const MEMORY_OUTSIDE_SCRIBE: &str = "memory_outside_scribe";

/// Timeouts and sizes. Durations are in milliseconds where they are fields of
/// the settings stored by the server.
#[derive(Clone, Debug)]
pub struct CliLimits {
    pub start_timeout: Duration,
    /// Longest silence during a turn (a long tool run is silent too).
    pub idle_timeout: Duration,
    pub turn_timeout: Duration,
    pub write_timeout: Duration,
    pub cancel_grace: Duration,
    pub shutdown_grace: Duration,
    pub probe_timeout: Duration,
    pub max_line_bytes: usize,
    pub max_input_bytes: usize,
    pub max_sessions: usize,
}

impl Default for CliLimits {
    fn default() -> Self {
        CliLimits {
            start_timeout: Duration::from_secs(30),
            idle_timeout: Duration::from_secs(300),
            turn_timeout: Duration::from_secs(1800),
            write_timeout: Duration::from_secs(5),
            cancel_grace: Duration::from_secs(5),
            shutdown_grace: Duration::from_secs(3),
            probe_timeout: Duration::from_secs(15),
            max_line_bytes: 1024 * 1024,
            max_input_bytes: 256 * 1024,
            max_sessions: 4,
        }
    }
}

/// The sandbox policy that suits an agent CLI: the node workspace with the
/// write guard on (explicitly: it is not on by default), HTTPS and name
/// resolution only, and limits that leave room for a JavaScript runtime and a
/// headless browser (large address space reservations). No proxy variable is passed.
pub fn recommended_policy(workspace: impl Into<PathBuf>) -> SandboxPolicy {
    let mut ports = std::collections::BTreeSet::new();
    ports.insert(443);
    SandboxPolicy::new(workspace)
        // #266: the workspace root is read only; the agent writes `work/` and `tmp/`.
        .with_write_guard(WriteGuard::default())
        .with_network(NetworkPolicy::Tcp {
            ports,
            allow_udp: true,
        })
        .with_limits(ResourceLimits {
            cpu_seconds: 4 * 3600,
            // RLIMIT_AS caps address space, not resident memory. The headless
            // browser needs at least 128 GiB of address space (#370); keep a
            // large margin without relaxing any other isolation.
            memory_bytes: 256 * 1024 * 1024 * 1024,
            max_processes: 1024,
            max_file_bytes: 256 * 1024 * 1024,
            max_open_files: 4096,
            wall_clock_ms: 8 * 3600 * 1000,
        })
}

/// The scoped memory of a bot (#263): what the server needs to start one
/// STDIO memory process per session, outside the sandbox.
#[derive(Clone, Debug)]
pub struct MemoryBinding {
    /// The server executable (it dispatches the memory and relay modes).
    pub exe: PathBuf,
    /// Database of the server; handed to the memory process only.
    pub db: PathBuf,
    pub account: String,
    /// Space of the bot: root of its perimeter.
    pub space: String,
    pub mode: Mode,
    pub tools: Option<BTreeSet<String>>,
    /// The general folder of the instance, where a bot files what is beyond it.
    pub general: String,
    /// Journal file of the memory calls, outside the workspace.
    pub journal: PathBuf,
}

/// Everything the server decides about one provider.
#[derive(Clone, Debug)]
pub struct CliSettings {
    /// Name in the provider registry (`Provider::name`).
    pub name: String,
    /// Absolute path, or a bare name looked up on `PATH`.
    pub executable: PathBuf,
    /// Extra read-only grants (the install prefix of the program).
    pub read_only: Vec<PathBuf>,
    /// The node workspace. Session directories are created inside it.
    pub workspace: PathBuf,
    pub credentials: Option<CredentialSource>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Spending cap of one session, in US dollars.
    pub budget_usd: Option<f64>,
    pub tools: Option<Vec<String>>,
    pub version_mode: PolicyMode,
    pub limits: CliLimits,
    pub restart: RestartPolicy,
    /// The memory process of the bot. `None` starts the agent with no memory
    /// tool at all (provider tests).
    pub memory: Option<MemoryBinding>,
    /// Where the scanner puts note-like files it finds (outside the workspace).
    pub quarantine: PathBuf,
}

impl CliSettings {
    pub fn new(name: &str, executable: impl Into<PathBuf>, workspace: impl Into<PathBuf>) -> Self {
        let workspace = workspace.into();
        let quarantine = workspace.with_file_name(format!(
            "{}.quarantine",
            workspace.file_name().map_or_else(|| "workspace".into(), |n| n.to_string_lossy())
        ));
        CliSettings {
            name: name.to_string(),
            executable: executable.into(),
            read_only: Vec::new(),
            workspace,
            credentials: None,
            model: None,
            effort: None,
            budget_usd: None,
            tools: None,
            version_mode: PolicyMode::Warn,
            limits: CliLimits::default(),
            restart: RestartPolicy::default(),
            memory: None,
            quarantine,
        }
    }
}

/// What the version probe found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionReport {
    pub found: Version,
    pub verdict: Verdict,
}

/// A start-up failure, with the class a caller can act on.
#[derive(Debug)]
enum StartError {
    Sandbox(String),
    Executable(String),
    Version(String),
    Credential(String),
    Model(String),
    Budget(String),
    /// The provider cannot turn its native memory off (#266).
    Memory(String),
    Other(String),
}

impl StartError {
    fn into_provider(self) -> ProviderError {
        match self {
            StartError::Sandbox(m) => {
                ProviderError::Unavailable(format!("{SANDBOX_UNAVAILABLE}: {m}"))
            }
            StartError::Executable(m) => {
                ProviderError::Unavailable(format!("{EXECUTABLE_UNAVAILABLE}: {m}"))
            }
            StartError::Version(m) => ProviderError::Refused(format!("{VERSION_REFUSED}: {m}")),
            StartError::Credential(m) => {
                ProviderError::Refused(format!("{CREDENTIAL_MISSING}: {m}"))
            }
            StartError::Model(m) => ProviderError::Unavailable(format!("{MODEL_UNAVAILABLE}: {m}")),
            StartError::Budget(m) => ProviderError::Refused(format!("{OVER_BUDGET}: {m}")),
            StartError::Memory(m) => ProviderError::Refused(format!("{NATIVE_MEMORY}: {m}")),
            StartError::Other(m) => ProviderError::Unavailable(m),
        }
    }
}

fn from_sandbox(error: SandboxError) -> StartError {
    match error {
        SandboxError::Spawn(m) => StartError::Executable(m),
        SandboxError::Memory(m) => StartError::Memory(m.to_string()),
        other => StartError::Sandbox(other.to_string()),
    }
}

/// Failures of the program inside a sliding window (the plugin policy).
struct FailureLog {
    policy: RestartPolicy,
    failures: VecDeque<Instant>,
}

impl FailureLog {
    fn record(&mut self) {
        self.failures.push_back(Instant::now());
    }

    fn reset(&mut self) {
        self.failures.clear();
    }

    fn allow(&mut self) -> Result<Duration, ()> {
        let window = Duration::from_millis(self.policy.window_ms);
        while self.failures.front().is_some_and(|t| t.elapsed() > window) {
            self.failures.pop_front();
        }
        if self.failures.len() > self.policy.max_restarts {
            return Err(());
        }
        Ok(Duration::from_millis(self.policy.backoff_ms) * self.failures.len() as u32)
    }
}

struct Shared {
    dialect: Arc<dyn Dialect>,
    settings: CliSettings,
    confinement: Confinement,
    redactor: Arc<dyn Redactor>,
    event_limits: Limits,
    mcp: Arc<dyn McpSource>,
    records: Option<RecordDir>,
    owner: Option<ProcessId>,
    failures: Mutex<FailureLog>,
    sessions: Arc<Semaphore>,
    version: OnceCell<VersionReport>,
    guard_journal: Arc<dyn GuardJournal>,
}

/// A provider that runs an agent CLI.
pub struct CliProvider {
    shared: Arc<Shared>,
}

impl CliProvider {
    /// Build a provider. `confinement` comes from [`Confinement::decide`]: a
    /// provider that is refused by the sandbox gate cannot be built.
    pub fn new(
        dialect: Arc<dyn Dialect>,
        settings: CliSettings,
        confinement: Confinement,
        redactor: Arc<dyn Redactor>,
    ) -> Self {
        let failures = FailureLog {
            policy: settings.restart.clone(),
            failures: VecDeque::new(),
        };
        let sessions = Arc::new(Semaphore::new(settings.limits.max_sessions.max(1)));
        let guard_journal: Arc<dyn GuardJournal> =
            Arc::new(FileGuardJournal::new(settings.quarantine.join("guard-journal.jsonl")));
        let limits = Limits {
            max_turn_duration: settings.limits.turn_timeout,
            ..Limits::default()
        };
        CliProvider {
            shared: Arc::new(Shared {
                dialect,
                settings,
                confinement,
                redactor,
                event_limits: limits,
                mcp: Arc::new(StaticMcp::default()),
                records: None,
                owner: supervisor::identify(std::process::id()),
                failures: Mutex::new(failures),
                sessions,
                version: OnceCell::new(),
                guard_journal,
            }),
        }
    }

    fn edit(mut self, f: impl FnOnce(&mut Shared)) -> Self {
        if let Some(shared) = Arc::get_mut(&mut self.shared) {
            f(shared);
        }
        self
    }

    /// Where the MCP servers of each session come from (see [`super::mcp`]).
    pub fn with_mcp_source(self, source: Arc<dyn McpSource>) -> Self {
        self.edit(|s| s.mcp = source)
    }

    /// Record children so that a later server process can reap orphans.
    pub fn with_records(self, records: RecordDir) -> Self {
        self.edit(|s| s.records = Some(records))
    }

    /// Where the findings of the memory scanner are journaled.
    pub fn with_guard_journal(self, journal: Arc<dyn GuardJournal>) -> Self {
        self.edit(|s| s.guard_journal = journal)
    }

    pub fn with_event_limits(self, limits: Limits) -> Self {
        self.edit(|s| s.event_limits = limits)
    }

    pub fn settings(&self) -> &CliSettings {
        &self.shared.settings
    }

    /// Run `--version` in the sandbox, once, and apply the version policy.
    /// A refused version is an error; a newer one only logs a warning.
    pub async fn probe_version(&self) -> Result<VersionReport, ProviderError> {
        self.shared.probe().await.map_err(StartError::into_provider)
    }

    /// Start a session and return the concrete type (it also reports cost).
    pub async fn open(&self, request: SessionRequest) -> Result<CliSession, ProviderError> {
        self.shared
            .open(request)
            .await
            .map_err(StartError::into_provider)
    }
}

impl Provider for CliProvider {
    fn name(&self) -> &str {
        &self.shared.settings.name
    }

    fn redactor(&self) -> Arc<dyn Redactor> {
        self.shared.redactor.clone()
    }

    fn start_session(
        &self,
        request: SessionRequest,
    ) -> BoxFuture<'_, Result<Box<dyn Session>, ProviderError>> {
        Box::pin(async move {
            let session = self.open(request).await?;
            Ok(Box::new(session) as Box<dyn Session>)
        })
    }
}

/// Per-request choices, read from `SessionRequest::options`. A request can
/// narrow what the settings allow, never widen it: the budget can only go down.
#[derive(Clone, Debug, Default)]
struct RequestOptions {
    tools: Option<Vec<String>>,
    effort: Option<String>,
    budget_usd: Option<f64>,
    /// `plan`: the bot only reads. The tools are clamped to the read-only ones of the program and no
    /// registry MCP server is attached, whatever else is asked for.
    mode: Option<String>,
}

fn request_options(options: &Value) -> RequestOptions {
    RequestOptions {
        tools: options.get("tools").and_then(Value::as_array).map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        }),
        effort: options
            .get("effort")
            .and_then(Value::as_str)
            .map(str::to_string),
        budget_usd: options.get("budget_usd").and_then(Value::as_f64),
        mode: options.get("mode").and_then(Value::as_str).map(str::to_string),
    }
}

/// The tools a session may use. A plan bot never gets more than the read-only tools of its
/// program: what it asks for is cut down to them, and it gets them all when it asks for nothing.
pub fn clamp_tools(mode: Option<&str>, requested: Option<Vec<String>>, read_only: &[&str]) -> Option<Vec<String>> {
    if mode != Some("plan") {
        return requested;
    }
    let builtin = |tool: &str| tool.split('(').next().unwrap_or(tool).trim().to_string();
    Some(match requested {
        Some(list) => list.into_iter().filter(|tool| read_only.iter().any(|ok| *ok == builtin(tool))).collect(),
        None => read_only.iter().map(|tool| tool.to_string()).collect(),
    })
}

/// Where a tool's install prefix is: the directory of the program, of its
/// resolved path, and the `node_modules` tree that holds it, if any.
fn program_grants(program: &Path) -> Vec<PathBuf> {
    let mut grants = Vec::new();
    if !program.is_absolute() {
        return grants;
    }
    let mut add = |p: PathBuf| {
        if !grants.contains(&p) {
            grants.push(p);
        }
    };
    if let Some(parent) = program.parent() {
        add(parent.to_path_buf());
    }
    if let Ok(real) = std::fs::canonicalize(program) {
        if let Some(parent) = real.parent() {
            add(parent.to_path_buf());
        }
        let mut cursor = real.as_path();
        while let Some(parent) = cursor.parent() {
            if parent.file_name().is_some_and(|n| n == "node_modules") {
                add(parent.to_path_buf());
                break;
            }
            cursor = parent;
        }
    }
    grants
}

impl Shared {
    fn failure_log(&self) -> std::sync::MutexGuard<'_, FailureLog> {
        self.failures.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn launch_spec(
        &self,
        plan_args: Vec<String>,
        env: std::collections::BTreeMap<String, String>,
        extra_read_only: &[PathBuf],
    ) -> LaunchSpec {
        let mut read_only = self.settings.read_only.clone();
        read_only.extend(program_grants(&self.settings.executable));
        read_only.extend(
            self.dialect
                .system_read_only()
                .iter()
                .map(PathBuf::from)
                .filter(|p| p.exists()),
        );
        read_only.extend(extra_read_only.iter().cloned());
        LaunchSpec {
            native_memory: Some(self.dialect.native_memory()),
            program: self.settings.executable.clone(),
            args: plan_args,
            read_only,
            env_pass: Some(
                ["PATH", "LANG", "LC_ALL", "TZ"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
            ),
            env,
        }
    }

    /// Start a command. A program that was only just written to disk can be
    /// "busy" for a moment (another thread holds a copy of its descriptor
    /// between `fork` and `exec`), so that one error is retried a few times.
    async fn spawn_retrying(&self, cmd: &mut tokio::process::Command) -> Result<Child, StartError> {
        let mut attempts = 0;
        loop {
            match self.confinement.spawn(cmd) {
                Ok(child) => return Ok(child),
                Err(SandboxError::Spawn(m)) if m.contains("busy") && attempts < 5 => {
                    attempts += 1;
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
                Err(e) => return Err(from_sandbox(e)),
            }
        }
    }

    /// Run the program to completion with a bounded output (probes).
    async fn run_once(&self, args: Vec<String>) -> Result<(bool, String), StartError> {
        let spec = self.launch_spec(args, Default::default(), &[]);
        let mut cmd = self
            .confinement
            .command(&spec, &self.settings.workspace)
            .map_err(from_sandbox)?;
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = self.spawn_retrying(&mut cmd).await?;
        let mut stdout = child.stdout.take();
        let mut stderr = child.stderr.take();
        let read = async {
            let mut out = Vec::new();
            let mut err = Vec::new();
            if let Some(s) = stdout.as_mut() {
                let _ = s.take(8192).read_to_end(&mut out).await;
            }
            if let Some(s) = stderr.as_mut() {
                let _ = s.take(2048).read_to_end(&mut err).await;
            }
            let status = child.wait().await;
            (status, out, err)
        };
        match tokio::time::timeout(self.settings.limits.probe_timeout, read).await {
            Ok((status, out, err)) => {
                let ok = status.map(|s| s.success()).unwrap_or(false);
                let mut text = String::from_utf8_lossy(&out).into_owned();
                if text.trim().is_empty() {
                    text = String::from_utf8_lossy(&err).into_owned();
                }
                Ok((ok, text))
            }
            Err(_) => Err(StartError::Other("the version probe timed out".into())),
        }
    }

    async fn probe(&self) -> Result<VersionReport, StartError> {
        let report = self
            .version
            .get_or_try_init(|| async {
                let (ok, text) = self.run_once(vec!["--version".into()]).await?;
                classify_exit(ok, &text)?;
                let found = Version::find(&text).ok_or_else(|| {
                    StartError::Version("the program did not print a version".into())
                })?;
                // The version probe cannot tell whether native memory is off, so
                // it passes `None`; the declaration itself is checked (#266).
                check_probe(
                    &self.dialect.native_memory(),
                    &ProbeReport {
                        version: found.to_string(),
                        memory_disabled: None,
                    },
                )
                .map_err(|e| StartError::Memory(e.to_string()))?;
                let verdict = check(found, self.dialect.range(), self.settings.version_mode);
                if let Verdict::Newer { tested } = &verdict {
                    tracing::warn!(
                        provider = %self.settings.name, found = %found, tested = %tested,
                        "agent CLI is newer than the last tested version; starting anyway"
                    );
                }
                Ok::<_, StartError>(VersionReport { found, verdict })
            })
            .await?
            .clone();
        if let Verdict::Refused(why) = &report.verdict {
            return Err(StartError::Version(why.clone()));
        }
        Ok(report)
    }

    async fn open(self: &Arc<Self>, request: SessionRequest) -> Result<CliSession, StartError> {
        let permit = self
            .sessions
            .clone()
            .try_acquire_owned()
            .map_err(|_| StartError::Other("too many sessions".into()))?;
        check_declaration(Some(&self.dialect.native_memory()), true)
            .map_err(|e| StartError::Memory(e.to_string()))?;
        self.probe().await?;

        let needed = &self.dialect.credential_files()[..1];
        let missing = missing_credentials(self.settings.credentials.as_ref(), needed);
        if !missing.is_empty() {
            return Err(StartError::Credential(format!(
                "no {} in the credential location of provider `{}`",
                missing.join(", "),
                self.settings.name
            )));
        }

        let options = request_options(&request.options);
        let budget = match (self.settings.budget_usd, options.budget_usd) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let uuid = uuid::Uuid::new_v4().to_string();
        let mut mcp: McpConfig = self.mcp.servers_for(&uuid).map_err(StartError::Other)?;
        let plan_mode = options.mode.as_deref() == Some("plan");
        if plan_mode {
            // A plan bot has no registry MCP server: they can write and send.
            mcp.servers.clear();
        }
        // One memory process per session, outside the sandbox (#263). The agent
        // is only given the relay command of the entry, which holds two pipes
        // created in `tmp/`.
        let memory = match &self.settings.memory {
            Some(binding) => {
                let session = MemorySession::start(MemorySessionSpec {
                    exe: binding.exe.clone(),
                    db: binding.db.clone(),
                    account: binding.account.clone(),
                    space: binding.space.clone(),
                    mode: binding.mode,
                    tools: binding.tools.clone(),
                    general: binding.general.clone(),
                    session: uuid.clone(),
                    channel_parent: self.settings.workspace.join("tmp"),
                    journal: binding.journal.clone(),
                })
                .map_err(|e| StartError::Other(format!("cannot start the memory process: {e}")))?;
                let entry = session.entry();
                mcp.servers.push(McpServerSpec {
                    name: entry.name.clone(),
                    command: entry.command.to_string_lossy().into_owned(),
                    args: entry.args.clone(),
                    env: entry.env.clone(),
                });
                Some(session)
            }
            None => None,
        };
        mcp.validate()
            .map_err(|e| StartError::Other(e.to_string()))?;
        let staged = Staged::create(
            &self.settings.workspace,
            &uuid,
            self.settings.credentials.as_ref(),
            self.dialect.credential_files(),
            self.dialect.refreshed_files(),
        )
        .map_err(|e| StartError::Other(format!("cannot prepare the session directory: {}", e.kind())))?;
        let run_guard = Arc::new(RunGuard::begin(
            vec![
                WatchRoot {
                    path: self.settings.workspace.clone(),
                    kind: RootKind::Workspace,
                },
                // The home directory of the agent is watched for native
                // memory files; package and toolchain caches are ignored by
                // the scanner (#370).
                WatchRoot {
                    path: staged.dirs.home.clone(),
                    kind: RootKind::Native,
                },
            ],
            Some(0),
            WriteGuard::default(),
            self.settings.quarantine.clone(),
            RunContext {
                node: self.settings.name.clone(),
                session: uuid.clone(),
            },
        ));

        let cost = Arc::new(Mutex::new(0.0_f64));
        let meter = UsageMeter::new();
        let model = request.model.clone().or_else(|| self.settings.model.clone());
        let mut runner = Runner {
            shared: self.clone(),
            uuid,
            system: request.system,
            model,
            effort: options.effort.or_else(|| self.settings.effort.clone()),
            tools: clamp_tools(options.mode.as_deref(), options.tools.or_else(|| self.settings.tools.clone()), self.dialect.read_only_tools()),
            budget,
            mcp,
            staged,
            memory,
            run_guard,
            proc: None,
            prompted: false,
            turn_seq: 0,
            meter: meter.clone(),
            cost: cost.clone(),
            _permit: permit,
        };
        if let Err(e) = runner.start().await {
            runner.staged.remove_config();
            return Err(e);
        }
        let (cmd_tx, cmd_rx) = mpsc::channel(4);
        tokio::spawn(runner.run(cmd_rx));
        Ok(CliSession {
            shared: self.clone(),
            cmd_tx,
            meter,
            cost,
            slot: TurnSlot::new(),
        })
    }
}

/// Tell apart a program that does not exist, a sandbox that refused, and a
/// program that failed.
fn classify_exit(ok: bool, text: &str) -> Result<(), StartError> {
    if ok {
        return Ok(());
    }
    if text.contains("cannot start the program") {
        return Err(StartError::Executable(first_line(text)));
    }
    if text.starts_with("sandbox:") {
        return Err(StartError::Sandbox(first_line(text)));
    }
    Err(StartError::Other(format!(
        "the program failed: {}",
        first_line(text)
    )))
}

fn first_line(text: &str) -> String {
    text.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("no output")
        .chars()
        .take(300)
        .collect()
}

/// A running child with its pipes and the parser of its output.
struct Proc {
    child: Child,
    stdin: ChildStdin,
    lines: LineReader<ChildStdout>,
    id: Option<ProcessId>,
    parser: Box<dyn StreamParser>,
    stderr_tail: Arc<Mutex<String>>,
}

impl Proc {
    fn tail(&self) -> String {
        self.stderr_tail
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// Keep the last bytes of standard error for the error messages.
fn watch_stderr(mut stderr: ChildStderr, tail: Arc<Mutex<String>>) {
    tokio::spawn(async move {
        let mut buf = [0u8; 1024];
        while let Ok(n) = stderr.read(&mut buf).await {
            if n == 0 {
                break;
            }
            let mut text = tail.lock().unwrap_or_else(|e| e.into_inner());
            text.push_str(&String::from_utf8_lossy(&buf[..n]));
            if text.len() > 2048 {
                let mut cut = text.len() - 2048;
                while !text.is_char_boundary(cut) {
                    cut += 1;
                }
                text.drain(..cut);
            }
        }
    });
}

async fn write_bytes(stdin: &mut ChildStdin, bytes: &[u8], timeout: Duration) -> Result<(), String> {
    let write = async {
        stdin.write_all(bytes).await?;
        stdin.flush().await
    };
    match tokio::time::timeout(timeout, write).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(format!("write failed: {}", e.kind())),
        Err(_) => Err("write timed out".into()),
    }
}

/// Stop a process: close its input (both agents exit on end of input), then
/// signal the verified process group, then reap the child.
async fn stop(shared: &Shared, mut proc: Proc, grace: Duration) {
    drop(proc.stdin);
    let exited = tokio::time::timeout(grace, proc.child.wait()).await.is_ok();
    if !exited {
        if let Some(id) = &proc.id {
            supervisor::terminate(id, grace).await;
        }
        let _ = proc.child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(2), proc.child.wait()).await;
    }
    if let (Some(records), Some(id)) = (&shared.records, &proc.id) {
        records.remove(id);
    }
}

enum Cmd {
    Send {
        text: String,
        tx: mpsc::Sender<Event>,
        cancel: CancelToken,
        permit: TurnPermit,
    },
    Close(oneshot::Sender<()>),
}

/// A conversation with an agent CLI.
pub struct CliSession {
    shared: Arc<Shared>,
    cmd_tx: mpsc::Sender<Cmd>,
    meter: UsageMeter,
    cost: Arc<Mutex<f64>>,
    slot: TurnSlot,
}

impl CliSession {
    /// Cost reported by the program so far, in US dollars (an estimate of the
    /// CLI, not a bill).
    pub fn cost_usd(&self) -> f64 {
        *self.cost.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Session for CliSession {
    fn send(&self, message: UserMessage) -> BoxFuture<'_, Result<Turn, ProviderError>> {
        Box::pin(async move {
            if message.text.len() > self.shared.settings.limits.max_input_bytes {
                return Err(ProviderError::Refused("message is too long".into()));
            }
            let (permit, cancel) = self.slot.begin()?;
            let (tx, rx) = mpsc::channel(TURN_CHANNEL_CAPACITY);
            self.cmd_tx
                .send(Cmd::Send {
                    text: message.text,
                    tx,
                    cancel: cancel.clone(),
                    permit,
                })
                .await
                .map_err(|_| ProviderError::Closed)?;
            Ok(Turn::new(rx, cancel))
        })
    }

    fn cancel(&self) -> BoxFuture<'_, Result<(), ProviderError>> {
        Box::pin(async move {
            self.slot.cancel();
            Ok(())
        })
    }

    fn usage(&self) -> UsageReport {
        self.meter.report()
    }

    fn close(self: Box<Self>) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let (done_tx, done_rx) = oneshot::channel();
            if self.cmd_tx.send(Cmd::Close(done_tx)).await.is_ok() {
                let wait = self.shared.settings.limits.shutdown_grace * 4 + Duration::from_secs(2);
                let _ = tokio::time::timeout(wait, done_rx).await;
            }
        })
    }
}

/// Owns the process of one session and runs its turns one after the other.
struct Runner {
    shared: Arc<Shared>,
    uuid: String,
    system: String,
    model: Option<String>,
    effort: Option<String>,
    tools: Option<Vec<String>>,
    budget: Option<f64>,
    mcp: McpConfig,
    staged: Staged,
    /// The memory process of the session; dropped (killed) at the end.
    memory: Option<MemorySession>,
    run_guard: Arc<RunGuard>,
    proc: Option<Proc>,
    /// A prompt was written at least once: a restart resumes the conversation.
    prompted: bool,
    turn_seq: u64,
    meter: UsageMeter,
    cost: Arc<Mutex<f64>>,
    _permit: OwnedSemaphorePermit,
}

enum Health {
    Good,
    Bad,
}

impl Runner {
    fn spent(&self) -> f64 {
        *self.cost.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn remaining(&self) -> Option<f64> {
        self.budget.map(|b| b - self.spent())
    }

    async fn start(&mut self) -> Result<(), StartError> {
        let shared = self.shared.clone();
        let pause = shared.failure_log().allow().map_err(|_| {
            StartError::Other("the program failed too often recently; start refused".into())
        })?;
        if !pause.is_zero() {
            tokio::time::sleep(pause).await;
        }
        let remaining = self.remaining();
        if remaining.is_some_and(|r| r <= 0.0) {
            return Err(StartError::Budget("the session budget is used up".into()));
        }
        let plan: Plan = shared
            .dialect
            .plan(&PlanCtx {
                session_uuid: &self.uuid,
                resume: self.prompted,
                system: &self.system,
                model: self.model.as_deref(),
                effort: self.effort.as_deref(),
                budget_usd: remaining,
                tools: self.tools.as_deref(),
                mcp: &self.mcp,
                dirs: &self.staged.dirs,
            })
            .map_err(StartError::Other)?;
        self.staged
            .write_files(&plan.files)
            .map_err(|e| StartError::Other(format!("cannot write the session files: {}", e.kind())))?;

        let extra: Vec<PathBuf> = self
            .memory
            .as_ref()
            .map(|m| vec![m.sandbox_read_only().to_path_buf()])
            .unwrap_or_default();
        let spec = shared.launch_spec(plan.args, plan.env, &extra);
        let mut cmd = shared
            .confinement
            .command(&spec, &self.staged.dirs.work)
            .map_err(from_sandbox)?;
        cmd.current_dir(&self.staged.dirs.work)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = shared.spawn_retrying(&mut cmd).await.inspect_err(|_| self.fail())?;
        let id = child.id().and_then(supervisor::identify);
        if let (Some(records), Some(owner), Some(child_id)) = (&shared.records, shared.owner, id) {
            let _ = records.write(&Record {
                name: shared.settings.name.clone(),
                child: child_id,
                owner,
            });
        }
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(StartError::Other("process pipes are missing".into()));
        };
        let tail = Arc::new(Mutex::new(String::new()));
        watch_stderr(stderr, tail.clone());
        let mut proc = Proc {
            child,
            stdin,
            lines: LineReader::new(stdout),
            id,
            parser: shared.dialect.parser_with(&ParserCtx {
                cwd: &self.staged.dirs.work,
                model: self.model.as_deref(),
                effort: self.effort.as_deref(),
                mcp: &self.mcp,
            }),
            stderr_tail: tail,
        };
        let outcome = tokio::time::timeout(
            shared.settings.limits.start_timeout,
            self.handshake(&mut proc),
        )
        .await;
        let failure = match outcome {
            Ok(Ok(info)) => match self.check_model(&info) {
                Ok(()) => {
                    self.proc = Some(proc);
                    return Ok(());
                }
                Err(e) => e,
            },
            Ok(Err(e)) => e,
            Err(_) => StartError::Other("the program did not become ready in time".into()),
        };
        stop(&shared, proc, Duration::from_millis(300)).await;
        self.fail();
        Err(failure)
    }

    fn fail(&self) {
        self.shared.failure_log().record();
    }

    fn check_model(&self, info: &StartInfo) -> Result<(), StartError> {
        let (Some(asked), Some(model_info)) = (&self.model, &info.model) else {
            if self.model.is_some() && self.shared.dialect.startup_line().is_some() {
                return Err(StartError::Model(
                    "the agent resolved no model (is the credential for this provider valid?)".into(),
                ));
            }
            return Ok(());
        };
        let ok = model_info == asked || (!asked.contains('/') && model_info.ends_with(&format!("/{asked}")));
        if ok {
            Ok(())
        } else {
            Err(StartError::Model(format!(
                "asked for {asked}, the agent resolved {model_info}"
            )))
        }
    }

    async fn handshake(&self, proc: &mut Proc) -> Result<StartInfo, StartError> {
        let limits = &self.shared.settings.limits;
        if let Some(line) = self.shared.dialect.startup_line() {
            write_bytes(&mut proc.stdin, &line, limits.write_timeout)
                .await
                .map_err(StartError::Other)?;
            loop {
                match proc.lines.next_line(limits.max_line_bytes).await {
                    Ok(Some(raw)) => match proc.parser.startup(&raw) {
                        Startup::Pending => {
                            if let Some(next) = proc.parser.startup_next() {
                                write_bytes(&mut proc.stdin, &next, limits.write_timeout)
                                    .await
                                    .map_err(StartError::Other)?;
                            }
                        }
                        Startup::Ready(info) => return Ok(info),
                        Startup::Failed(why) => {
                            return Err(StartError::Other(self.shared.redactor.redact(&why)))
                        }
                    },
                    Ok(None) => return Err(self.exited(proc).await),
                    Err(LineError::TooLong) => {
                        return Err(StartError::Other("a start-up line is too long".into()))
                    }
                    Err(LineError::Io(e)) => {
                        return Err(StartError::Other(format!("read failed: {}", e.kind())))
                    }
                }
            }
        }
        Ok(StartInfo::default())
    }

    /// The program ended before it answered: say why, as precisely as we can.
    async fn exited(&self, proc: &mut Proc) -> StartError {
        let _ = tokio::time::timeout(Duration::from_millis(500), proc.child.wait()).await;
        let tail = self.shared.redactor.redact(&proc.tail());
        match classify_exit(false, tail.trim_start()) {
            Err(e @ (StartError::Executable(_) | StartError::Sandbox(_))) => e,
            _ => StartError::Other(format!(
                "the program exited during start-up: {}",
                first_line(&tail)
            )),
        }
    }

    async fn run(mut self, mut rx: mpsc::Receiver<Cmd>) {
        while let Some(cmd) = rx.recv().await {
            match cmd {
                Cmd::Send {
                    text,
                    tx,
                    cancel,
                    permit,
                } => {
                    self.turn(text, tx, cancel).await;
                    drop(permit);
                }
                Cmd::Close(done) => {
                    self.shutdown().await;
                    let _ = done.send(());
                    return;
                }
            }
        }
        self.shutdown().await;
    }

    async fn shutdown(&mut self) {
        if let Some(proc) = self.proc.take() {
            let grace = self.shared.settings.limits.shutdown_grace;
            stop(&self.shared, proc, grace).await;
        }
        self.sync_credentials();
        // One last look before the session directory goes away.
        if let Some(failure) = self.scan().await {
            tracing::warn!(provider = %self.shared.settings.name, failure = %failure, "memory scan failed at the end of the session");
        }
        self.staged.remove_config();
        self.memory.take();
    }

    /// Compare the workspace with the snapshot taken before the session. A
    /// finding is acted on by the scanner (quarantine, restore) and journaled.
    async fn scan(&self) -> Option<String> {
        let guard = self.run_guard.clone();
        let journal = self.shared.guard_journal.clone();
        let _ = std::fs::create_dir_all(&self.shared.settings.quarantine);
        let result = tokio::task::spawn_blocking(move || guard.check(journal.as_ref())).await;
        match result {
            Ok(Ok(())) => None,
            Ok(Err(RunFailure { code, message, violations })) => {
                let kinds: Vec<&str> = violations.iter().map(|v| v.code).collect();
                Some(format!("{code}: {message} ({})", kinds.join(", ")))
            }
            Err(_) => Some(format!("{MEMORY_OUTSIDE_SCRIBE}: the scan could not run")),
        }
    }

    /// End a turn: the scanner runs first, and a finding replaces whatever
    /// the agent said last, so a run that kept a note outside Scribe fails
    /// with a normal error event. Returns true when it did.
    async fn finish(&self, out: &mut Emitter, terminal: Event) -> bool {
        match self.scan().await {
            Some(failure) => {
                out.terminate(Event::error(ErrorCode::Provider, failure, false)).await;
                true
            }
            None => {
                out.terminate(terminal).await;
                false
            }
        }
    }

    fn sync_credentials(&mut self) {
        for outcome in self.staged.sync_back() {
            match outcome {
                super::stage::SyncOutcome::Updated(name) => {
                    tracing::info!(provider = %self.shared.settings.name, file = %name, "refreshed credential file stored");
                }
                super::stage::SyncOutcome::Rejected(name, why) => {
                    tracing::warn!(provider = %self.shared.settings.name, file = %name, %why, "credential file not stored");
                }
                super::stage::SyncOutcome::Unchanged => {}
            }
        }
    }

    async fn turn(&mut self, text: String, tx: mpsc::Sender<Event>, cancel: CancelToken) {
        let shared = self.shared.clone();
        let mut out = Emitter::new(
            tx,
            shared.event_limits.clone(),
            shared.redactor.clone(),
            self.meter.clone(),
        );
        if self.remaining().is_some_and(|r| r <= 0.0) {
            out.terminate(Event::error(
                ErrorCode::Limit,
                format!("{OVER_BUDGET}: the session budget is used up"),
                false,
            ))
            .await;
            return;
        }
        if let Some(memory) = self.memory.as_mut() {
            if !memory.is_running() {
                out.terminate(Event::error(
                    ErrorCode::Unavailable,
                    "the memory process of this session stopped",
                    false,
                ))
                .await;
                return;
            }
        }
        if self.proc.is_none() {
            if let Err(e) = self.start().await {
                let error = e.into_provider();
                out.terminate(Event::error(ErrorCode::Unavailable, error.to_string(), true))
                    .await;
                return;
            }
        }
        self.turn_seq += 1;
        let Some(mut proc) = self.proc.take() else {
            return;
        };
        self.prompted = true;
        let health = self.drive(&mut proc, &text, &cancel, &mut out).await;
        match health {
            Health::Good => {
                shared.failure_log().reset();
                self.proc = Some(proc);
                self.sync_credentials();
            }
            Health::Bad => {
                self.fail();
                stop(&shared, proc, Duration::from_millis(300)).await;
            }
        }
        out.close().await;
    }

    async fn drive(
        &mut self,
        proc: &mut Proc,
        text: &str,
        cancel: &CancelToken,
        out: &mut Emitter,
    ) -> Health {
        let shared = self.shared.clone();
        let limits = &shared.settings.limits;
        let turn = self.turn_seq;
        let line = match proc.parser.prompt_line(turn, text) {
            Some(line) => line,
            None => shared.dialect.prompt_line(turn, text),
        };
        if let Err(e) = write_bytes(&mut proc.stdin, &line, limits.write_timeout).await {
            self.finish(out, Event::error(ErrorCode::Unavailable, e, true)).await;
            return Health::Bad;
        }
        let deadline = Instant::now() + limits.turn_timeout;
        let mut cancel_sent: Option<Instant> = None;
        let mut budget_stop = false;

        loop {
            let wait = match cancel_sent {
                Some(at) => limits.cancel_grace.saturating_sub(at.elapsed()),
                None => limits
                    .idle_timeout
                    .min(deadline.saturating_duration_since(Instant::now())),
            };
            enum Step {
                Cancel,
                Timeout,
                Line(Result<Option<Vec<u8>>, LineError>),
            }
            let step = tokio::select! {
                biased;
                _ = cancel.cancelled(), if cancel_sent.is_none() => Step::Cancel,
                read = tokio::time::timeout(wait, proc.lines.next_line(limits.max_line_bytes)) => match read {
                    Err(_) => Step::Timeout,
                    Ok(r) => Step::Line(r),
                },
            };
            match step {
                Step::Cancel => {
                    cancel_sent = Some(Instant::now());
                    if let Some(line) = proc.parser.cancel_line(turn).or_else(|| shared.dialect.cancel_line(turn)) {
                        let _ = write_bytes(&mut proc.stdin, &line, limits.write_timeout).await;
                    }
                }
                Step::Timeout => {
                    if cancel_sent.is_some() {
                        // The program ignored the cancel: the user's request is
                        // honored and the process is not trusted any more.
                        self.finish(out, self.cancel_terminal(budget_stop)).await;
                    } else if Instant::now() >= deadline {
                        self.finish(out, Event::error(ErrorCode::Timeout, "the turn took too long", false)).await;
                    } else {
                        self.finish(out, Event::error(ErrorCode::Timeout, "the agent went silent", true)).await;
                    }
                    return Health::Bad;
                }
                Step::Line(Ok(None)) => {
                    let tail = shared.redactor.redact(&proc.tail());
                    let _ = tokio::time::timeout(Duration::from_millis(300), proc.child.wait()).await;
                    let message = format!("the agent exited during the turn: {}", first_line(&tail));
                    if cancel_sent.is_some() {
                        self.finish(out, self.cancel_terminal(budget_stop)).await;
                    } else {
                        self.finish(out, Event::error(ErrorCode::Unavailable, message, true)).await;
                    }
                    return Health::Bad;
                }
                Step::Line(Err(LineError::TooLong)) => {
                    self.finish(out, Event::error(ErrorCode::Limit, "a line from the agent is too long", false)).await;
                    return Health::Bad;
                }
                Step::Line(Err(LineError::Io(e))) => {
                    self.finish(out, Event::error(ErrorCode::Unavailable, format!("cannot read the agent: {}", e.kind()), true)).await;
                    return Health::Bad;
                }
                Step::Line(Ok(Some(raw))) => {
                    let items = match proc.parser.feed(&raw) {
                        Ok(items) => items,
                        Err(message) => {
                            self.finish(out, Event::error(ErrorCode::Protocol, message, false)).await;
                            return Health::Bad;
                        }
                    };
                    for item in items {
                        if cancel_sent.is_some() {
                            // Draining after a cancel: only the end of the turn matters.
                            if matches!(&item, Parsed::Event(e) if e.is_terminal()) {
                                let violated = self.finish(out, self.cancel_terminal(budget_stop)).await;
                                return if violated { Health::Bad } else { Health::Good };
                            }
                            continue;
                        }
                        match item {
                            Parsed::Cost(c) => {
                                let spent = {
                                    let mut guard = self.cost.lock().unwrap_or_else(|e| e.into_inner());
                                    *guard += c;
                                    *guard
                                };
                                if self.budget.is_some_and(|b| spent > b) {
                                    budget_stop = true;
                                    cancel_sent = Some(Instant::now());
                                    if let Some(line) = proc.parser.cancel_line(turn).or_else(|| shared.dialect.cancel_line(turn)) {
                                        let _ = write_bytes(&mut proc.stdin, &line, limits.write_timeout).await;
                                    }
                                }
                            }
                            Parsed::Write(line) => {
                                let _ = write_bytes(&mut proc.stdin, &line, limits.write_timeout).await;
                            }
                            Parsed::Event(event) if event.is_terminal() => {
                                let violated = self.finish(out, event).await;
                                return if violated { Health::Bad } else { Health::Good };
                            }
                            Parsed::Event(event) => {
                                let flow = out.emit(event).await;
                                if out.violation().is_some() {
                                    return Health::Bad;
                                }
                                if flow == Flow::Stop {
                                    return Health::Good;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn cancel_terminal(&self, budget_stop: bool) -> Event {
        if budget_stop {
            Event::error(
                ErrorCode::Limit,
                format!("{OVER_BUDGET}: the session budget is used up"),
                false,
            )
        } else {
            Event::Done {
                stop: StopReason::Cancelled,
            }
        }
    }
}

/// Result of a provider test (#264): a throwaway session with one prompt.
#[derive(Clone, Debug, PartialEq)]
pub struct TestReport {
    pub version: Option<String>,
    pub version_status: String,
    pub model: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_input_tokens: u64,
    pub cost_usd: f64,
    pub reply_chars: usize,
    pub elapsed_ms: u64,
}

/// A precise reason why a test failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestFailure {
    /// `credential_missing`, `unauthenticated`, `over_budget`,
    /// `sandbox_unavailable`, `version_refused`, `model_unavailable`,
    /// `executable_unavailable`, `timeout` or `provider_error`.
    pub code: &'static str,
    pub message: String,
}

fn classify(message: &str) -> &'static str {
    for (code, needle) in [
        ("credential_missing", CREDENTIAL_MISSING),
        ("unauthenticated", UNAUTHENTICATED),
        ("over_budget", OVER_BUDGET),
        ("sandbox_unavailable", SANDBOX_UNAVAILABLE),
        ("version_refused", VERSION_REFUSED),
        ("model_unavailable", MODEL_UNAVAILABLE),
        ("executable_unavailable", EXECUTABLE_UNAVAILABLE),
    ] {
        if message.contains(&format!("{needle}:")) {
            return code;
        }
    }
    "provider_error"
}

impl CliProvider {
    /// Start a throwaway session, send one prompt, and report what happened.
    /// Nothing is persisted: the session directory is removed at the end.
    pub async fn run_test(
        &self,
        prompt: &str,
        request: SessionRequest,
        deadline: Duration,
    ) -> Result<TestReport, TestFailure> {
        let started = Instant::now();
        let fail = |message: String| TestFailure {
            code: classify(&message),
            message: self.shared.redactor.redact(&message),
        };
        let version = self.probe_version().await.map_err(|e| fail(e.to_string()))?;
        let session = self.open(request).await.map_err(|e| fail(e.to_string()))?;
        let result = async {
            let mut turn = session
                .send(UserMessage::new(prompt))
                .await
                .map_err(|e| fail(e.to_string()))?;
            let mut chars = 0usize;
            loop {
                match turn.next().await {
                    Some(Event::Delta { text }) => chars += text.chars().count(),
                    Some(Event::Done { .. }) | None => return Ok(chars),
                    Some(Event::Error { code, message, .. }) => {
                        let mut f = fail(message);
                        if code == ErrorCode::Timeout {
                            f.code = "timeout";
                        }
                        return Err(f);
                    }
                    Some(_) => {}
                }
            }
        };
        let chars = match tokio::time::timeout(deadline, result).await {
            Ok(r) => r,
            Err(_) => Err(TestFailure {
                code: "timeout",
                message: "the test prompt did not finish in time".into(),
            }),
        };
        let usage = session.usage();
        let cost = session.cost_usd();
        Box::new(session).close().await;
        let reply_chars = chars?;
        Ok(TestReport {
            version: Some(version.found.to_string()),
            version_status: match version.verdict {
                Verdict::Supported => "supported".into(),
                Verdict::Newer { tested } => format!("newer than tested ({tested})"),
                Verdict::Refused(_) => "refused".into(),
            },
            model: self
                .shared
                .settings
                .model
                .clone(),
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cached_input_tokens: usage.cached_input_tokens,
            cost_usd: cost,
            reply_chars,
            elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_are_classified_by_their_prefix() {
        assert_eq!(classify("credential_missing: no auth.json"), "credential_missing");
        assert_eq!(classify("unauthenticated: 401"), "unauthenticated");
        assert_eq!(classify("provider unavailable: sandbox_unavailable: no landlock"), "sandbox_unavailable");
        assert_eq!(classify("overloaded"), "provider_error");
    }

    #[test]
    fn program_grants_cover_the_install_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("lib/node_modules/pkg/dist");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("cli.js"), b"x").unwrap();
        std::fs::create_dir_all(dir.path().join("bin")).unwrap();
        std::os::unix::fs::symlink(real.join("cli.js"), dir.path().join("bin/tool")).unwrap();
        let grants = program_grants(&dir.path().join("bin/tool"));
        let root = std::fs::canonicalize(dir.path()).unwrap();
        assert!(grants.contains(&dir.path().join("bin")));
        assert!(grants.contains(&root.join("lib/node_modules")));
        assert!(program_grants(Path::new("tool")).is_empty());
    }

    #[test]
    fn a_plan_bot_never_gets_more_than_the_read_only_tools() {
        let ro = ["Read", "Glob", "Grep"];
        let own = |list: &[&str]| Some(list.iter().map(|t| t.to_string()).collect::<Vec<_>>());
        // No mode: the request stands.
        assert_eq!(clamp_tools(None, own(&["Bash", "Edit"]), &ro), own(&["Bash", "Edit"]));
        assert_eq!(clamp_tools(Some("exec"), None, &ro), None);
        // Plan: cut down to the read-only tools; with rules, by the name of the built-in tool.
        assert_eq!(clamp_tools(Some("plan"), own(&["Bash(git *)", "Edit", "Read", "Grep"]), &ro), own(&["Read", "Grep"]));
        assert_eq!(clamp_tools(Some("plan"), own(&["Bash"]), &ro), Some(Vec::new()));
        assert_eq!(clamp_tools(Some("plan"), None, &ro), own(&ro));
        assert_eq!(request_options(&serde_json::json!({"mode": "plan", "tools": ["Bash"]})).mode.as_deref(), Some("plan"));
    }

    #[test]
    fn requests_can_only_carry_known_options() {
        let o = request_options(&serde_json::json!({"tools": ["Read", 3], "effort": "low", "budget_usd": 0.5, "extra": 1}));
        assert_eq!(o.tools, Some(vec!["Read".to_string()]));
        assert_eq!(o.effort.as_deref(), Some("low"));
        assert_eq!(o.budget_usd, Some(0.5));
    }
}
