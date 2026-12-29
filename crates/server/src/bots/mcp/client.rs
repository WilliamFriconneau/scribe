// SPDX-License-Identifier: AGPL-3.0-only
//! A minimal MCP client: JSON-RPC 2.0 over a STDIO child process (newline-delimited) or over
//! Streamable HTTP (a POST per message, answered by JSON or by a server-sent event stream).
//!
//! Only what the registry needs is spoken: `initialize`, `notifications/initialized`,
//! `tools/list` (with pagination) and `tools/call`. Anything a server asks of its client
//! (sampling, roots, elicitation) is answered with "method not found", so a server cannot make
//! Scribe run a model or read a file. Every wait has a timeout, every message and every output
//! has a size cap, and a server that does not speak the protocol gets a plain error.
//!
//! Not supported (declared in the PR): the legacy HTTP+SSE transport of the 2024-11-05
//! specification, OAuth for remote servers, resources and prompts.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};

use crate::bots::sandbox::{Confinement, LaunchSpec};

/// Protocol versions this client accepts, newest first (the first is offered).
pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
/// Longest single message accepted from a server, in bytes.
pub const MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
const MAX_TOOLS: usize = 500;
const MAX_PAGES: usize = 20;
const MAX_MESSAGES_PER_REQUEST: usize = 2000;
const STDERR_KEEP: usize = 2048;

/// A failure, with a stable code for the interface and a message safe to show (no secret: the
/// caller redacts before it leaves the manager).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpError {
    pub code: &'static str,
    pub message: String,
}

impl McpError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        McpError { code, message: message.into() }
    }
}

impl std::fmt::Display for McpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub server_name: String,
    pub server_version: String,
    pub protocol: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    /// `readOnlyHint` true and `destructiveHint` not true. Without annotations: not read only.
    pub read_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallOutput {
    pub text: String,
    /// The server reported a tool-level error (`isError`).
    pub is_error: bool,
    pub truncated: bool,
}

/// How to reach a server.
pub enum Target {
    Stdio { confinement: Confinement, spec: LaunchSpec, cwd: std::path::PathBuf },
    Http { url: String, headers: Vec<(String, String)> },
}

pub struct Params {
    pub target: Target,
    pub connect_timeout: Duration,
    pub call_timeout: Duration,
    pub max_output: usize,
}

pub struct Conn {
    transport: Transport,
    next_id: u64,
    call_timeout: Duration,
    max_output: usize,
    pub info: Info,
    tools_declared: bool,
    broken: bool,
}

enum Transport {
    Stdio(Box<StdioConn>),
    Http(HttpConn),
}

struct StdioConn {
    child: Child,
    stdin: Option<ChildStdin>,
    out: BufReader<ChildStdout>,
    stderr: Arc<Mutex<String>>,
    /// The start of what the process printed that was not JSON-RPC.
    junk: String,
}

#[derive(Clone)]
struct HttpConn {
    agent: ureq::Agent,
    url: String,
    headers: Vec<(String, String)>,
    session: Arc<Mutex<Option<String>>>,
    protocol: Arc<Mutex<Option<String>>>,
}

fn short(text: &str, max: usize) -> String {
    let flat: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let mut out: String = flat.chars().take(max).collect();
    if flat.chars().count() > max {
        out.push('…');
    }
    out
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

impl Conn {
    /// Connect, initialize and announce readiness. The whole handshake is bounded by
    /// `connect_timeout`.
    pub async fn connect(params: Params) -> Result<Conn, McpError> {
        let Params { target, connect_timeout, call_timeout, max_output } = params;
        let transport = match target {
            Target::Stdio { confinement, spec, cwd } => Transport::Stdio(Box::new(start_stdio(&confinement, &spec, &cwd)?)),
            Target::Http { url, headers } => {
                let agent: ureq::Agent = ureq::Agent::config_builder()
                    .timeout_global(Some(call_timeout.max(connect_timeout)))
                    // A redirect would carry the credential headers to another host.
                    .max_redirects(0)
                    .http_status_as_error(false)
                    .build()
                    .into();
                Transport::Http(HttpConn {
                    agent,
                    url,
                    headers,
                    session: Arc::new(Mutex::new(None)),
                    protocol: Arc::new(Mutex::new(None)),
                })
            }
        };
        let mut conn = Conn {
            transport,
            next_id: 1,
            call_timeout,
            max_output,
            info: Info::default(),
            tools_declared: true,
            broken: false,
        };
        match tokio::time::timeout(connect_timeout, conn.handshake()).await {
            Ok(Ok(())) => Ok(conn),
            Ok(Err(error)) => {
                conn.close().await;
                Err(error)
            }
            Err(_) => {
                let detail = conn.diagnostics();
                conn.close().await;
                Err(McpError::new(
                    "timeout",
                    format!("The server did not answer the handshake within {} s.{detail}", connect_timeout.as_secs().max(1)),
                ))
            }
        }
    }

    pub fn alive(&mut self) -> bool {
        if self.broken {
            return false;
        }
        match &mut self.transport {
            Transport::Stdio(stdio) => matches!(stdio.child.try_wait(), Ok(None)),
            Transport::Http(_) => true,
        }
    }

    fn diagnostics(&self) -> String {
        match &self.transport {
            Transport::Stdio(stdio) => {
                let text = stdio.stderr.lock().map(|s| s.clone()).unwrap_or_default();
                let mut out = String::new();
                if !stdio.junk.trim().is_empty() {
                    out.push_str(&format!(" The process printed text that is not JSON-RPC (\"{}\"): is this an MCP server started in STDIO mode?", stdio.junk.trim()));
                }
                if !text.trim().is_empty() {
                    out.push_str(&format!(" Server output on stderr: {}", short(text.trim(), 400)));
                }
                out
            }
            Transport::Http(_) => String::new(),
        }
    }

    async fn handshake(&mut self) -> Result<(), McpError> {
        let result = self
            .request(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSIONS[0],
                    "capabilities": {},
                    "clientInfo": { "name": "scribe", "version": env!("CARGO_PKG_VERSION") },
                }),
                None,
            )
            .await?;
        let protocol = result.get("protocolVersion").and_then(Value::as_str);
        let Some(protocol) = protocol else {
            return Err(McpError::new(
                "not_mcp",
                "The answer to `initialize` has no protocolVersion: this is not an MCP server.",
            ));
        };
        if !PROTOCOL_VERSIONS.contains(&protocol) {
            return Err(McpError::new(
                "protocol",
                format!("The server speaks MCP version `{}`, which this client does not support.", short(protocol, 40)),
            ));
        }
        if !result.get("capabilities").is_some_and(Value::is_object) {
            return Err(McpError::new("not_mcp", "The answer to `initialize` has no capabilities object."));
        }
        self.tools_declared = result["capabilities"].get("tools").is_some();
        let server = result.get("serverInfo").cloned().unwrap_or(Value::Null);
        self.info = Info {
            server_name: short(server.get("name").and_then(Value::as_str).unwrap_or(""), 80),
            server_version: short(server.get("version").and_then(Value::as_str).unwrap_or(""), 40),
            protocol: protocol.to_string(),
        };
        if let Transport::Http(http) = &self.transport {
            if let Ok(mut slot) = http.protocol.lock() {
                *slot = Some(protocol.to_string());
            }
        }
        self.notify("notifications/initialized", json!({})).await
    }

    /// Every tool of the server, following the pagination cursor (bounded).
    pub async fn list_tools(&mut self) -> Result<Vec<Tool>, McpError> {
        if !self.tools_declared {
            return Ok(Vec::new());
        }
        let mut tools: Vec<Tool> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let params = match &cursor {
                Some(cursor) => json!({ "cursor": cursor }),
                None => json!({}),
            };
            let result = match self.request("tools/list", params, Some(self.call_timeout)).await {
                Ok(result) => result,
                // A server that lists no tools capability may refuse the method.
                Err(error) if error.code == "server_error" && error.message.starts_with("-32601") && tools.is_empty() => {
                    return Ok(Vec::new());
                }
                Err(error) => return Err(error),
            };
            let Some(list) = result.get("tools").and_then(Value::as_array) else {
                return Err(McpError::new("not_mcp", "The answer to `tools/list` has no `tools` array."));
            };
            for item in list {
                let Some(name) = item.get("name").and_then(Value::as_str).filter(|n| !n.is_empty() && n.len() <= 200) else {
                    continue;
                };
                let annotations = item.get("annotations");
                let flag = |key: &str| annotations.and_then(|a| a.get(key)).and_then(Value::as_bool);
                let read_only = flag("readOnlyHint") == Some(true) && flag("destructiveHint") != Some(true);
                tools.push(Tool {
                    name: name.to_string(),
                    description: item.get("description").and_then(Value::as_str).unwrap_or("").to_string(),
                    input_schema: item.get("inputSchema").cloned().filter(Value::is_object).unwrap_or_else(|| json!({})),
                    read_only,
                });
                if tools.len() >= MAX_TOOLS {
                    return Ok(tools);
                }
            }
            match result.get("nextCursor").and_then(Value::as_str).filter(|c| !c.is_empty()) {
                Some(next) => cursor = Some(next.to_string()),
                None => break,
            }
        }
        Ok(tools)
    }

    /// Call a tool. The output is cut to the size cap of the server.
    pub async fn call_tool(&mut self, name: &str, arguments: Value) -> Result<CallOutput, McpError> {
        let result = self
            .request("tools/call", json!({ "name": name, "arguments": arguments }), Some(self.call_timeout))
            .await?;
        Ok(render_result(&result, self.max_output))
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<(), McpError> {
        let message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        match &mut self.transport {
            Transport::Stdio(stdio) => write_line(stdio, &message).await,
            Transport::Http(http) => {
                let http = http.clone();
                let sent = tokio::task::spawn_blocking(move || http_post(&http, &message, None)).await;
                match sent {
                    Ok(Ok(_)) => Ok(()),
                    Ok(Err(error)) => Err(error),
                    Err(_) => Err(McpError::new("closed", "The HTTP worker stopped.")),
                }
            }
        }
    }

    /// Send a request and wait for its answer. A timeout leaves the stream out of step, so the
    /// connection is marked broken and the manager replaces it.
    async fn request(&mut self, method: &str, params: Value, timeout: Option<Duration>) -> Result<Value, McpError> {
        let id = self.next_id;
        self.next_id += 1;
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let work = self.exchange(id, message);
        let outcome = match timeout {
            Some(limit) => match tokio::time::timeout(limit, work).await {
                Ok(outcome) => outcome,
                Err(_) => {
                    self.broken = true;
                    return Err(McpError::new("timeout", format!("`{method}` took longer than {} s.", limit.as_secs().max(1))));
                }
            },
            None => work.await,
        };
        if matches!(&outcome, Err(error) if matches!(error.code, "closed" | "timeout")) {
            self.broken = true;
        }
        outcome
    }

    async fn exchange(&mut self, id: u64, message: Value) -> Result<Value, McpError> {
        match &mut self.transport {
            Transport::Stdio(stdio) => {
                write_line(stdio, &message).await?;
                for _ in 0..MAX_MESSAGES_PER_REQUEST {
                    let line = read_line(stdio).await?;
                    let Ok(value) = serde_json::from_str::<Value>(&line) else {
                        if stdio.junk.len() < 200 {
                            stdio.junk.push_str(&short(&line, 100));
                            stdio.junk.push(' ');
                        }
                        continue;
                    };
                    if let Some(answer) = interpret(&value, id) {
                        // A request of the server (it has a method and an id) gets a refusal.
                        return answer;
                    }
                    if value.get("method").is_some() && value.get("id").is_some() {
                        let reply = refuse_request(&value);
                        write_line(stdio, &reply).await?;
                    }
                }
                Err(not_protocol(&stdio.junk))
            }
            Transport::Http(http) => {
                let http = http.clone();
                let body = message.clone();
                let messages = tokio::task::spawn_blocking(move || http_post(&http, &body, Some(id)))
                    .await
                    .map_err(|_| McpError::new("closed", "The HTTP worker stopped."))??;
                for value in &messages {
                    if let Some(answer) = interpret(value, id) {
                        return answer;
                    }
                }
                Err(McpError::new("not_mcp", "The server answered, but not with a JSON-RPC response to the request."))
            }
        }
    }

    /// Stop the server: ask politely (close its input), then kill its process group.
    pub async fn close(mut self) {
        match &mut self.transport {
            Transport::Stdio(stdio) => {
                drop(stdio.stdin.take());
                let pid = stdio.child.id();
                if tokio::time::timeout(Duration::from_millis(300), stdio.child.wait()).await.is_err() {
                    if let Some(pid) = pid {
                        kill_group(pid);
                    }
                    let _ = stdio.child.start_kill();
                    let _ = tokio::time::timeout(Duration::from_secs(2), stdio.child.wait()).await;
                } else if let Some(pid) = pid {
                    // The main process left; its children must not outlive it.
                    kill_group(pid);
                }
            }
            Transport::Http(http) => {
                let http = http.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let session = http.session.lock().ok().and_then(|s| s.clone());
                    if let Some(session) = session {
                        let mut request = http.agent.delete(&http.url).header("Mcp-Session-Id", &session);
                        for (name, value) in &http.headers {
                            request = request.header(name, value);
                        }
                        let _ = request.call();
                    }
                })
                .await;
            }
        }
    }
}

fn not_protocol(junk: &str) -> McpError {
    if junk.trim().is_empty() {
        McpError::new("not_mcp", "The server sent too many messages without answering the request.")
    } else {
        McpError::new(
            "not_mcp",
            format!("The process printed text that is not JSON-RPC and never answered: \"{}\". Is this an MCP server started in STDIO mode?", junk.trim()),
        )
    }
}

/// `Some(answer)` when the message is the response to `id`.
fn interpret(value: &Value, id: u64) -> Option<Result<Value, McpError>> {
    if value.get("method").is_some() || value.get("id") != Some(&json!(id)) {
        return None;
    }
    if let Some(error) = value.get("error") {
        let code = error.get("code").and_then(Value::as_i64).unwrap_or(0);
        let message = error.get("message").and_then(Value::as_str).unwrap_or("error");
        return Some(Err(McpError::new("server_error", format!("{code}: {}", short(message, 300)))));
    }
    match value.get("result") {
        Some(result) => Some(Ok(result.clone())),
        None => Some(Err(McpError::new("not_mcp", "A JSON-RPC response with neither result nor error."))),
    }
}

/// Answer to a request that the server sent to its client: `ping` is fine, the rest is refused.
fn refuse_request(request: &Value) -> Value {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    if request.get("method").and_then(Value::as_str) == Some("ping") {
        return json!({ "jsonrpc": "2.0", "id": id, "result": {} });
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Method not found" } })
}

async fn write_line(stdio: &mut StdioConn, message: &Value) -> Result<(), McpError> {
    let Some(stdin) = stdio.stdin.as_mut() else {
        return Err(McpError::new("closed", "The server is not running."));
    };
    let mut line = serde_json::to_vec(message).map_err(|_| McpError::new("protocol", "The request cannot be encoded."))?;
    line.push(b'\n');
    let written = async {
        stdin.write_all(&line).await?;
        stdin.flush().await
    };
    written.await.map_err(|_| closed(stdio, "The server closed its input"))
}

fn closed(stdio: &StdioConn, what: &str) -> McpError {
    let text = stdio.stderr.lock().map(|s| s.clone()).unwrap_or_default();
    let tail = if text.trim().is_empty() { String::new() } else { format!(" Its stderr says: {}", short(text.trim(), 400)) };
    McpError::new("closed", format!("{what}.{tail}"))
}

async fn read_line(stdio: &mut StdioConn) -> Result<String, McpError> {
    let mut buffer = Vec::new();
    let read = (&mut stdio.out).take(MAX_MESSAGE_BYTES as u64 + 1).read_until(b'\n', &mut buffer).await;
    match read {
        Ok(0) => {
            // Let the stderr drain finish before quoting it.
            tokio::time::sleep(Duration::from_millis(50)).await;
            let status = tokio::time::timeout(Duration::from_millis(500), stdio.child.wait()).await;
            let how = match status {
                Ok(Ok(status)) => format!("The server process ended ({status}) before answering"),
                _ => "The server closed its output before answering".to_string(),
            };
            Err(closed(stdio, &how))
        }
        Ok(_) if buffer.len() > MAX_MESSAGE_BYTES => {
            Err(McpError::new("too_large", format!("The server sent a message larger than {} MiB.", MAX_MESSAGE_BYTES >> 20)))
        }
        Ok(_) => Ok(String::from_utf8_lossy(&buffer).trim().to_string()),
        Err(_) => Err(closed(stdio, "Reading from the server failed")),
    }
}

/// The program must exist before the sandbox tries to run it: a missing executable is the most
/// common mistake and deserves its own message.
pub fn resolve_program(program: &str) -> Result<std::path::PathBuf, McpError> {
    let path = std::path::Path::new(program);
    let found = if program.contains('/') {
        path.is_file().then(|| path.to_path_buf())
    } else {
        std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths).map(|dir| dir.join(program)).find(|candidate| candidate.is_file())
        })
    };
    let found = found.ok_or_else(|| {
        McpError::new(
            "command_not_found",
            format!(
                "Executable not found: `{}`. Install it, or give the full path of the program in the Command field.",
                short(program, 120)
            ),
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let executable = std::fs::metadata(&found).map(|meta| meta.permissions().mode() & 0o111 != 0).unwrap_or(false);
        if !executable {
            return Err(McpError::new("command_not_found", format!("`{}` exists but is not executable.", short(program, 120))));
        }
    }
    Ok(found)
}

fn start_stdio(confinement: &Confinement, spec: &LaunchSpec, cwd: &std::path::Path) -> Result<StdioConn, McpError> {
    let mut command = confinement
        .command(spec, cwd)
        .map_err(|error| McpError::new("sandbox", format!("The sandbox refused to prepare the process: {error}")))?;
    command.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = confinement
        .spawn(&mut command)
        .map_err(|error| McpError::new("sandbox", format!("The process could not be started: {error}")))?;
    let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
        return Err(McpError::new("sandbox", "The process pipes are missing."));
    };
    let tail = Arc::new(Mutex::new(String::new()));
    let sink = tail.clone();
    tokio::spawn(async move {
        let mut reader = BufReader::new(stderr);
        let mut buffer = vec![0u8; 1024];
        while let Ok(n) = reader.read(&mut buffer).await {
            if n == 0 {
                break;
            }
            if let Ok(mut text) = sink.lock() {
                text.push_str(&String::from_utf8_lossy(&buffer[..n]));
                if text.len() > STDERR_KEEP {
                    let mut cut = text.len() - STDERR_KEEP;
                    while !text.is_char_boundary(cut) {
                        cut += 1;
                    }
                    text.drain(..cut);
                }
            }
        }
    });
    Ok(StdioConn { child, stdin: Some(stdin), out: BufReader::new(stdout), stderr: tail, junk: String::new() })
}

// ---- HTTP ------------------------------------------------------------------------------------

fn http_error(error: ureq::Error) -> McpError {
    let text = error.to_string();
    match error {
        ureq::Error::Timeout(_) => McpError::new("timeout", "The server did not answer in time."),
        ureq::Error::HostNotFound => McpError::new("unreachable", "The host name could not be resolved."),
        ureq::Error::ConnectionFailed => McpError::new("unreachable", "The connection was refused or could not be made."),
        _ => McpError::new("unreachable", format!("The request failed: {}", short(&text, 200))),
    }
}

/// One POST. Returns the JSON-RPC messages of the answer; for an event stream, reading stops as
/// soon as the response to `want` has been seen.
fn http_post(http: &HttpConn, body: &Value, want: Option<u64>) -> Result<Vec<Value>, McpError> {
    let mut request = http
        .agent
        .post(&http.url)
        .header("Accept", "application/json, text/event-stream");
    for (name, value) in &http.headers {
        request = request.header(name, value);
    }
    if let Some(session) = http.session.lock().ok().and_then(|s| s.clone()) {
        request = request.header("Mcp-Session-Id", &session);
    }
    if let Some(protocol) = http.protocol.lock().ok().and_then(|p| p.clone()) {
        request = request.header("MCP-Protocol-Version", &protocol);
    }
    let mut response = request.send_json(body).map_err(http_error)?;
    let status = response.status().as_u16();
    if let Some(session) = response.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
        if let Ok(mut slot) = http.session.lock() {
            *slot = Some(session.to_string());
        }
    }
    match status {
        200 | 201 => {}
        202 | 204 => return Ok(Vec::new()),
        401 | 403 => {
            return Err(McpError::new(
                "auth",
                format!("The server refused the credentials (HTTP {status}). Check the headers, and the token's rights."),
            ))
        }
        404 if http.session.lock().ok().is_some_and(|s| s.is_some()) => {
            return Err(McpError::new("closed", "The server forgot the session (HTTP 404)."))
        }
        400 | 404 | 405 | 406 | 415 => {
            return Err(McpError::new(
                "not_mcp",
                format!("HTTP {status}: this address does not look like a Streamable HTTP MCP endpoint. (The older HTTP+SSE transport is not supported.)"),
            ))
        }
        other => return Err(McpError::new("server_error", format!("The server answered HTTP {other}."))),
    }
    let kind = response.body().mime_type().unwrap_or("").to_ascii_lowercase();
    if kind == "text/event-stream" {
        let reader = response.body_mut().as_reader();
        let mut lines = std::io::BufRead::lines(std::io::BufReader::new(std::io::Read::take(reader, MAX_MESSAGE_BYTES as u64)));
        let mut messages = Vec::new();
        let mut data = String::new();
        let flush = |data: &mut String, messages: &mut Vec<Value>| -> bool {
            if data.is_empty() {
                return false;
            }
            let parsed = serde_json::from_str::<Value>(data);
            data.clear();
            if let Ok(value) = parsed {
                let done = want.is_some_and(|id| value.get("id") == Some(&json!(id)) && value.get("method").is_none());
                messages.push(value);
                return done;
            }
            false
        };
        while let Some(Ok(line)) = lines.next() {
            if line.is_empty() {
                if flush(&mut data, &mut messages) {
                    return Ok(messages);
                }
            } else if let Some(rest) = line.strip_prefix("data:") {
                if !data.is_empty() {
                    data.push('\n');
                }
                data.push_str(rest.strip_prefix(' ').unwrap_or(rest));
            }
        }
        flush(&mut data, &mut messages);
        return Ok(messages);
    }
    if kind != "application/json" && !kind.ends_with("+json") {
        return Err(McpError::new(
            "not_mcp",
            format!("The server answered `{}`, not JSON: this is not an MCP endpoint.", short(&kind, 60)),
        ));
    }
    let text = response
        .body_mut()
        .with_config()
        .limit(MAX_MESSAGE_BYTES as u64)
        .read_to_string()
        .map_err(|_| McpError::new("too_large", "The answer is too large or was cut."))?;
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Array(items)) => Ok(items),
        Ok(value) => Ok(vec![value]),
        Err(_) => Err(McpError::new("not_mcp", "The answer is not valid JSON.")),
    }
}

// ---- results ---------------------------------------------------------------------------------

/// Flatten a `tools/call` result to text, bounded. Images and other binary content are named and
/// not carried.
pub fn render_result(result: &Value, max: usize) -> CallOutput {
    let mut parts: Vec<String> = Vec::new();
    if let Some(items) = result.get("content").and_then(Value::as_array) {
        for item in items {
            let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
            match kind {
                "text" => parts.push(item.get("text").and_then(Value::as_str).unwrap_or("").to_string()),
                "image" | "audio" => parts.push(format!(
                    "[{kind} omitted: {}]",
                    short(item.get("mimeType").and_then(Value::as_str).unwrap_or("binary"), 40)
                )),
                "resource" => {
                    let resource = item.get("resource").cloned().unwrap_or(Value::Null);
                    match resource.get("text").and_then(Value::as_str) {
                        Some(text) => parts.push(text.to_string()),
                        None => parts.push(format!("[resource: {}]", short(resource.get("uri").and_then(Value::as_str).unwrap_or(""), 120))),
                    }
                }
                "resource_link" => parts.push(format!("[link: {}]", short(item.get("uri").and_then(Value::as_str).unwrap_or(""), 120))),
                _ => parts.push("[unsupported content omitted]".to_string()),
            }
        }
    }
    if parts.is_empty() {
        if let Some(structured) = result.get("structuredContent") {
            parts.push(structured.to_string());
        }
    }
    let mut text = parts.join("\n");
    let mut truncated = false;
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let more = text.len() - end;
        text.truncate(end);
        text.push_str(&format!("\n[output truncated: {more} more bytes]"));
        truncated = true;
    }
    CallOutput { text, is_error: result.get("isError").and_then(Value::as_bool).unwrap_or(false), truncated }
}

/// Header and environment helpers shared by the manager and the routes.
pub fn pairs(map: &BTreeMap<String, String>) -> Vec<(String, String)> {
    map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_is_flattened_and_cut() {
        let result = json!({ "content": [
            { "type": "text", "text": "hello" },
            { "type": "image", "data": "AAAA", "mimeType": "image/png" },
            { "type": "resource", "resource": { "uri": "file:///x", "text": "inner" } },
        ], "isError": true });
        let out = render_result(&result, 1000);
        assert_eq!(out.text, "hello\n[image omitted: image/png]\ninner");
        assert!(out.is_error && !out.truncated);
        let big = json!({ "content": [{ "type": "text", "text": "é".repeat(500) }] });
        let cut = render_result(&big, 101);
        assert!(cut.truncated && cut.text.contains("[output truncated"));
        assert!(cut.text.starts_with('é'));
    }

    #[test]
    fn requests_from_the_server_are_refused_except_ping() {
        assert_eq!(refuse_request(&json!({"id": 3, "method": "ping"}))["result"], json!({}));
        let refused = refuse_request(&json!({"id": 4, "method": "sampling/createMessage"}));
        assert_eq!(refused["error"]["code"], -32601);
    }

    #[test]
    fn only_the_matching_response_is_an_answer() {
        assert!(interpret(&json!({"jsonrpc":"2.0","method":"notifications/x"}), 1).is_none());
        assert!(interpret(&json!({"jsonrpc":"2.0","id":2,"result":{}}), 1).is_none());
        assert!(interpret(&json!({"jsonrpc":"2.0","id":1,"result":{"a":1}}), 1).unwrap().is_ok());
        assert_eq!(interpret(&json!({"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"no"}}), 1).unwrap().unwrap_err().code, "server_error");
    }

    #[test]
    fn a_missing_program_has_its_own_error() {
        let error = resolve_program("definitely-not-installed-xyz").unwrap_err();
        assert_eq!(error.code, "command_not_found");
        assert!(error.message.contains("Executable not found"));
        assert!(resolve_program("sh").is_ok());
    }
}
