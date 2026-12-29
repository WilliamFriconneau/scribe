// SPDX-License-Identifier: AGPL-3.0-only
//! Providers that run as child processes.
//!
//! One process serves one session. The server and the process exchange one
//! JSON object per line on stdin and stdout; the protocol is documented in
//! `docs/bots-provider-protocol.md`. Everything the process does is bounded:
//! start-up, silence, a whole turn, the length of a line, the number of
//! sessions, and the number of restarts. A plugin that hangs, floods or dies
//! ends its turn with an error event and is killed; it cannot block or crash
//! the server.
//!
//! Secrets never travel in arguments or events. A manifest whose arguments or
//! environment look like they carry a secret is refused, the child starts with
//! a cleared environment, and the system prompt goes over stdin.

use super::event::{Envelope, ErrorCode, Event, Limits, StopReason, EVENT_VERSION};
use super::guard::UsageMeter;
use super::supervisor::{self, ProcessId, Record, RecordDir};
use super::{
    BoxFuture, CancelToken, Emitter, Flow, Provider, ProviderError, Redactor, Session,
    SessionRequest, Turn, TurnPermit, TurnSlot, UsageReport, UserMessage, TURN_CHANNEL_CAPACITY,
};
use crate::bots::sandbox::{Confinement, LaunchSpec};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::{mpsc, oneshot, OwnedSemaphorePermit, Semaphore};

/// Version of the plugin wire protocol (same number as the event model).
pub const PROTOCOL_VERSION: u32 = EVENT_VERSION;

/// Name of the manifest file inside a plugin directory.
pub const MANIFEST_FILE: &str = "plugin.json";

/// Environment variables passed to a plugin unless the manifest says otherwise.
const DEFAULT_PASSTHROUGH: &[&str] = &["PATH", "LANG", "LC_ALL", "TZ"];

/// What a manifest can say about timeouts and sizes, in milliseconds and bytes.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ManifestLimits {
    /// Time allowed from spawn to the end of the handshake.
    pub start_timeout_ms: u64,
    /// Longest silence tolerated during a turn.
    pub idle_timeout_ms: u64,
    /// Longest duration of a whole turn.
    pub turn_timeout_ms: u64,
    /// Longest time a write to the plugin may block.
    pub write_timeout_ms: u64,
    /// Time a plugin has to answer a cancel request before it is killed.
    pub cancel_grace_ms: u64,
    /// Time a plugin has to exit after a close request.
    pub shutdown_grace_ms: u64,
    /// Longest line accepted from the plugin.
    pub max_line_bytes: usize,
    /// Longest user message accepted.
    pub max_input_bytes: usize,
    /// Most processes alive at once for this plugin.
    pub max_sessions: usize,
}

impl Default for ManifestLimits {
    fn default() -> Self {
        ManifestLimits {
            start_timeout_ms: 10_000,
            idle_timeout_ms: 60_000,
            turn_timeout_ms: 600_000,
            write_timeout_ms: 5_000,
            cancel_grace_ms: 2_000,
            shutdown_grace_ms: 1_000,
            max_line_bytes: 128 * 1024,
            max_input_bytes: 256 * 1024,
            max_sessions: 8,
        }
    }
}

/// How often a failing plugin may be started again.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct RestartPolicy {
    /// Failures tolerated inside the window; one more refuses new starts.
    pub max_restarts: usize,
    /// Length of the window.
    pub window_ms: u64,
    /// Pause before a restart, multiplied by the failures in the window.
    pub backoff_ms: u64,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        RestartPolicy {
            max_restarts: 3,
            window_ms: 60_000,
            backoff_ms: 200,
        }
    }
}

/// Description of a plugin, read from `plugin.json`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PluginManifest {
    /// Provider name, `[a-z0-9_-]`, 1 to 40 characters.
    pub name: String,
    /// Wire protocol version the plugin speaks.
    pub protocol: u32,
    /// Executable. A relative path is resolved against the plugin directory.
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Fixed environment variables (never secrets).
    #[serde(default)]
    pub env: HashMap<String, String>,
    /// Names of server environment variables to pass through.
    #[serde(default)]
    pub env_passthrough: Option<Vec<String>>,
    #[serde(default)]
    pub limits: ManifestLimits,
    #[serde(default)]
    pub restart: RestartPolicy,
    /// How the CLI turns its own memory features off (#266).
    #[serde(default)]
    pub native_memory: Option<crate::bots::memory_guard::NativeMemory>,
}

/// Why a manifest was refused.
#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("cannot read {0}: {1}")]
    Read(PathBuf, String),
    #[error("invalid manifest: {0}")]
    Invalid(String),
}

const SECRET_WORDS: &[&str] = &[
    "key",
    "token",
    "secret",
    "password",
    "passwd",
    "credential",
    "auth",
];
const SECRET_PREFIXES: &[&str] = &["sk-", "ghp_", "gho_", "github_pat_", "xox", "akia", "eyj"];

/// Heuristic that flags a command line argument or value that looks like it
/// carries a secret: a well known token prefix, `name=value` where the name
/// suggests a secret, or a flag named after a secret. It reduces mistakes; it
/// is not a proof, so secrets must also never be put in manifests.
pub fn looks_like_secret(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let trimmed = lower.trim_start_matches('-');
    if SECRET_PREFIXES.iter().any(|p| trimmed.starts_with(p)) {
        return true;
    }
    if lower.starts_with("bearer ") || lower.starts_with("authorization:") {
        return true;
    }
    let name = trimmed.split(['=', ':']).next().unwrap_or("");
    SECRET_WORDS.iter().any(|w| name.contains(w))
}

fn secret_like_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    SECRET_WORDS.iter().any(|w| lower.contains(w))
}

impl PluginManifest {
    /// Parse and validate a manifest.
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        let manifest: PluginManifest =
            serde_json::from_str(text).map_err(|e| ManifestError::Invalid(e.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Read `plugin.json` from a plugin directory.
    pub fn load(dir: &Path) -> Result<Self, ManifestError> {
        let path = dir.join(MANIFEST_FILE);
        let text = std::fs::read_to_string(&path)
            .map_err(|e| ManifestError::Read(path.clone(), e.to_string()))?;
        Self::parse(&text)
    }

    pub fn validate(&self) -> Result<(), ManifestError> {
        let bad = |m: String| Err(ManifestError::Invalid(m));
        let name_ok = !self.name.is_empty()
            && self.name.len() <= 40
            && self
                .name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if !name_ok {
            return bad("name must be 1 to 40 characters of [a-z0-9_-]".into());
        }
        if self.protocol != PROTOCOL_VERSION {
            return bad(format!(
                "protocol {} is not supported (supported: {PROTOCOL_VERSION})",
                self.protocol
            ));
        }
        if self.command.trim().is_empty() {
            return bad("command is empty".into());
        }
        if self.args.iter().any(|a| looks_like_secret(a)) {
            return bad(
                "an argument looks like a secret; secrets are never passed in arguments".into(),
            );
        }
        for (name, value) in &self.env {
            if secret_like_name(name) || looks_like_secret(value) {
                return bad(format!(
                    "environment variable {name} looks like a secret; secrets are injected by the key vault, not by manifests"
                ));
            }
        }
        for name in self.env_passthrough.iter().flatten() {
            if secret_like_name(name) {
                return bad(format!(
                    "passing {name} through is refused: it looks like a secret"
                ));
            }
        }
        let l = &self.limits;
        if l.start_timeout_ms == 0
            || l.idle_timeout_ms == 0
            || l.turn_timeout_ms == 0
            || l.write_timeout_ms == 0
            || l.max_line_bytes < 1024
            || l.max_input_bytes == 0
            || l.max_sessions == 0
        {
            return bad("limits must be positive and max_line_bytes at least 1024".into());
        }
        Ok(())
    }
}

/// Plugins found in a directory, and the manifests that were refused.
pub type Discovered = (
    Vec<(PathBuf, PluginManifest)>,
    Vec<(PathBuf, ManifestError)>,
);

/// Find the plugins in a directory: every sub-directory holding a manifest.
/// Broken manifests are reported, not fatal, so one bad plugin cannot stop the
/// others from loading.
pub fn discover(root: &Path) -> Discovered {
    let mut found = Vec::new();
    let mut broken = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return (found, broken);
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join(MANIFEST_FILE).is_file())
        .collect();
    dirs.sort();
    for dir in dirs {
        match PluginManifest::load(&dir) {
            Ok(m) => found.push((dir, m)),
            Err(e) => broken.push((dir, e)),
        }
    }
    (found, broken)
}

/// Failures of a plugin inside a sliding window.
#[derive(Debug)]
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

    /// Pause to observe before a start, or an error when the plugin failed too
    /// often recently.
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

/// Everything needed to start and talk to one plugin, shared by its sessions.
struct Config {
    manifest: PluginManifest,
    dir: PathBuf,
    command: PathBuf,
    limits: Limits,
    redactor: Arc<dyn Redactor>,
    records: Option<RecordDir>,
    owner: Option<ProcessId>,
    failures: Mutex<FailureLog>,
    sessions: Arc<Semaphore>,
    /// How processes are started. Without it nothing starts (see #254).
    confinement: Option<Confinement>,
}

impl Config {
    fn ms(&self, f: impl Fn(&ManifestLimits) -> u64) -> Duration {
        Duration::from_millis(f(&self.manifest.limits))
    }
}

/// A provider backed by a plugin process.
pub struct PluginProvider {
    config: Arc<Config>,
}

impl PluginProvider {
    /// Build a provider from a manifest found in `dir`.
    ///
    /// `records` and `owner` enable orphan reaping: children are recorded
    /// there so that a later server process can find them (see
    /// [`supervisor::reap_orphans`]). Pass `None` to run without records.
    pub fn new(
        dir: &Path,
        manifest: PluginManifest,
        redactor: Arc<dyn Redactor>,
        records: Option<RecordDir>,
    ) -> Result<Self, ManifestError> {
        manifest.validate()?;
        let command = {
            let c = Path::new(&manifest.command);
            if c.is_absolute() || manifest.command.contains('/') {
                if c.is_absolute() {
                    c.to_path_buf()
                } else {
                    dir.join(c)
                }
            } else {
                // A bare name is looked up on PATH by the system.
                c.to_path_buf()
            }
        };
        let limits = Limits {
            max_turn_duration: Duration::from_millis(manifest.limits.turn_timeout_ms),
            ..Limits::default()
        };
        let owner = supervisor::identify(std::process::id());
        let failures = FailureLog {
            policy: manifest.restart.clone(),
            failures: VecDeque::new(),
        };
        let sessions = Arc::new(Semaphore::new(manifest.limits.max_sessions));
        Ok(PluginProvider {
            config: Arc::new(Config {
                dir: dir.to_path_buf(),
                command,
                limits,
                redactor,
                records,
                owner,
                failures: Mutex::new(failures),
                sessions,
                confinement: None,
                manifest,
            }),
        })
    }

    /// Set how the processes of this plugin are confined. A provider without
    /// confinement refuses to start any process: obtain the value from
    /// [`Confinement::decide`], which applies the sandbox rule of #254.
    pub fn with_confinement(mut self, confinement: Confinement) -> Self {
        if let Some(config) = Arc::get_mut(&mut self.config) {
            config.confinement = Some(confinement);
        }
        self
    }

    /// Replace the event bounds (the defaults are in [`Limits`]).
    pub fn with_limits(mut self, limits: Limits) -> Self {
        if let Some(config) = Arc::get_mut(&mut self.config) {
            config.limits = limits;
        }
        self
    }
}

impl Provider for PluginProvider {
    fn name(&self) -> &str {
        &self.config.manifest.name
    }

    fn redactor(&self) -> Arc<dyn Redactor> {
        self.config.redactor.clone()
    }

    fn start_session(
        &self,
        request: SessionRequest,
    ) -> BoxFuture<'_, Result<Box<dyn Session>, ProviderError>> {
        let config = self.config.clone();
        Box::pin(async move {
            let permit = config
                .sessions
                .clone()
                .try_acquire_owned()
                .map_err(|_| ProviderError::Unavailable("too many sessions".into()))?;
            let proc = launch(&config, &request).await?;
            let (cmd_tx, cmd_rx) = mpsc::channel(4);
            let meter = UsageMeter::new();
            let slot = TurnSlot::new();
            let runner = Runner {
                config: config.clone(),
                request,
                proc: Some(proc),
                meter: meter.clone(),
                turn_seq: 0,
                _permit: permit,
            };
            tokio::spawn(runner.run(cmd_rx));
            Ok(Box::new(PluginSession {
                config,
                cmd_tx,
                meter,
                slot,
            }) as Box<dyn Session>)
        })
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

struct PluginSession {
    config: Arc<Config>,
    cmd_tx: mpsc::Sender<Cmd>,
    meter: UsageMeter,
    slot: TurnSlot,
}

impl Session for PluginSession {
    fn send(&self, message: UserMessage) -> BoxFuture<'_, Result<Turn, ProviderError>> {
        Box::pin(async move {
            if message.text.len() > self.config.manifest.limits.max_input_bytes {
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
                let _ = tokio::time::timeout(
                    self.config.ms(|l| l.shutdown_grace_ms) * 4 + Duration::from_secs(1),
                    done_rx,
                )
                .await;
            }
        })
    }
}

/// A running child with its pipes.
struct Proc {
    child: Child,
    stdin: ChildStdin,
    lines: LineReader<ChildStdout>,
    id: Option<ProcessId>,
}

/// Error of the bounded line reader.
#[derive(Debug)]
pub(crate) enum LineError {
    TooLong,
    Io(std::io::Error),
}

/// Line reader whose memory use is bounded, and whose `next_line` can be
/// dropped at any await point (in a `select!`) without losing bytes.
pub(crate) struct LineReader<R> {
    reader: BufReader<R>,
    buf: Vec<u8>,
}

impl<R: tokio::io::AsyncRead + Unpin> LineReader<R> {
    pub(crate) fn new(reader: R) -> Self {
        LineReader {
            reader: BufReader::with_capacity(8 * 1024, reader),
            buf: Vec::new(),
        }
    }

    /// Next complete line without its newline; `None` at end of stream.
    pub(crate) async fn next_line(&mut self, max: usize) -> Result<Option<Vec<u8>>, LineError> {
        loop {
            let chunk = self.reader.fill_buf().await.map_err(LineError::Io)?;
            if chunk.is_empty() {
                // End of stream: an unfinished last line is discarded.
                return Ok(None);
            }
            match chunk.iter().position(|b| *b == b'\n') {
                Some(at) => {
                    if self.buf.len() + at > max {
                        return Err(LineError::TooLong);
                    }
                    self.buf.extend_from_slice(&chunk[..at]);
                    self.reader.consume(at + 1);
                    let mut line = std::mem::take(&mut self.buf);
                    if line.last() == Some(&b'\r') {
                        line.pop();
                    }
                    return Ok(Some(line));
                }
                None => {
                    let n = chunk.len();
                    if self.buf.len() + n > max {
                        return Err(LineError::TooLong);
                    }
                    self.buf.extend_from_slice(chunk);
                    self.reader.consume(n);
                }
            }
        }
    }
}

async fn write_line(
    stdin: &mut ChildStdin,
    value: &Value,
    timeout: Duration,
) -> Result<(), String> {
    let mut line = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    line.push(b'\n');
    let write = async {
        stdin.write_all(&line).await?;
        stdin.flush().await
    };
    match tokio::time::timeout(timeout, write).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(format!("write failed: {e}")),
        Err(_) => Err("write timed out".into()),
    }
}

fn start_failure(config: &Config, message: String) -> ProviderError {
    config
        .failures
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .record();
    ProviderError::Unavailable(message)
}

/// Spawn the process and run the handshake.
async fn launch(config: &Config, request: &SessionRequest) -> Result<Proc, ProviderError> {
    let pause = config
        .failures
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .allow()
        .map_err(|_| {
            ProviderError::Unavailable("the plugin failed too often recently; start refused".into())
        })?;
    if !pause.is_zero() {
        tokio::time::sleep(pause).await;
    }

    let Some(confinement) = &config.confinement else {
        return Err(start_failure(
            config,
            "no process confinement is configured; start refused".into(),
        ));
    };
    let spec = LaunchSpec {
        program: config.command.clone(),
        args: config.manifest.args.clone(),
        read_only: vec![config.dir.clone()],
        env_pass: Some(match &config.manifest.env_passthrough {
            Some(names) => names.clone(),
            None => DEFAULT_PASSTHROUGH.iter().map(|s| s.to_string()).collect(),
        }),
        env: config.manifest.env.clone().into_iter().collect(),
        native_memory: config.manifest.native_memory.clone(),
    };
    let mut cmd = confinement
        .command(&spec, &config.dir)
        .map_err(|e| start_failure(config, format!("cannot confine the plugin: {e}")))?;
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = confinement
        .spawn(&mut cmd)
        .map_err(|e| start_failure(config, format!("cannot start the plugin: {e}")))?;
    let id = child.id().and_then(supervisor::identify);
    if let (Some(records), Some(owner), Some(child_id)) = (&config.records, config.owner, id) {
        let _ = records.write(&Record {
            name: config.manifest.name.clone(),
            child: child_id,
            owner,
        });
    }
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(start_failure(config, "plugin pipes are missing".into()));
    };
    let mut proc = Proc {
        child,
        stdin,
        lines: LineReader::new(stdout),
        id,
    };

    let handshake = tokio::time::timeout(
        config.ms(|l| l.start_timeout_ms),
        handshake(config, &mut proc, request),
    )
    .await;
    match handshake {
        Ok(Ok(())) => Ok(proc),
        Ok(Err(e)) => {
            stop(config, proc, Duration::from_millis(200)).await;
            Err(start_failure(config, e))
        }
        Err(_) => {
            stop(config, proc, Duration::from_millis(200)).await;
            Err(start_failure(
                config,
                "the plugin did not answer in time".into(),
            ))
        }
    }
}

async fn handshake(
    config: &Config,
    proc: &mut Proc,
    request: &SessionRequest,
) -> Result<(), String> {
    let max = config.manifest.limits.max_line_bytes;
    let write_timeout = config.ms(|l| l.write_timeout_ms);
    let ready = read_value(&mut proc.lines, max).await?;
    if ready["type"] != "ready" || ready["v"] != PROTOCOL_VERSION {
        return Err("the plugin did not send a ready message".into());
    }
    if ready["protocol"] != PROTOCOL_VERSION {
        return Err("the plugin speaks another protocol version".into());
    }
    let start = json!({
        "v": PROTOCOL_VERSION,
        "op": "start",
        "system": request.system,
        "model": request.model,
        "options": request.options,
    });
    write_line(&mut proc.stdin, &start, write_timeout).await?;
    let answer = read_value(&mut proc.lines, max).await?;
    match answer["type"].as_str() {
        Some("started") if answer["v"] == PROTOCOL_VERSION => Ok(()),
        Some("error") => {
            let message = answer["message"].as_str().unwrap_or("refused");
            Err(config
                .redactor
                .redact(&format!("the plugin refused the session: {message}")))
        }
        _ => Err("unexpected answer to start".into()),
    }
}

async fn read_value(lines: &mut LineReader<ChildStdout>, max: usize) -> Result<Value, String> {
    match lines.next_line(max).await {
        Ok(Some(line)) => serde_json::from_slice(&line).map_err(|_| "unreadable line".to_string()),
        Ok(None) => Err("the plugin exited".into()),
        Err(LineError::TooLong) => Err("line too long".into()),
        Err(LineError::Io(e)) => Err(format!("read failed: {}", e.kind())),
    }
}

/// Stop a process: ask nicely over stdin, then signal the verified process
/// group, then reap the child so that no zombie is left.
async fn stop(config: &Config, mut proc: Proc, grace: Duration) {
    let _ = write_line(
        &mut proc.stdin,
        &json!({"v": PROTOCOL_VERSION, "op": "close"}),
        Duration::from_millis(200),
    )
    .await;
    drop(proc.stdin);
    let exited = tokio::time::timeout(grace, proc.child.wait()).await.is_ok();
    if !exited {
        if let Some(id) = &proc.id {
            supervisor::terminate(id, grace).await;
        }
        let _ = proc.child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(2), proc.child.wait()).await;
    }
    if let (Some(records), Some(id)) = (&config.records, &proc.id) {
        records.remove(id);
    }
}

/// Owns the process of one session and runs its turns one after the other.
struct Runner {
    config: Arc<Config>,
    request: SessionRequest,
    proc: Option<Proc>,
    meter: UsageMeter,
    turn_seq: u64,
    _permit: OwnedSemaphorePermit,
}

/// How a turn left the process.
enum Health {
    Good,
    Bad,
}

impl Runner {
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
        // The session handle was dropped without close().
        self.shutdown().await;
    }

    async fn shutdown(&mut self) {
        if let Some(proc) = self.proc.take() {
            let grace = self.config.ms(|l| l.shutdown_grace_ms);
            stop(&self.config, proc, grace).await;
        }
    }

    async fn turn(&mut self, text: String, tx: mpsc::Sender<Event>, cancel: CancelToken) {
        let config = self.config.clone();
        let mut out = Emitter::new(
            tx,
            config.limits.clone(),
            config.redactor.clone(),
            self.meter.clone(),
        );

        if self.proc.is_none() {
            match launch(&config, &self.request).await {
                Ok(proc) => self.proc = Some(proc),
                Err(e) => {
                    out.terminate(Event::error(ErrorCode::Unavailable, e.to_string(), true))
                        .await;
                    return;
                }
            }
        }
        self.turn_seq += 1;
        let turn_id = format!("t{}", self.turn_seq);
        let Some(mut proc) = self.proc.take() else {
            return;
        };
        let health = drive(&config, &mut proc, &turn_id, &text, &cancel, &mut out).await;
        match health {
            Health::Good => {
                config
                    .failures
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .reset();
                self.proc = Some(proc);
            }
            Health::Bad => {
                config
                    .failures
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .record();
                stop(&config, proc, Duration::from_millis(200)).await;
            }
        }
        // Whatever happened, the consumer gets a terminal event.
        out.close().await;
    }
}

/// Run one turn on a live process.
async fn drive(
    config: &Config,
    proc: &mut Proc,
    turn_id: &str,
    text: &str,
    cancel: &CancelToken,
    out: &mut Emitter,
) -> Health {
    let limits = &config.manifest.limits;
    let max_line = limits.max_line_bytes;
    let write_timeout = config.ms(|l| l.write_timeout_ms);
    let send = json!({"v": PROTOCOL_VERSION, "op": "send", "turn": turn_id, "text": text});
    if let Err(e) = write_line(&mut proc.stdin, &send, write_timeout).await {
        out.terminate(Event::error(ErrorCode::Unavailable, e, true))
            .await;
        return Health::Bad;
    }

    let idle = Duration::from_millis(limits.idle_timeout_ms);
    let deadline = Instant::now() + Duration::from_millis(limits.turn_timeout_ms);
    let grace = Duration::from_millis(limits.cancel_grace_ms);
    let mut cancel_sent: Option<Instant> = None;

    loop {
        let now = Instant::now();
        // Next moment something must have happened.
        let (wait, on_timeout) = match cancel_sent {
            Some(at) => (grace.saturating_sub(at.elapsed()), Timeout::CancelIgnored),
            None => {
                let until_deadline = deadline.saturating_duration_since(now);
                if until_deadline <= idle {
                    (until_deadline, Timeout::Turn)
                } else {
                    (idle, Timeout::Idle)
                }
            }
        };
        let step = tokio::select! {
            biased;
            _ = cancel.cancelled(), if cancel_sent.is_none() => Step::Cancel,
            read = tokio::time::timeout(wait, proc.lines.next_line(max_line)) => match read {
                Err(_) => Step::TimedOut(on_timeout),
                Ok(r) => Step::Line(r),
            },
        };
        match step {
            Step::Cancel => {
                cancel_sent = Some(Instant::now());
                let msg = json!({"v": PROTOCOL_VERSION, "op": "cancel", "turn": turn_id});
                if write_line(&mut proc.stdin, &msg, write_timeout)
                    .await
                    .is_err()
                {
                    out.terminate(Event::Done {
                        stop: StopReason::Cancelled,
                    })
                    .await;
                    return Health::Bad;
                }
            }
            Step::TimedOut(Timeout::CancelIgnored) => {
                // The plugin ignored the cancel: the user's request is honored
                // and the process is not trusted any more.
                out.terminate(Event::Done {
                    stop: StopReason::Cancelled,
                })
                .await;
                return Health::Bad;
            }
            Step::TimedOut(Timeout::Idle) => {
                out.terminate(Event::error(
                    ErrorCode::Timeout,
                    "the plugin went silent",
                    true,
                ))
                .await;
                return Health::Bad;
            }
            Step::TimedOut(Timeout::Turn) => {
                out.terminate(Event::error(
                    ErrorCode::Timeout,
                    "the turn took too long",
                    false,
                ))
                .await;
                return Health::Bad;
            }
            Step::Line(Ok(None)) => {
                out.terminate(Event::error(
                    ErrorCode::Unavailable,
                    "the plugin exited during the turn",
                    true,
                ))
                .await;
                return Health::Bad;
            }
            Step::Line(Err(LineError::TooLong)) => {
                out.terminate(Event::error(
                    ErrorCode::Limit,
                    "a line from the plugin is too long",
                    false,
                ))
                .await;
                return Health::Bad;
            }
            Step::Line(Err(LineError::Io(e))) => {
                out.terminate(Event::error(
                    ErrorCode::Unavailable,
                    format!("cannot read the plugin: {}", e.kind()),
                    true,
                ))
                .await;
                return Health::Bad;
            }
            Step::Line(Ok(Some(line))) => {
                let event = match parse_event(&line, turn_id) {
                    Ok(event) => event,
                    Err(message) => {
                        out.terminate(Event::error(ErrorCode::Protocol, message, false))
                            .await;
                        return Health::Bad;
                    }
                };
                let flow = out.emit(event).await;
                if out.violation().is_some() {
                    return Health::Bad;
                }
                if flow == Flow::Stop {
                    // Terminal event delivered, or nobody is listening.
                    return Health::Good;
                }
            }
        }
    }
}

enum Timeout {
    Idle,
    Turn,
    CancelIgnored,
}

enum Step {
    Cancel,
    TimedOut(Timeout),
    Line(Result<Option<Vec<u8>>, LineError>),
}

/// Parse one line of a turn. The message must belong to the current turn.
fn parse_event(line: &[u8], turn_id: &str) -> Result<Event, String> {
    let value: Value = serde_json::from_slice(line)
        .map_err(|_| "the plugin sent a line that is not JSON".to_string())?;
    if value.get("turn").and_then(Value::as_str) != Some(turn_id) {
        return Err("the plugin sent a message for another turn".into());
    }
    Envelope::from_value(value).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(extra: &str) -> String {
        format!(r#"{{"name":"x","protocol":1,"command":"run.sh"{extra}}}"#)
    }

    #[test]
    fn manifest_defaults_and_validation() {
        let m = PluginManifest::parse(&manifest("")).unwrap();
        assert_eq!(m.limits, ManifestLimits::default());
        assert!(PluginManifest::parse(r#"{"name":"X","protocol":1,"command":"a"}"#).is_err());
        assert!(PluginManifest::parse(r#"{"name":"x","protocol":9,"command":"a"}"#).is_err());
        assert!(PluginManifest::parse(&manifest(r#","unknown":1"#)).is_err());
        assert!(PluginManifest::parse(&manifest(r#","limits":{"max_line_bytes":10}"#)).is_err());
    }

    #[test]
    fn secrets_in_arguments_and_environment_are_refused() {
        for extra in [
            r#","args":["--api-key=abc"]"#,
            r#","args":["--token","x"]"#,
            r#","args":["sk-abcdef"]"#,
            r#","env":{"OPENAI_API_KEY":"x"}"#,
            r#","env":{"MODE":"ghp_abcdef"}"#,
            r#","env_passthrough":["ANTHROPIC_API_KEY"]"#,
        ] {
            assert!(PluginManifest::parse(&manifest(extra)).is_err(), "{extra}");
        }
        assert!(PluginManifest::parse(&manifest(
            r#","args":["--verbose","--model","small"],"env":{"MODE":"fast"}"#
        ))
        .is_ok());
    }

    #[test]
    fn failure_log_refuses_after_too_many_and_forgives_after_success() {
        let mut log = FailureLog {
            policy: RestartPolicy {
                max_restarts: 1,
                window_ms: 60_000,
                backoff_ms: 0,
            },
            failures: VecDeque::new(),
        };
        assert!(log.allow().is_ok());
        log.record();
        assert!(log.allow().is_ok());
        log.record();
        assert!(log.allow().is_err());
        log.reset();
        assert!(log.allow().is_ok());
    }

    #[tokio::test]
    async fn line_reader_is_bounded_and_cancel_safe() {
        let data: &[u8] = b"short\nthis line is far too long for the bound\nok\n";
        let mut r = LineReader::new(data);
        assert_eq!(r.next_line(16).await.unwrap().unwrap(), b"short");
        assert!(matches!(r.next_line(16).await, Err(LineError::TooLong)));

        let (mut w, rd) = tokio::io::duplex(64);
        let mut r = LineReader::new(rd);
        w.write_all(b"par").await.unwrap();
        // A timeout drops the read future half way through a line.
        assert!(
            tokio::time::timeout(Duration::from_millis(30), r.next_line(64))
                .await
                .is_err()
        );
        w.write_all(b"tial\r\n").await.unwrap();
        assert_eq!(r.next_line(64).await.unwrap().unwrap(), b"partial");
        drop(w);
        assert!(r.next_line(64).await.unwrap().is_none());
    }

    #[test]
    fn parse_event_requires_the_current_turn() {
        let ok = br#"{"v":1,"turn":"t1","type":"delta","text":"a"}"#;
        assert_eq!(
            parse_event(ok, "t1").unwrap(),
            Event::Delta { text: "a".into() }
        );
        assert!(parse_event(ok, "t2").is_err());
        assert!(parse_event(b"nope", "t1").is_err());
        assert!(parse_event(br#"{"v":1,"type":"delta","text":"a"}"#, "t1").is_err());
    }
}
