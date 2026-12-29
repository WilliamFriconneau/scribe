// SPDX-License-Identifier: AGPL-3.0-only
//! The connection manager: starts servers (STDIO ones through the sandbox launcher of #254),
//! keeps one connection per server, and applies the timeouts, the restart policy and the size
//! caps.
//!
//! Restart policy: a connection is replaced when its process died, when it timed out, when it
//! was idle for [`IDLE_AFTER`], or when the server was edited (the routes call [`Manager::evict`]).
//! A server that fails to start [`MAX_FAILURES`] times within [`FAILURE_WINDOW`] is left alone for
//! [`BACKOFF`] and calls are refused with a plain message, so a broken server is not restarted in
//! a loop. A call that failed on the wire is never retried by the manager (it may have had an
//! effect); the next call starts a fresh connection.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use arcula_core::bots::mcp::ServerRow;
use serde_json::Value;

use super::client::{self, CallOutput, Conn, Info, McpError, Params, Target, Tool};
use super::redact::Redactor;
use super::secrets;
use crate::bots::sandbox::{
    probe, AdminOverride, Availability, Confinement, FileJournal, LaunchSpec, NetworkPolicy, ResourceLimits,
    SandboxPolicy,
};
use crate::bots::sandbox::policy::DEFAULT_ENV_ALLOW;
use crate::App;

pub const IDLE_AFTER: Duration = Duration::from_secs(300);
pub const MAX_FAILURES: u32 = 3;
pub const FAILURE_WINDOW: Duration = Duration::from_secs(60);
pub const BACKOFF: Duration = Duration::from_secs(30);

/// A server with its secrets opened, ready to connect. Never serialized, never logged: it has no
/// `Debug` on purpose.
pub struct Resolved {
    pub row: ServerRow,
    pub env: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub redactor: Redactor,
}

impl Resolved {
    /// Open the sealed secrets of a stored server.
    pub fn open(app: &App, store: &arcula_core::Store, account: &str, row: ServerRow) -> Result<Resolved, McpError> {
        let key = secrets::key_for(app, account)
            .ok_or_else(|| McpError::new("locked", "The account is locked: the secrets cannot be opened."))?;
        let sealed = store
            .mcp_secrets_sealed(account, &row.id)
            .map_err(|_| McpError::new("unavailable", "The memory is busy or locked."))?;
        let mut env = client::pairs(&row.env_plain);
        let mut headers = client::pairs(&row.headers_plain);
        let mut values = Vec::new();
        for (kind, name, blob) in sealed {
            let value = secrets::open(&key, account, &row.id, &kind, &name, &blob)
                .ok_or_else(|| McpError::new("secret", format!("The secret `{name}` cannot be opened (the key changed?). Enter it again.")))?;
            values.push(value.clone());
            if kind == "env" {
                env.push((name, value));
            } else {
                headers.push((name, value));
            }
        }
        Ok(Resolved::new(row, env, headers, values))
    }

    /// For a draft that is not stored: the values come straight from the request.
    pub fn new(row: ServerRow, env: Vec<(String, String)>, headers: Vec<(String, String)>, secret_values: Vec<String>) -> Resolved {
        Resolved { row, env, headers, redactor: Redactor::new(secret_values) }
    }
}

// ---- sandbox ---------------------------------------------------------------------------------

static HELPER: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
static AVAILABILITY: OnceLock<Mutex<Option<(PathBuf, Availability)>>> = OnceLock::new();

/// The program that confines itself and runs the server: the running executable, unless an
/// embedder or a test names another (the test binary does not dispatch to the helper).
pub fn set_helper(path: impl Into<PathBuf>) {
    *HELPER.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()) = Some(path.into());
}

fn helper() -> Result<PathBuf, McpError> {
    if let Some(path) = HELPER.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Ok(path);
    }
    std::env::current_exe().map_err(|error| McpError::new("sandbox", format!("Cannot find the sandbox helper: {error}")))
}

fn availability(helper: &Path) -> Availability {
    let slot = AVAILABILITY.get_or_init(Default::default);
    let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((path, found)) = slot.as_ref() {
        if path == helper {
            return found.clone();
        }
    }
    let found = probe(helper);
    *slot = Some((helper.to_path_buf(), found.clone()));
    found
}

fn data_dir(app: &App) -> PathBuf {
    let accounts = std::fs::canonicalize(&app.accounts_dir).unwrap_or_else(|_| app.accounts_dir.clone());
    accounts.parent().map(Path::to_path_buf).unwrap_or(accounts)
}

fn scratch_dir(id: &str) -> Result<PathBuf, McpError> {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_dir()).unwrap_or_else(std::env::temp_dir);
    let dir = base.join("scribe-mcp").join(id);
    std::fs::create_dir_all(&dir).map_err(|e| McpError::new("sandbox", format!("Cannot create the scratch directory: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

/// The sandboxed launch of a STDIO server.
fn stdio_target(app: &App, resolved: &Resolved) -> Result<Target, McpError> {
    let row = &resolved.row;
    let program = client::resolve_program(&row.command)?;
    let data = data_dir(app);
    let workspace = if row.cwd.trim().is_empty() {
        scratch_dir(&row.id)?
    } else {
        let dir = std::fs::canonicalize(&row.cwd)
            .map_err(|_| McpError::new("sandbox", format!("The working directory `{}` does not exist.", row.cwd)))?;
        if !dir.is_dir() {
            return Err(McpError::new("sandbox", "The working directory is not a directory."));
        }
        if dir.starts_with(&data) || data.starts_with(&dir) {
            return Err(McpError::new("sandbox", "The working directory cannot be, or contain, the data directory of the server."));
        }
        dir
    };
    let mut policy = SandboxPolicy::new(&workspace).with_forbidden(&data);
    policy.network = if row.net_ports.is_empty() {
        NetworkPolicy::None
    } else {
        NetworkPolicy::Tcp { ports: row.net_ports.iter().copied().collect(), allow_udp: true }
    };
    // Server processes live long and runtimes such as Node reserve a lot of address space.
    policy.limits = ResourceLimits {
        cpu_seconds: 7200,
        memory_bytes: 8 * 1024 * 1024 * 1024,
        wall_clock_ms: 6 * 3_600_000,
        ..ResourceLimits::default()
    };
    let mut read_only: Vec<PathBuf> = row.read_paths.iter().map(PathBuf::from).collect();
    if let Some(parent) = program.parent() {
        if !policy.read_only.iter().any(|system| parent.starts_with(system)) {
            read_only.push(parent.to_path_buf());
        }
    }
    let spec = LaunchSpec {
        program: program.clone(),
        args: row.args.clone(),
        read_only,
        env_pass: Some(DEFAULT_ENV_ALLOW.iter().map(|name| name.to_string()).collect()),
        env: resolved.env.iter().cloned().collect(),
        native_memory: None,
    };
    let helper = helper()?;
    let confinement = Confinement::decide(
        &row.name,
        crate::bots::sandbox::ProviderKind::External,
        policy,
        helper.clone(),
        &availability(&helper),
        AdminOverride::from_env(),
        &FileJournal::new(data.join("mcp-unconfined.log")),
    )
    .map_err(|error| McpError::new("sandbox", error.to_string()))?;
    Ok(Target::Stdio { confinement, spec, cwd: workspace })
}

fn target(app: &App, resolved: &Resolved) -> Result<Target, McpError> {
    match resolved.row.kind.as_str() {
        "stdio" => stdio_target(app, resolved),
        _ => Ok(Target::Http { url: resolved.row.url.clone(), headers: resolved.headers.clone() }),
    }
}

fn params(app: &App, resolved: &Resolved) -> Result<Params, McpError> {
    Ok(Params {
        target: target(app, resolved)?,
        connect_timeout: Duration::from_millis(resolved.row.connect_timeout_ms),
        call_timeout: Duration::from_millis(resolved.row.call_timeout_ms),
        max_output: resolved.row.max_output_bytes as usize,
    })
}

/// What a test found.
pub struct Probe {
    pub info: Info,
    pub tools: Vec<Tool>,
    pub millis: u64,
}

fn clean(resolved: &Resolved, error: McpError) -> McpError {
    McpError { code: error.code, message: resolved.redactor.redact(&error.message) }
}

/// Connect once, list the tools, stop. Nothing is kept.
pub async fn test(app: &App, resolved: &Resolved) -> Result<Probe, McpError> {
    let started = Instant::now();
    let run = async {
        let mut conn = Conn::connect(params(app, resolved)?).await?;
        let listed = conn.list_tools().await;
        let info = conn.info.clone();
        conn.close().await;
        Ok(Probe { info, tools: listed?, millis: started.elapsed().as_millis() as u64 })
    };
    run.await.map_err(|error| clean(resolved, error))
}

// ---- long-lived connections ------------------------------------------------------------------

struct Live {
    conn: Conn,
    stamp: i64,
    last_used: Instant,
}

#[derive(Default)]
struct Health {
    failures: Vec<Instant>,
    backoff_until: Option<Instant>,
}

#[derive(Default)]
struct Slot {
    live: tokio::sync::Mutex<Option<Live>>,
    health: Mutex<Health>,
}

#[derive(Default)]
pub struct Manager {
    slots: Mutex<HashMap<(String, String), Arc<Slot>>>,
}

pub fn manager() -> &'static Manager {
    static MANAGER: OnceLock<Manager> = OnceLock::new();
    MANAGER.get_or_init(Manager::default)
}

impl Manager {
    fn slot(&self, account: &str, id: &str) -> Arc<Slot> {
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        slots.entry((account.to_string(), id.to_string())).or_default().clone()
    }

    /// Stop the connection of a server (after an edit, a disable or a delete).
    pub async fn evict(&self, account: &str, id: &str) {
        let slot = self.slots.lock().unwrap_or_else(|e| e.into_inner()).remove(&(account.to_string(), id.to_string()));
        if let Some(slot) = slot {
            if let Some(live) = slot.live.lock().await.take() {
                live.conn.close().await;
            }
        }
    }

    /// Call a tool, starting or replacing the connection as the policy says.
    pub async fn call(&self, app: &App, account: &str, resolved: &Resolved, tool: &str, args: Value) -> Result<CallOutput, McpError> {
        let slot = self.slot(account, &resolved.row.id);
        let mut live = slot.live.lock().await;
        let stale = match live.as_mut() {
            Some(current) => {
                current.stamp != resolved.row.updated_at || current.last_used.elapsed() > IDLE_AFTER || !current.conn.alive()
            }
            None => false,
        };
        if stale {
            if let Some(old) = live.take() {
                old.conn.close().await;
            }
        }
        if live.is_none() {
            {
                let mut health = slot.health.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(until) = health.backoff_until {
                    if Instant::now() < until {
                        let left = until.saturating_duration_since(Instant::now()).as_secs() + 1;
                        return Err(McpError::new(
                            "backoff",
                            format!("This server failed to start {MAX_FAILURES} times in a row; it is left alone for {left} more seconds."),
                        ));
                    }
                    health.backoff_until = None;
                }
            }
            match Conn::connect(params(app, resolved).map_err(|e| clean(resolved, e))?).await {
                Ok(conn) => {
                    slot.health.lock().unwrap_or_else(|e| e.into_inner()).failures.clear();
                    *live = Some(Live { conn, stamp: resolved.row.updated_at, last_used: Instant::now() });
                }
                Err(error) => {
                    note_failure(&slot);
                    return Err(clean(resolved, error));
                }
            }
        }
        let Some(current) = live.as_mut() else {
            return Err(McpError::new("closed", "The server is not running."));
        };
        current.last_used = Instant::now();
        match current.conn.call_tool(tool, args).await {
            Ok(output) => Ok(output),
            Err(error) => {
                if matches!(error.code, "closed" | "timeout" | "too_large" | "not_mcp") || !current.conn.alive() {
                    if let Some(old) = live.take() {
                        old.conn.close().await;
                    }
                }
                Err(clean(resolved, error))
            }
        }
    }
}

fn note_failure(slot: &Slot) {
    let mut health = slot.health.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    health.failures.retain(|at| now.duration_since(*at) < FAILURE_WINDOW);
    health.failures.push(now);
    if health.failures.len() as u32 >= MAX_FAILURES {
        health.backoff_until = Some(now + BACKOFF);
        health.failures.clear();
    }
}
