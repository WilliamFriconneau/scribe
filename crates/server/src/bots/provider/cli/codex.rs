// SPDX-License-Identifier: AGPL-3.0-only
//! Codex, driven over `codex app-server`: newline-delimited JSON-RPC on standard
//! input and output, one process per session, one ephemeral thread.
//!
//! Sources: the JSON schema printed by `codex app-server generate-json-schema`
//! (Codex 0.180.0), a recorded turn of that version
//! (`fixtures/codex-0.180.0-text.jsonl`) and the configuration reference of the
//! repository `openai/codex`, read on 2026-12-31.
//!
//! Everything a session is allowed to do is written into its own
//! `CODEX_HOME/config.toml`: native memory, instruction files, web search,
//! connectors and sub-agents are off. A session reads only unless the branch
//! allows a shell or file editing tool; the shell is then confined by the
//! sandbox of the server, not by Codex's own.
//!
//! Approval requests are always declined: nobody answers them.

use super::dialect::{
    clip, error_message, tool_call_event, xdg_env, Dialect, Parsed, ParserCtx, Plan, PlanCtx, StartInfo, Startup,
    StreamParser, MAX_TOOL_TEXT, UNAUTHENTICATED,
};
use super::stage::StagedFile;
use super::version::{Range, Version};
use crate::bots::memory_guard::{ConfigFile, NativeMemory};
use crate::bots::provider::{ErrorCode, Event, StopReason, Usage};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// The version the harness manager installs, and the one the recorded turn comes from.
pub const RANGE: Range = Range {
    minimum: Version::new(0, 177, 4),
    tested: Version::new(0, 180, 0),
};

/// Values of `model_reasoning_effort`; the model decides which it accepts.
pub const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max", "ultra"];

/// Tool names of a branch that let the program run commands or change files.
const WRITE_TOOLS: &[&str] = &["Bash", "Edit", "Write"];

pub struct CodexDialect;

/// Settings every session gets; they keep native memory off (#266). Bundled skills are off too:
/// Codex writes them as files under its home, which the memory guard rightly refuses.
const MEMORY_OFF: &str = r#"project_doc_max_bytes = 0
[history]
persistence = "none"
[memories]
use_memories = false
generate_memories = false
[skills]
include_instructions = false
[skills.bundled]
enabled = false
"#;

const FEATURES_OFF: &[&str] = &[
    "memories",
    "apps",
    "plugins",
    "remote_plugin",
    "multi_agent",
    "multi_agent_v2",
    "goals",
    "image_generation",
    "browser_use",
    "computer_use",
];

fn line(value: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(value).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

/// A TOML basic string. JSON escapes are valid TOML; DEL is the one character
/// JSON leaves raw and TOML refuses.
fn toml_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into()).replace('\u{7f}', "\\u007F")
}

fn writes(tools: Option<&[String]>) -> bool {
    tools.is_some_and(|rules| {
        rules.iter().any(|r| WRITE_TOOLS.contains(&r.split('(').next().unwrap_or(r)))
    })
}

fn config_toml(ctx: &PlanCtx<'_>) -> String {
    let writes = writes(ctx.tools);
    let mut out = String::new();
    // Top level keys must come before the first table.
    out.push_str("cli_auth_credentials_store = \"file\"\napproval_policy = \"never\"\nweb_search = \"disabled\"\n");
    // Codex's own sandbox cannot nest inside the one of the server. Read-only
    // still refuses file edits; commands are switched off with the shell.
    out.push_str(if writes {
        "sandbox_mode = \"danger-full-access\"\n"
    } else {
        "sandbox_mode = \"read-only\"\n"
    });
    if let Some(model) = ctx.model {
        out.push_str(&format!("model = {}\n", toml_string(model)));
    }
    if let Some(effort) = ctx.effort {
        out.push_str(&format!("model_reasoning_effort = {}\n", toml_string(effort)));
    }
    if !ctx.system.is_empty() {
        out.push_str(&format!("developer_instructions = {}\n", toml_string(ctx.system)));
    }
    out.push_str(MEMORY_OFF);
    out.push_str("[agents]\nenabled = false\n[features]\n");
    for feature in FEATURES_OFF {
        out.push_str(&format!("{feature} = false\n"));
    }
    if !writes {
        out.push_str("shell_tool = false\nunified_exec = false\n");
    }
    for server in &ctx.mcp.servers {
        out.push_str(&format!(
            "[mcp_servers.{}]\ncommand = {}\nargs = [{}]\ndefault_tools_approval_mode = \"approve\"\n",
            server.name,
            toml_string(&server.command),
            server.args.iter().map(|a| toml_string(a)).collect::<Vec<_>>().join(", ")
        ));
        if !server.env.is_empty() {
            out.push_str(&format!("[mcp_servers.{}.env]\n", server.name));
            for (key, value) in &server.env {
                out.push_str(&format!("{} = {}\n", toml_string(key), toml_string(value)));
            }
        }
    }
    out
}

impl Dialect for CodexDialect {
    fn kind(&self) -> &'static str {
        "codex"
    }

    fn default_program(&self) -> &'static str {
        "codex"
    }

    fn range(&self) -> Range {
        RANGE
    }

    fn credential_files(&self) -> &'static [&'static str] {
        &["auth.json"]
    }

    fn refreshed_files(&self) -> &'static [&'static str] {
        &["auth.json"]
    }

    fn read_only_tools(&self) -> &'static [&'static str] {
        &["Read"]
    }

    fn native_memory(&self) -> NativeMemory {
        NativeMemory {
            can_disable: true,
            flags: ["--disable", "memories"].map(String::from).to_vec(),
            env: BTreeMap::from([("CODEX_HOME".to_string(), "<session config>".to_string())]),
            config_files: vec![ConfigFile { path: "config.toml".into(), content: MEMORY_OFF.into() }],
        }
    }

    fn plan(&self, ctx: &PlanCtx<'_>) -> Result<Plan, String> {
        if let Some(effort) = ctx.effort {
            if !EFFORTS.contains(&effort) {
                return Err(format!("effort {effort:?} is not one of {}", EFFORTS.join(", ")));
            }
        }
        let mut env = BTreeMap::new();
        env.insert("HOME".to_string(), ctx.dirs.home.to_string_lossy().into_owned());
        env.insert("TMPDIR".to_string(), ctx.dirs.tmp.to_string_lossy().into_owned());
        env.insert("CODEX_HOME".to_string(), ctx.dirs.config.to_string_lossy().into_owned());
        xdg_env(ctx.dirs, &mut env);
        Ok(Plan {
            args: ["app-server", "--disable", "memories"].map(String::from).to_vec(),
            env,
            files: vec![StagedFile { rel: "config.toml".into(), contents: config_toml(ctx).into_bytes() }],
        })
    }

    fn startup_line(&self) -> Option<Vec<u8>> {
        Some(line(&json!({
            "id": 1, "method": "initialize",
            "params": { "clientInfo": { "name": "scribe", "title": "Scribe", "version": env!("CARGO_PKG_VERSION") } }
        })))
    }

    fn prompt_line(&self, _turn: u64, _text: &str) -> Vec<u8> {
        // The parser writes the prompt: it knows the thread id.
        Vec::new()
    }

    fn cancel_line(&self, _turn: u64) -> Option<Vec<u8>> {
        None
    }

    fn parser(&self) -> Box<dyn StreamParser> {
        Box::new(AppServerParser::new(std::path::Path::new("/")))
    }

    fn parser_with(&self, ctx: &ParserCtx<'_>) -> Box<dyn StreamParser> {
        Box::new(AppServerParser::new(ctx.cwd))
    }
}

pub struct AppServerParser {
    cwd: String,
    initialized: bool,
    thread: Option<String>,
    turn: Option<String>,
    next_id: u64,
    prompt_id: Option<u64>,
    /// Token totals of the thread: now, and when the current turn started.
    total: (u64, u64, u64),
    before: (u64, u64, u64),
    /// The message the last delta of this turn belongs to.
    message: Option<String>,
}

/// A failed turn or request, in the words the callers can tell apart.
fn failure(error: &Value) -> String {
    let message = error.get("message").and_then(Value::as_str).unwrap_or("the agent refused the request");
    let info = error.get("codexErrorInfo").map(Value::to_string).unwrap_or_default();
    let low = format!("{message} {info}").to_ascii_lowercase();
    if low.contains("unauthorized") || low.contains("401") || low.contains("not logged in") || low.contains("sign in") {
        return format!("{UNAUTHENTICATED}: sign-in required ({})", clip(message, 200));
    }
    error_message(message)
}

impl AppServerParser {
    pub fn new(cwd: &std::path::Path) -> Self {
        AppServerParser {
            cwd: cwd.to_string_lossy().into_owned(),
            initialized: false,
            thread: None,
            turn: None,
            next_id: 2,
            prompt_id: None,
            total: (0, 0, 0),
            before: (0, 0, 0),
            message: None,
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Vec<u8> {
        let id = self.next_id;
        self.next_id += 1;
        line(&json!({"id": id, "method": method, "params": params}))
    }

    /// A request of the agent: decline what asks for a permission.
    fn answer(id: &Value, method: &str) -> Parsed {
        let reply = match method {
            "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                json!({"id": id, "result": {"decision": "decline"}})
            }
            "mcpServer/elicitation/request" => json!({"id": id, "result": {"action": "decline"}}),
            other => json!({"id": id, "error": {"code": -32601, "message": format!("the client does not implement {other}")}}),
        };
        Parsed::Write(line(&reply))
    }

    fn item(item: &Value, done: bool) -> Vec<Parsed> {
        let id = item.get("id").and_then(Value::as_str).unwrap_or("tool");
        let failed = item.get("status").and_then(Value::as_str) == Some("failed");
        let (name, input, output) = match item.get("type").and_then(Value::as_str).unwrap_or("") {
            "mcpToolCall" => {
                let server = item.get("server").and_then(Value::as_str).unwrap_or("mcp");
                let tool = item.get("tool").and_then(Value::as_str).unwrap_or("tool");
                let output = match item.get("error") {
                    Some(e) if !e.is_null() => e.to_string(),
                    _ => item
                        .pointer("/result/content")
                        .and_then(Value::as_array)
                        .map(|blocks| {
                            blocks.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n")
                        })
                        .unwrap_or_default(),
                };
                (format!("mcp__{server}__{tool}"), item.get("arguments").cloned().unwrap_or(Value::Null), output)
            }
            "commandExecution" => (
                "Bash".to_string(),
                json!({"command": item.get("command").cloned().unwrap_or(Value::Null)}),
                item.get("aggregatedOutput").and_then(Value::as_str).unwrap_or("").to_string(),
            ),
            "fileChange" => (
                "Edit".to_string(),
                json!({"changes": item.get("changes").cloned().unwrap_or(Value::Null)}),
                String::new(),
            ),
            _ => return Vec::new(),
        };
        if !done {
            return vec![Parsed::Event(tool_call_event(id, &clip(&name, 100), input))];
        }
        let is_error = failed || item.get("error").is_some_and(|e| !e.is_null());
        vec![Parsed::Event(Event::ToolResult { id: id.to_string(), content: clip(&output, MAX_TOOL_TEXT), is_error })]
    }

    fn finish(&mut self, turn: &Value) -> Vec<Parsed> {
        self.turn = None;
        self.prompt_id = None;
        let spent = (
            self.total.0.saturating_sub(self.before.0),
            self.total.1.saturating_sub(self.before.1),
            self.total.2.saturating_sub(self.before.2),
        );
        let mut out = Vec::new();
        if spent != (0, 0, 0) {
            out.push(Parsed::Event(Event::Usage(Usage {
                input_tokens: spent.0,
                output_tokens: spent.1,
                cached_input_tokens: Some(spent.2),
            })));
        }
        out.push(Parsed::Event(match turn.get("status").and_then(Value::as_str) {
            Some("completed") => Event::Done { stop: StopReason::EndTurn },
            Some("interrupted") => Event::Done { stop: StopReason::Cancelled },
            Some("failed") => {
                let message = failure(&turn["error"]);
                let retryable = !message.starts_with(UNAUTHENTICATED);
                Event::error(ErrorCode::Provider, message, retryable)
            }
            _ => Event::error(ErrorCode::Protocol, "codex ended a turn without a status", false),
        }));
        out
    }
}

impl StreamParser for AppServerParser {
    fn startup(&mut self, raw: &[u8]) -> Startup {
        let Ok(value) = serde_json::from_slice::<Value>(raw) else {
            return Startup::Failed("codex wrote a line that is not JSON during start-up".into());
        };
        if value.get("id").is_none() || value.get("method").is_some() {
            return Startup::Pending;
        }
        if value.get("error").is_some() {
            return Startup::Failed(format!("codex refused to start: {}", failure(&value["error"])));
        }
        if !self.initialized {
            self.initialized = true;
            return Startup::Pending;
        }
        let Some(thread) = value.pointer("/result/thread/id").and_then(Value::as_str) else {
            return Startup::Failed("codex answered `thread/start` without a thread id".into());
        };
        self.thread = Some(thread.to_string());
        let model = value.pointer("/result/model").and_then(Value::as_str).map(str::to_string);
        Startup::Ready(StartInfo { model })
    }

    fn startup_next(&mut self) -> Option<Vec<u8>> {
        if !self.initialized || self.thread.is_some() || self.next_id > 2 {
            return None;
        }
        let mut bytes = line(&json!({"method": "initialized"}));
        let params = json!({"cwd": self.cwd, "ephemeral": true});
        bytes.extend(self.request("thread/start", params));
        Some(bytes)
    }

    fn prompt_line(&mut self, _turn: u64, text: &str) -> Option<Vec<u8>> {
        let thread = self.thread.clone()?;
        self.turn = None;
        self.message = None;
        self.before = self.total;
        self.prompt_id = Some(self.next_id);
        Some(self.request("turn/start", json!({"threadId": thread, "input": [{"type": "text", "text": text}]})))
    }

    fn cancel_line(&mut self, _turn: u64) -> Option<Vec<u8>> {
        let (thread, turn) = (self.thread.clone()?, self.turn.clone()?);
        Some(self.request("turn/interrupt", json!({"threadId": thread, "turnId": turn})))
    }

    fn feed(&mut self, raw: &[u8]) -> Result<Vec<Parsed>, String> {
        let value: Value = serde_json::from_slice(raw).map_err(|_| "codex wrote a line that is not JSON".to_string())?;
        let params = &value["params"];
        match (value.get("method").and_then(Value::as_str), value.get("id")) {
            (Some(method), Some(id)) => Ok(vec![Self::answer(id, method)]),
            (Some("item/agentMessage/delta"), None) => {
                let text = params.get("delta").and_then(Value::as_str).ok_or("codex sent a delta without text")?;
                // A turn can hold several messages (a note, then the answer): keep them apart.
                let id = params.get("itemId").and_then(Value::as_str).unwrap_or("");
                let next = self.message.as_deref().is_some_and(|last| last != id);
                self.message = Some(id.to_string());
                let text = if next { format!("\n\n{text}") } else { text.to_string() };
                Ok(vec![Parsed::Event(Event::Delta { text })])
            }
            (Some("item/started"), None) => Ok(Self::item(&params["item"], false)),
            (Some("item/completed"), None) => Ok(Self::item(&params["item"], true)),
            (Some("thread/tokenUsage/updated"), None) => {
                let n = |key: &str| params.pointer(&format!("/tokenUsage/total/{key}")).and_then(Value::as_u64).unwrap_or(0);
                self.total = (n("inputTokens"), n("outputTokens"), n("cachedInputTokens"));
                Ok(Vec::new())
            }
            (Some("turn/started"), None) => {
                self.turn = params.pointer("/turn/id").and_then(Value::as_str).map(str::to_string);
                Ok(Vec::new())
            }
            (Some("turn/completed"), None) => Ok(self.finish(&params["turn"])),
            // Errors the program retries, and the rest, are not the end of a turn.
            (Some(_), None) => Ok(Vec::new()),
            (None, Some(id)) => {
                // A refused `turn/start` never sends `turn/completed`.
                if id.as_u64() == self.prompt_id && value.get("error").is_some() {
                    self.prompt_id = None;
                    let message = failure(&value["error"]);
                    let retryable = !message.starts_with(UNAUTHENTICATED);
                    return Ok(vec![Parsed::Event(Event::error(ErrorCode::Provider, message, retryable))]);
                }
                Ok(Vec::new())
            }
            (None, None) => Err("codex sent a message with neither a method nor an id".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(bytes: &[u8]) -> Vec<Value> {
        bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()).map(|l| serde_json::from_slice(l).unwrap()).collect()
    }

    fn started() -> AppServerParser {
        let mut p = AppServerParser::new(std::path::Path::new("/work/s1"));
        assert_eq!(p.startup(br#"{"id":1,"result":{"userAgent":"x"}}"#), Startup::Pending);
        let next = text(&p.startup_next().unwrap());
        assert_eq!(next[0]["method"], "initialized");
        assert_eq!((next[1]["method"].clone(), next[1]["params"]["cwd"].clone()), (json!("thread/start"), json!("/work/s1")));
        assert_eq!(p.startup(br#"{"method":"thread/started","params":{}}"#), Startup::Pending);
        assert!(p.startup_next().is_none());
        assert_eq!(
            p.startup(br#"{"id":2,"result":{"model":"gpt-6.3-astra","thread":{"id":"t1"}}}"#),
            Startup::Ready(StartInfo { model: Some("gpt-6.3-astra".into()) })
        );
        p
    }

    #[test]
    fn the_recorded_turn_of_codex_0_180_0_ends_with_text_usage_and_done() {
        let mut p = started();
        p.prompt_line(1, "Say ok").unwrap();
        let mut events = Vec::new();
        for raw in include_str!("fixtures/codex-0.180.0-text.jsonl").lines() {
            events.extend(p.feed(raw.as_bytes()).unwrap());
        }
        let said: String = events
            .iter()
            .filter_map(|e| match e {
                Parsed::Event(Event::Delta { text }) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(said, "ok");
        assert!(events.iter().any(|e| matches!(e, Parsed::Event(Event::Usage(u)) if u.input_tokens > 0 && u.output_tokens > 0)));
        assert_eq!(events.last(), Some(&Parsed::Event(Event::Done { stop: StopReason::EndTurn })));
    }

    #[test]
    fn two_messages_of_a_turn_do_not_run_together() {
        let mut p = started();
        p.prompt_line(1, "x").unwrap();
        let mut said = String::new();
        for (item, delta) in [("m1", "Looking"), ("m1", " it up."), ("m2", "BLUE")] {
            let raw = json!({"method":"item/agentMessage/delta","params":{"itemId":item,"delta":delta}}).to_string();
            for event in p.feed(raw.as_bytes()).unwrap() {
                if let Parsed::Event(Event::Delta { text }) = event {
                    said.push_str(&text);
                }
            }
        }
        assert_eq!(said, "Looking it up.\n\nBLUE");
    }

    #[test]
    fn memory_tools_are_reported_and_approvals_declined() {
        let mut p = started();
        let item = json!({"id":"c1","type":"mcpToolCall","server":"scribe","tool":"recall","arguments":{"query":"x"},"status":"completed","result":{"content":[{"type":"text","text":"found"}]}});
        let out = p.feed(json!({"method":"item/started","params":{"item":item}}).to_string().as_bytes()).unwrap();
        assert!(matches!(&out[0], Parsed::Event(Event::ToolCall { name, .. }) if name == "mcp__scribe__recall"));
        let out = p.feed(json!({"method":"item/completed","params":{"item":item}}).to_string().as_bytes()).unwrap();
        assert_eq!(out, vec![Parsed::Event(Event::ToolResult { id: "c1".into(), content: "found".into(), is_error: false })]);
        let out = p.feed(br#"{"id":9,"method":"item/commandExecution/requestApproval","params":{}}"#).unwrap();
        let Parsed::Write(bytes) = &out[0] else { panic!("a reply") };
        assert_eq!(text(bytes)[0]["result"]["decision"], "decline");
    }

    #[test]
    fn a_missing_sign_in_and_a_cancel_are_said_in_words() {
        let mut p = started();
        let prompt = text(&p.prompt_line(1, "x").unwrap());
        assert_eq!((prompt[0]["method"].clone(), prompt[0]["params"]["threadId"].clone()), (json!("turn/start"), json!("t1")));
        assert!(p.cancel_line(1).is_none(), "no turn id yet");
        p.feed(br#"{"method":"turn/started","params":{"turn":{"id":"u1"}}}"#).unwrap();
        assert_eq!(text(&p.cancel_line(1).unwrap())[0]["params"]["turnId"], "u1");
        let out = p
            .feed(br#"{"method":"turn/completed","params":{"turn":{"id":"u1","status":"failed","error":{"message":"401 Unauthorized"}}}}"#)
            .unwrap();
        assert!(matches!(&out[0], Parsed::Event(Event::Error { message, retryable: false, .. }) if message.starts_with(UNAUTHENTICATED)));
        assert!(p.feed(b"not json").is_err());
    }

    #[test]
    fn memory_is_declared_off_and_only_a_branch_with_a_shell_writes() {
        crate::bots::memory_guard::check_declaration(Some(&CodexDialect.native_memory()), true).unwrap();
        let rules = |names: &[&str]| names.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(!writes(None));
        assert!(!writes(Some(&rules(&["Read"]))));
        assert!(writes(Some(&rules(&["Bash(git *)"]))));
        assert_eq!(toml_string("a\"\n\u{7f}"), "\"a\\\"\\n\\u007F\"");
        assert!(MEMORY_OFF.contains("[skills.bundled]\nenabled = false"));
    }
}
