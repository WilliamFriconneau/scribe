// SPDX-License-Identifier: AGPL-3.0-only
//! Scribe memory over STDIO for one agent session (#263).
//!
//! The server starts one process of this kind per provider session, outside
//! the agent sandbox (see `memory_session`). The process speaks MCP on
//! stdin/stdout, bound at start to one account, one space and one mode. The
//! agent only ever holds a pipe to it; it receives no database access, no
//! token, no data path and no environment variable naming any of them.
//!
//! The perimeter is enforced in this process, never by a prompt:
//!
//! - the tool list is an allow-list (the memory tools; no key, space, import,
//!   storage or administration tools), so there is no way to delegate upward
//!   or widen the scope from here;
//! - the request runs with a key restricted to the subtree of the bot (its
//!   space and the spaces below it) and its direct parent folder, read only in
//!   `ro` and read and write in `rw`, so the ordinary tool code refuses anything
//!   else;
//! - in addition every `space` named in the arguments is checked against the
//!   perimeter tree (the subtree and the direct parent folder) before the call,
//!   and refused calls are journaled;
//! - request lines, responses and the number of calls are bounded;
//! - every call is journaled with bot, session, space and outcome (never with
//!   the content of the note).
//!
//! Entry points: `scribe --bots-memory-stdio ...` ([`MEMORY_STDIO_ARG`]) is the
//! scoped process; `scribe --bots-memory-relay IN OUT` ([`MEMORY_RELAY_ARG`])
//! is the small command the provider is told to run as its MCP server, which
//! copies stdin/stdout to the two named pipes the server watches.

use super::perimeter::Tree;
use arcula_core::store::SpaceGrant;
use arcula_core::{KeyAuth, KeyScope, Store};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;

/// First argument of the scoped memory process.
pub const MEMORY_STDIO_ARG: &str = "--bots-memory-stdio";
/// First argument of the relay the provider runs as its MCP server.
pub const MEMORY_RELAY_ARG: &str = "--bots-memory-relay";

/// Tools that read. Everything the bot needs to find and open its notes.
pub const READ_TOOLS: &[&str] = &[
    "recall", "read", "list", "history", "tags", "spaces", "todo", "daily_read", "card_list", "card_read",
    "card_next", "base_list", "base_rows", "file_list", "file_get", LAWS_TOOL, SKILL_TOOL,
];
/// Tool answered by this process itself: the procedure of a skill of a role the bot wears
/// (docs/bots-roles.md). Read only.
pub const SKILL_TOOL: &str = "skill_read";
/// Tool answered by this process itself: the effective laws and truths of a folder of the
/// perimeter, read through the resolver (docs/laws-and-truths.md). Read only.
pub const LAWS_TOOL: &str = "laws_and_truths";
/// Tool answered by this process itself: files a request that is beyond the bot in the general
/// folder, so that it is never lost. It creates one ticket there and reads nothing.
pub const HANDOFF_TOOL: &str = "handoff";
/// Longest request text `handoff` accepts, in bytes: the body of a ticket holds it with room
/// for the two header lines.
const HANDOFF_TEXT_MAX: usize = arcula_core::tickets::BODY_MAX - 400;
/// Priority of a filed request: above 0, so that it is on the shared todo.
pub const HANDOFF_PRIORITY: i64 = 5;
/// Tools that write. Offered in read and write mode only.
pub const WRITE_TOOLS: &[&str] = &[
    "remember", "remember_many", "supersede", "retire", "pin", "tags_set", "confirm", "daily_append",
    "card_add", "card_comment", "card_move", "card_claim", "card_release", "card_renew", "card_block",
    "card_unblock", "card_assign", "card_retire", "base_add", "base_update", HANDOFF_TOOL,
];

/// Access mode of a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    ReadOnly,
    ReadWrite,
}

impl Mode {
    pub fn parse(text: &str) -> Option<Mode> {
        match text {
            "ro" => Some(Mode::ReadOnly),
            "rw" => Some(Mode::ReadWrite),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::ReadOnly => "ro",
            Mode::ReadWrite => "rw",
        }
    }
}

/// Bounds of one session.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Longest request line, in bytes.
    pub max_request_bytes: usize,
    /// Longest response, in bytes; a longer one is replaced by an error.
    pub max_response_bytes: usize,
    /// Calls accepted in the session.
    pub max_calls: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_request_bytes: 256 * 1024, max_response_bytes: 512 * 1024, max_calls: 5_000 }
    }
}

/// What a session is bound to.
#[derive(Clone, Debug)]
pub struct MemoryScope {
    pub account: String,
    /// The space of the bot: the root of its perimeter.
    pub space: String,
    pub mode: Mode,
    /// Tool names to keep out of the default set (only narrows). `None` keeps all.
    pub tools: Option<BTreeSet<String>>,
    pub session: String,
    /// The general folder, where `handoff` files requests and whose laws apply everywhere.
    pub general: String,
}

/// Why a scope could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum ScopeError {
    #[error("unknown account")]
    UnknownAccount,
    #[error("the memory is busy or locked")]
    Memory,
    #[error("unknown space `{0}`")]
    UnknownSpace(String),
    #[error("unknown tool `{0}`")]
    UnknownTool(String),
}

/// One journal line, written for every call.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CallRecord {
    pub at: i64,
    pub session: String,
    /// The bot, designated by its space.
    pub bot: String,
    /// Spaces named by the call (or the bot space when none).
    pub spaces: Vec<String>,
    pub tool: String,
    /// `ok`, `error` (the tool answered with an error) or `refused` (this process refused).
    pub outcome: &'static str,
    pub code: Option<String>,
    pub request_bytes: usize,
    pub response_bytes: usize,
}

pub trait CallJournal: Send + Sync {
    fn record(&self, record: &CallRecord);
}

/// Append-only JSON lines file.
pub struct FileCallJournal(PathBuf);

impl FileCallJournal {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        FileCallJournal(path.into())
    }
}

impl CallJournal for FileCallJournal {
    fn record(&self, record: &CallRecord) {
        let line = serde_json::to_string(record).unwrap_or_default();
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&self.0) {
            let _ = writeln!(file, "{line}");
        }
    }
}

#[derive(Default)]
pub struct MemoryCallJournal(Mutex<Vec<CallRecord>>);

impl MemoryCallJournal {
    pub fn records(&self) -> Vec<CallRecord> {
        self.0.lock().map(|r| r.clone()).unwrap_or_default()
    }
}

impl CallJournal for MemoryCallJournal {
    fn record(&self, record: &CallRecord) {
        if let Ok(mut records) = self.0.lock() {
            records.push(record.clone());
        }
    }
}

/// The scoped MCP endpoint.
pub struct ScopedMemory {
    app: crate::App,
    auth: KeyAuth,
    tree: Tree,
    /// The walled folder this bot lives in.
    wall: Option<String>,
    scope: MemoryScope,
    allowed: BTreeSet<String>,
    limits: Limits,
    journal: Box<dyn CallJournal>,
    calls: usize,
}

fn refusal(code: &str, message: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": json!({ "error": { "code": code, "detail": message } }).to_string() }],
        "isError": true
    })
}

/// Names under keys that designate a space, anywhere in the arguments.
fn named_spaces(value: &Value, found: &mut Vec<String>, depth: usize) {
    if depth > 8 {
        return;
    }
    match value {
        Value::Object(map) => {
            for (key, item) in map {
                if key.contains("space") || matches!(key.as_str(), "also_in" | "parent" | "from" | "to") {
                    match item {
                        Value::String(name) => found.push(name.clone()),
                        Value::Array(names) => found.extend(names.iter().filter_map(|n| n.as_str().map(str::to_string))),
                        _ => {}
                    }
                }
                named_spaces(item, found, depth + 1);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| named_spaces(item, found, depth + 1)),
        _ => {}
    }
}

impl ScopedMemory {
    /// Open the memory of the account at `db_path` and bind it to `scope`.
    pub fn open(db_path: &Path, scope: MemoryScope, limits: Limits, journal: Box<dyn CallJournal>) -> Result<Self, ScopeError> {
        Self::open_walled(db_path, scope, &[], limits, journal)
    }

    /// Like [`ScopedMemory::open`], with walled folders: what is in one is read only by the bots
    /// inside it, and their `handoff` requests are filed there instead of the general folder.
    pub fn open_walled(db_path: &Path, scope: MemoryScope, walled: &[String], limits: Limits, journal: Box<dyn CallJournal>) -> Result<Self, ScopeError> {
        let store = Store::open(db_path).map_err(|_| ScopeError::Memory)?;
        if !store.account_exists(&scope.account).map_err(|_| ScopeError::Memory)? {
            return Err(ScopeError::UnknownAccount);
        }
        let app = crate::app_at(store, false, db_path.to_path_buf());
        let memory = app.memory(&scope.account).ok_or(ScopeError::Memory)?;
        let state = memory.state().map_err(|_| ScopeError::Memory)?;
        let spaces = super::api::visible(&state, &scope.account);
        drop(memory);
        let mut spaces = spaces;
        let all = Tree::new(&spaces);
        if !all.contains(&scope.space) {
            return Err(ScopeError::UnknownSpace(scope.space.clone()));
        }
        let chain = |name: &str| std::iter::once(name.to_string()).chain(all.ancestors(name)).collect::<Vec<_>>();
        let own = chain(&scope.space);
        // The outermost wall around this bot, if any.
        let wall = own.iter().rev().find(|name| walled.contains(name)).cloned();
        spaces.retain(|name, _| chain(name).iter().all(|a| !walled.contains(a) || own.contains(a)));
        let tree = Tree::new(&spaces);
        let writable = scope.mode == Mode::ReadWrite;
        let mut grants: Vec<SpaceGrant> = tree
            .spaces()
            .filter(|name| tree.in_subtree(&scope.space, name))
            .map(|name| SpaceGrant { name: name.clone(), write: writable, deposit: false })
            .collect();
        if let Some(parent) = tree.parent_of(&scope.space) {
            grants.push(SpaceGrant { name: parent.to_string(), write: writable, deposit: false });
        }
        let rights = match scope.mode {
            Mode::ReadOnly => "read",
            Mode::ReadWrite => "read write",
        };
        let auth = KeyAuth {
            account: scope.account.clone(),
            key_id: String::new(),
            name: format!("bot:{}", scope.space),
            scope: KeyScope::Memory,
            expires_at: None,
            spaces: Some(grants),
            rights: Some(rights.to_string()),
            workouts: false,
            entries: false,
        };
        let mut default: BTreeSet<String> = READ_TOOLS.iter().map(|s| s.to_string()).collect();
        // Tickets are not notes: a bot works its tickets inside its perimeter in either mode.
        default.extend(super::tickets::TOOL_NAMES.iter().map(|s| s.to_string()));
        if scope.mode == Mode::ReadWrite {
            default.extend(WRITE_TOOLS.iter().map(|s| s.to_string()));
        }
        let allowed = match &scope.tools {
            None => default,
            Some(asked) => {
                if let Some(unknown) = asked.iter().find(|t| !default.contains(*t)) {
                    return Err(ScopeError::UnknownTool(unknown.clone()));
                }
                asked.clone()
            }
        };
        Ok(ScopedMemory { app, auth, tree, wall, scope, allowed, limits, journal, calls: 0 })
    }

    pub fn allowed_tools(&self) -> &BTreeSet<String> {
        &self.allowed
    }

    fn record(&self, tool: &str, spaces: Vec<String>, outcome: &'static str, code: Option<String>, request: usize, response: usize) {
        self.journal.record(&CallRecord {
            at: arcula_core::now(),
            session: self.scope.session.clone(),
            bot: self.scope.space.clone(),
            spaces: if spaces.is_empty() { vec![self.scope.space.clone()] } else { spaces },
            tool: tool.to_string(),
            outcome,
            code,
            request_bytes: request,
            response_bytes: response,
        });
    }

    fn error(id: Value, code: i64, message: &str) -> Value {
        json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
    }

    /// Handle one request line. `None` for a notification.
    pub fn handle_line(&mut self, line: &str) -> Option<Value> {
        if line.len() > self.limits.max_request_bytes {
            self.record("", vec![], "refused", Some("request_too_large".into()), line.len(), 0);
            return Some(Self::error(Value::Null, -32600, "request too large"));
        }
        let request: Value = match serde_json::from_str(line) {
            Ok(request) => request,
            Err(_) => return Some(Self::error(Value::Null, -32700, "parse error")),
        };
        let id = request.get("id")?.clone();
        let method = request.get("method").and_then(Value::as_str).unwrap_or("");
        match method {
            "tools/list" => {
                let mut reply = crate::mcp::dispatch(&self.app, &self.auth, &request)?;
                if let Some(tools) = reply["result"]["tools"].as_array_mut() {
                    tools.retain(|tool| tool["name"].as_str().is_some_and(|name| self.allowed.contains(name)));
                    if self.allowed.contains(LAWS_TOOL) {
                        tools.push(json!({
                            "name": LAWS_TOOL,
                            "description": "Laws (rules to follow) and truths (facts that hold) of a folder, inherited from the general folder and the folders above it. Read only. Defaults to your own folder.",
                            "inputSchema": { "type": "object", "properties": { "space": { "type": "string" } } },
                        }));
                    }
                    if self.allowed.contains(SKILL_TOOL) {
                        tools.push(json!({
                            "name": SKILL_TOOL,
                            "description": "Read the procedure of one skill of a role you wear, by its name (the list is in your instructions). Read only.",
                            "inputSchema": { "type": "object", "properties": { "name": { "type": "string" } }, "required": ["name"] },
                        }));
                    }
                    if self.allowed.contains(HANDOFF_TOOL) {
                        tools.push(json!({
                            "name": HANDOFF_TOOL,
                            "description": "File a request that is beyond your folder or your tools (another folder, a new project, the server, a message to someone) so that it is followed up and never lost. It creates a ticket in the general folder. Then tell the user the folder and the ticket number.",
                            "inputSchema": {
                                "type": "object", "additionalProperties": false, "required": ["title", "text"],
                                "properties": {
                                    "title": { "type": "string", "description": "One short line." },
                                    "text": { "type": "string", "description": "The request, with everything needed to act on it, in the user's words." },
                                    "for_whom": { "type": "string", "description": "Who or which folder it is for, if known." },
                                },
                            },
                        }));
                    }
                    for (name, description) in super::tickets::TOOL_HELP {
                        if self.allowed.contains(*name) {
                            tools.push(json!({
                                "name": name,
                                "description": description,
                                "inputSchema": { "type": "object", "additionalProperties": true },
                            }));
                        }
                    }
                }
                Some(reply)
            }
            "tools/call" => Some(self.call(id, &request, line.len())),
            "initialize" | "ping" => crate::mcp::dispatch(&self.app, &self.auth, &request),
            _ => Some(Self::error(id, -32601, "method not found")),
        }
    }

    /// The effective laws and truths of `space` (already checked against the perimeter), as text
    /// plus the size report: the chain of the folder and the roles its bot wears, resolved as
    /// for its prompt.
    fn laws(&self, space: &str) -> Value {
        let Some(memory) = self.app.memory(&self.scope.account) else { return refusal("unavailable", "The memory is busy.") };
        let Ok(state) = memory.state() else { return refusal("unavailable", "The memory is busy.") };
        let tree = arcula_core::laws::Tree::new(super::api::visible(&state, &self.scope.account), Some(&self.scope.general));
        let Some(roles) = super::roles_of(&memory, &state, &self.scope.account, space, &self.scope.general) else {
            return refusal("unavailable", "The memory is busy.");
        };
        let effective = arcula_core::laws::effective_with(&state, &self.scope.account, &tree, space, arcula_core::laws::Budget::default(), &roles.items);
        let body = json!({
            "space": space,
            "text": arcula_core::laws::render(&effective),
            "size": effective.size,
            "notices": effective.notices.iter().map(|n| n.message.clone()).collect::<Vec<_>>(),
        });
        json!({ "content": [{ "type": "text", "text": body.to_string() }] })
    }

    /// The procedure of a skill of a role the bot of this folder wears. Only the roles of this
    /// folder are read: the resolver computes them, the argument is just a skill name.
    fn skill(&self, name: &str) -> Value {
        let Some(store) = self.app.memory(&self.scope.account) else { return refusal("unavailable", "The memory is busy.") };
        let Ok(state) = store.state() else { return refusal("unavailable", "The memory is busy.") };
        let Some(roles) = super::roles_of(&store, &state, &self.scope.account, &self.scope.space, &self.scope.general) else {
            return refusal("unavailable", "The memory is busy.");
        };
        match roles.skill(name) {
            Some((role, skill)) => {
                let procedure: String = skill.procedure.chars().take(arcula_core::roles::SKILL_READ_CHARS).collect();
                let body = json!({ "role": role.name, "skill": skill.name, "description": skill.description, "procedure": procedure });
                json!({ "content": [{ "type": "text", "text": body.to_string() }] })
            }
            None => refusal("unknown_skill", "No skill of that name in the roles you wear."),
        }
    }

    /// Files a request in the general folder (the bot's own folder when there is none). The
    /// only thing a bot can do outside its perimeter, and it is write only.
    fn handoff(&self, input: &Value) -> Value {
        let field = |name: &str| input.get(name).and_then(Value::as_str).map(str::trim).unwrap_or("");
        let (title, text, for_whom) = (field("title"), field("text"), field("for_whom"));
        if title.is_empty() || text.is_empty() {
            return refusal("invalid", "`title` and `text` are needed.");
        }
        if text.len() > HANDOFF_TEXT_MAX {
            return refusal("invalid", "`text` is too long: summarise the request.");
        }
        let general = match &self.wall {
            Some(wall) => wall,
            None if self.tree.contains(&self.scope.general) => &self.scope.general,
            None => &self.scope.space,
        };
        let Some(store) = self.app.memory(&self.scope.account) else { return refusal("unavailable", "The memory is busy.") };
        let Ok(state) = store.state() else { return refusal("unavailable", "The memory is busy.") };
        let label = |space: &str| super::api::label_of(&state, &self.scope.account, space);
        let title = clip_bytes(&format!("[{}] {title}", label(&self.scope.space)), arcula_core::tickets::TITLE_MAX);
        let mut body = format!("from: {}\n", self.scope.space);
        if !for_whom.is_empty() {
            let for_whom: String = for_whom.chars().take(80).collect();
            body.push_str(&format!("for: {for_whom}\n"));
        }
        body.push('\n');
        body.push_str(text);
        let actor = arcula_core::tickets::Actor::Bot(self.scope.space.clone());
        let scope = [general.clone()];
        match store.ticket_create_with(&self.scope.account, &scope, general, &title, &body, None, HANDOFF_PRIORITY, &actor, arcula_core::now()) {
            Ok(ticket) => {
                let filed = json!({ "filed": { "ticket": ticket.id, "folder": general, "folder_label": label(general), "title": ticket.title } });
                json!({ "content": [{ "type": "text", "text": filed.to_string() }] })
            }
            Err(error) => {
                let failure = super::tickets::Failure::from(error);
                refusal(failure.code, &failure.message)
            }
        }
    }

    /// A `ticket_*` call of the bot of this folder, inside its perimeter (the folder, the
    /// folders below it and the direct parent folder); the creator of a ticket is recorded
    /// as its author.
    fn ticket(&self, tool: &str, input: &Value) -> Value {
        use super::tickets::{Ctx, Tool};
        let Some(store) = self.app.memory(&self.scope.account) else { return refusal("unavailable", "The memory is busy.") };
        let ctx = Ctx {
            store: &store,
            tree: &self.tree,
            account: &self.scope.account,
            root: &self.scope.space,
            actor: arcula_core::tickets::Actor::Bot(self.scope.space.clone()),
            run: None,
            parent: self.tree.parent_of(&self.scope.space),
        };
        match Tool::parse(tool, input).map_err(|m| (400u16, "invalid", m)).and_then(|t| t.run(&ctx).map_err(|f| (f.status, f.code, f.message))) {
            Ok((value, _)) => json!({ "content": [{ "type": "text", "text": value.to_string() }] }),
            Err((_, code, message)) => refusal(code, &message),
        }
    }

    fn call(&mut self, id: Value, request: &Value, request_bytes: usize) -> Value {
        let params = &request["params"];
        let tool = params.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        let mut spaces = Vec::new();
        named_spaces(&params["arguments"], &mut spaces, 0);
        let reply = |this: &Self, result: Value, outcome, code: Option<String>| {
            let response = json!({ "jsonrpc": "2.0", "id": id, "result": result });
            let size = response.to_string().len();
            this.record(&tool, spaces.clone(), outcome, code, request_bytes, size);
            response
        };
        self.calls += 1;
        if self.calls > self.limits.max_calls {
            return reply(self, refusal("session_call_limit", "This session reached its call limit."), "refused", Some("session_call_limit".into()));
        }
        if !self.allowed.contains(&tool) {
            return reply(self, refusal("tool_not_allowed", "This tool is not available in this session."), "refused", Some("tool_not_allowed".into()));
        }
        for name in &spaces {
            if let Err(denied) = self.tree.authorize_folder_bot(&self.scope.space, name) {
                return reply(self, refusal(denied.code, "That space is outside the perimeter of this session."), "refused", Some(denied.code.into()));
            }
        }
        let mut result = if tool == LAWS_TOOL {
            self.laws(params["arguments"]["space"].as_str().unwrap_or(&self.scope.space))
        } else if tool == SKILL_TOOL {
            self.skill(params["arguments"]["name"].as_str().unwrap_or(""))
        } else if super::tickets::is_ticket_tool(&tool) {
            self.ticket(&tool, &params["arguments"])
        } else if tool == HANDOFF_TOOL {
            self.handoff(&params["arguments"])
        } else {
            match crate::mcp::dispatch(&self.app, &self.auth, request) {
                Some(response) => response["result"].clone(),
                None => refusal("no_answer", "No answer."),
            }
        };
        if result.is_null() {
            result = refusal("no_answer", "No answer.");
        }
        let size = result.to_string().len();
        if size > self.limits.max_response_bytes {
            return reply(self, refusal("response_too_large", "The answer is too large; narrow the request."), "refused", Some("response_too_large".into()));
        }
        let failed = result["isError"] == json!(true);
        let code = failed
            .then(|| result["content"][0]["text"].as_str().and_then(|t| serde_json::from_str::<Value>(t).ok()))
            .flatten()
            .and_then(|v| v["error"]["code"].as_str().map(str::to_string));
        reply(self, result, if failed { "error" } else { "ok" }, code)
    }
}

/// The start of `text` that holds in `max` bytes, cut between two characters.
pub(crate) fn clip_bytes(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

enum Line {
    Text(String),
    TooLong,
}

/// Read one line of at most `max` bytes; the rest of a longer line is skipped.
fn read_bounded(reader: &mut impl BufRead, max: usize) -> std::io::Result<Option<Line>> {
    let mut buffer = Vec::new();
    let mut too_long = false;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Ok(if buffer.is_empty() && !too_long { None } else { Some(finish(buffer, too_long)) });
        }
        let (take, done) = match chunk.iter().position(|b| *b == b'\n') {
            Some(at) => (at + 1, true),
            None => (chunk.len(), false),
        };
        if !too_long {
            if buffer.len() + take > max + 1 {
                too_long = true;
                buffer.clear();
            } else {
                buffer.extend_from_slice(&chunk[..take]);
            }
        }
        reader.consume(take);
        if done {
            return Ok(Some(finish(buffer, too_long)));
        }
    }
}

fn finish(buffer: Vec<u8>, too_long: bool) -> Line {
    if too_long {
        Line::TooLong
    } else {
        Line::Text(String::from_utf8_lossy(&buffer).trim_end().to_string())
    }
}

/// Serve requests from `reader` until it ends.
pub fn serve(mut memory: ScopedMemory, mut reader: impl BufRead, mut writer: impl Write) -> std::io::Result<()> {
    let max = memory.limits.max_request_bytes;
    while let Some(line) = read_bounded(&mut reader, max)? {
        let response = match line {
            Line::TooLong => {
                memory.record("", vec![], "refused", Some("request_too_large".into()), max + 1, 0);
                Some(ScopedMemory::error(Value::Null, -32600, "request too large"))
            }
            Line::Text(text) if text.is_empty() => None,
            Line::Text(text) => memory.handle_line(&text),
        };
        if let Some(response) = response {
            serde_json::to_writer(&mut writer, &response)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
    }
    Ok(())
}

fn flag(args: &[OsString], name: &str) -> Option<String> {
    let at = args.iter().position(|a| a == name)?;
    args.get(at + 1)?.to_str().map(str::to_string)
}

/// `--bots-memory-stdio --db P --account A --space S --mode ro|rw --session ID
/// [--general NAME] [--walled a,b] [--tools a,b] [--journal PATH]`. Called by `main` before anything starts.
pub fn memory_stdio_main(args: Vec<OsString>) -> ExitCode {
    let parsed = (|| {
        let scope = MemoryScope {
            account: flag(&args, "--account")?,
            space: flag(&args, "--space")?,
            mode: Mode::parse(&flag(&args, "--mode")?)?,
            tools: flag(&args, "--tools").map(|t| t.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect()),
            session: flag(&args, "--session")?,
            general: flag(&args, "--general").unwrap_or_else(|| super::config::DEFAULT_GENERAL_SPACE.to_string()),
        };
        Some((PathBuf::from(flag(&args, "--db")?), scope, flag(&args, "--journal").map(PathBuf::from)))
    })();
    let Some((db, scope, journal)) = parsed else {
        eprintln!("memory-stdio: missing or invalid arguments");
        return ExitCode::from(2);
    };
    let journal: Box<dyn CallJournal> = match journal {
        Some(path) => Box::new(FileCallJournal::new(path)),
        None => Box::new(MemoryCallJournal::default()),
    };
    let walled: Vec<String> = flag(&args, "--walled").map(|w| w.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect()).unwrap_or_default();
    let memory = match ScopedMemory::open_walled(&db, scope, &walled, Limits::default(), journal) {
        Ok(memory) => memory,
        Err(error) => {
            eprintln!("memory-stdio: {error}");
            return ExitCode::from(1);
        }
    };
    match serve(memory, std::io::stdin().lock(), std::io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::from(1),
    }
}

/// Provider-facing description of the memory server, neutral across providers.
/// Each provider plugin renders it in its own configuration format.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct McpStdioEntry {
    /// Name the provider lists the server under.
    pub name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    /// Always empty: nothing the agent needs is passed through the environment.
    pub env: std::collections::BTreeMap<String, String>,
}

impl McpStdioEntry {
    /// The widespread `mcpServers` JSON shape (`command`, `args`, `env`).
    pub fn mcp_servers_json(&self) -> Value {
        json!({ "mcpServers": { &self.name: { "command": self.command, "args": self.args, "env": self.env } } })
    }
}

/// `--bots-memory-relay IN OUT`: copy stdin to the pipe `IN` and the pipe
/// `OUT` to stdout. It holds no secret and opens no database; it runs inside
/// the sandbox as the command of the provider's MCP entry.
pub fn relay_main(args: Vec<OsString>) -> ExitCode {
    let [inbound, outbound] = args.as_slice() else { return ExitCode::from(2) };
    let (Ok(mut to_server), Ok(mut from_server)) =
        (std::fs::OpenOptions::new().write(true).open(inbound), std::fs::File::open(outbound))
    else {
        return ExitCode::from(1);
    };
    let reader = std::thread::spawn(move || {
        let mut stdout = std::io::stdout();
        let mut buffer = [0u8; 8192];
        loop {
            match std::io::Read::read(&mut from_server, &mut buffer) {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    if stdout.write_all(&buffer[..n]).and_then(|()| stdout.flush()).is_err() {
                        return;
                    }
                }
            }
        }
    });
    let mut stdin = std::io::stdin().lock();
    let mut buffer = [0u8; 8192];
    loop {
        match std::io::Read::read(&mut stdin, &mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if to_server.write_all(&buffer[..n]).and_then(|()| to_server.flush()).is_err() {
                    break;
                }
            }
        }
    }
    drop(reader);
    ExitCode::SUCCESS
}
