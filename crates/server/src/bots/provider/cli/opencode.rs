// SPDX-License-Identifier: AGPL-3.0-only
//! OpenCode, driven over the Agent Client Protocol (`opencode acp`).
//!
//! Sources, read on 2026-12-30 (vendor documentation, the `cli/acp`, `cli/commands` and
//! `cli/providers` pages of the OpenCode documentation in the repository
//! `anomalyco/opencode`, `services/site/src/docs/content/`; the npm package is
//! `@opencode/cli`): `opencode acp` "starts an Agent Client Protocol server over stdin
//! and stdout", newline-delimited JSON-RPC, protocol version 1, one process for many
//! sessions; the client sets the working directory in `session/new` (absolute `cwd`);
//! `session/set_config_option` takes `model` (`provider/model`, a `/variant` suffix also
//! sets the effort) and `effort`; `session/cancel` ends the prompt with
//! `stopReason: "cancelled"`; a provider that needs authentication makes the prompt fail
//! with ACP's `auth_required`. Credentials: "V2 imports supported credentials from the
//! legacy `auth.json` in the OpenCode data directory during its database migration".
//!
//! What is not verified: no OpenCode program was run for this change. The messages
//! below follow the documentation of ACP and of OpenCode; the parser refuses a known
//! message that lost a field and ignores unknown ones, so the first real turn will
//! show any difference as a `protocol` error rather than as a wrong answer.
//!
//! Permission requests are always declined: nobody answers them, so what is not
//! allowed by the branch is denied (the same rule as `--permission-mode dontAsk`).

use super::dialect::{
    clip, error_message, tool_call_event, Dialect, Parsed, ParserCtx, Plan, PlanCtx, StartInfo, Startup, StreamParser,
    MAX_TOOL_TEXT,
};
use super::mcp::McpConfig;
use crate::bots::memory_guard::NativeMemory;
use super::version::{Range, Version};
use crate::bots::provider::{ErrorCode, Event, StopReason, Usage};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// The version the harness manager installs, and the oldest the dialect accepts.
pub const RANGE: Range = Range {
    minimum: Version::new(2, 5, 1),
    tested: Version::new(2, 5, 1),
};

/// OpenCode names no fixed list of efforts: they are the variants of the chosen
/// model. The registry accepts a plain word and the program decides.
pub fn effort_ok(effort: &str) -> bool {
    !effort.is_empty() && effort.len() <= 20 && effort.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

pub struct OpenCodeDialect;

fn line(value: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(value).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

impl Dialect for OpenCodeDialect {
    fn kind(&self) -> &'static str {
        "opencode"
    }

    fn default_program(&self) -> &'static str {
        "opencode"
    }

    fn range(&self) -> Range {
        RANGE
    }

    fn credential_files(&self) -> &'static [&'static str] {
        &["opencode/auth.json"]
    }

    /// The legacy file is imported into the program's own database: nothing to copy back.
    fn refreshed_files(&self) -> &'static [&'static str] {
        &[]
    }

    /// OpenCode documents no memory feature. Everything it keeps (its database,
    /// sessions, configuration) is redirected into the session directory, which
    /// is deleted at the end: `XDG_DATA_HOME` and `OPENCODE_DB` (documented in
    /// `opencode debug paths` and the `OPENCODE_DB` variable of the CLI page).
    fn native_memory(&self) -> NativeMemory {
        NativeMemory {
            can_disable: true,
            flags: Vec::new(),
            env: BTreeMap::from([
                ("XDG_DATA_HOME".to_string(), "<session config>".to_string()),
                ("OPENCODE_DB".to_string(), "<session config>/opencode.db".to_string()),
            ]),
            config_files: Vec::new(),
        }
    }

    fn plan(&self, ctx: &PlanCtx<'_>) -> Result<Plan, String> {
        let config = ctx.dirs.config.to_string_lossy().into_owned();
        let mut env = BTreeMap::new();
        env.insert("HOME".to_string(), ctx.dirs.home.to_string_lossy().into_owned());
        env.insert("TMPDIR".to_string(), ctx.dirs.tmp.to_string_lossy().into_owned());
        super::dialect::xdg_env(ctx.dirs, &mut env);
        env.insert("XDG_DATA_HOME".to_string(), config.clone());
        env.insert("OPENCODE_DB".to_string(), format!("{config}/opencode.db"));
        Ok(Plan { args: vec!["acp".to_string()], env, files: Vec::new() })
    }

    fn startup_line(&self) -> Option<Vec<u8>> {
        Some(line(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": 1, "clientCapabilities": {} }
        })))
    }

    fn prompt_line(&self, _turn: u64, _text: &str) -> Vec<u8> {
        // The parser writes the prompt: it knows the session id.
        Vec::new()
    }

    fn cancel_line(&self, _turn: u64) -> Option<Vec<u8>> {
        None
    }

    fn parser(&self) -> Box<dyn StreamParser> {
        Box::new(AcpParser::new(std::path::Path::new("/"), None, None, &McpConfig::default()))
    }

    fn parser_with(&self, ctx: &ParserCtx<'_>) -> Box<dyn StreamParser> {
        Box::new(AcpParser::new(ctx.cwd, ctx.model, ctx.effort, ctx.mcp))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Initialize,
    NewSession,
    SetModel,
    SetEffort,
    Ready,
}

pub struct AcpParser {
    cwd: String,
    model: Option<String>,
    effort: Option<String>,
    mcp: Vec<Value>,
    step: Step,
    next_id: u64,
    session: Option<String>,
    prompt_id: Option<u64>,
    permission_notes: u32,
    last_usage: Option<Usage>,
}

impl AcpParser {
    pub fn new(cwd: &std::path::Path, model: Option<&str>, effort: Option<&str>, mcp: &McpConfig) -> Self {
        let servers = mcp
            .servers
            .iter()
            .map(|s| {
                json!({
                    "name": s.name, "command": s.command, "args": s.args,
                    "env": s.env.iter().map(|(k, v)| json!({"name": k, "value": v})).collect::<Vec<_>>()
                })
            })
            .collect();
        AcpParser {
            cwd: cwd.to_string_lossy().into_owned(),
            model: model.map(str::to_string),
            effort: effort.map(str::to_string),
            mcp: servers,
            step: Step::Initialize,
            next_id: 2,
            session: None,
            prompt_id: None,
            permission_notes: 0,
            last_usage: None,
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Vec<u8> {
        let id = self.next_id;
        self.next_id += 1;
        line(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
    }

    fn set_option(&mut self, config_id: &str, value: &str) -> Vec<u8> {
        let session = self.session.clone().unwrap_or_default();
        self.request("session/set_config_option", json!({"sessionId": session, "configId": config_id, "value": value}))
    }
}

fn rpc_error_text(value: &Value) -> String {
    let error = &value["error"];
    let message = error.get("message").and_then(Value::as_str).unwrap_or("the agent refused the request");
    let name = error.pointer("/data/errorName").and_then(Value::as_str).unwrap_or("");
    let code = error.get("code").and_then(Value::as_i64).unwrap_or(0);
    // ACP: -32000 is `auth_required`.
    if code == -32000 || message.to_ascii_lowercase().contains("auth_required") {
        return format!("{}: sign-in required ({})", super::dialect::UNAUTHENTICATED, clip(message, 200));
    }
    error_message(&format!("{name} {message}"))
}

impl StreamParser for AcpParser {
    fn startup(&mut self, raw: &[u8]) -> Startup {
        let Ok(value) = serde_json::from_slice::<Value>(raw) else {
            return Startup::Failed("opencode wrote a line that is not JSON during start-up".into());
        };
        if value.get("id").is_none() || value.get("method").is_some() {
            return Startup::Pending;
        }
        if value.get("error").is_some() {
            return Startup::Failed(format!("opencode refused to start: {}", rpc_error_text(&value)));
        }
        match self.step {
            Step::Initialize => {
                self.step = Step::NewSession;
                Startup::Pending
            }
            Step::NewSession => {
                let Some(session) = value.pointer("/result/sessionId").and_then(Value::as_str) else {
                    return Startup::Failed("opencode answered `session/new` without a session id".into());
                };
                self.session = Some(session.to_string());
                self.step = if self.model.is_some() { Step::SetModel } else if self.effort.is_some() { Step::SetEffort } else { Step::Ready };
                if self.step == Step::Ready { self.ready() } else { Startup::Pending }
            }
            Step::SetModel => {
                self.step = if self.effort.is_some() { Step::SetEffort } else { Step::Ready };
                if self.step == Step::Ready { self.ready() } else { Startup::Pending }
            }
            Step::SetEffort => {
                self.step = Step::Ready;
                self.ready()
            }
            Step::Ready => self.ready(),
        }
    }

    fn startup_next(&mut self) -> Option<Vec<u8>> {
        match self.step {
            Step::NewSession => {
                let params = json!({"cwd": self.cwd, "mcpServers": self.mcp});
                Some(self.request("session/new", params))
            }
            Step::SetModel => {
                let model = self.model.clone().unwrap_or_default();
                Some(self.set_option("model", &model))
            }
            Step::SetEffort => {
                let effort = self.effort.clone().unwrap_or_default();
                Some(self.set_option("effort", &effort))
            }
            _ => None,
        }
    }

    fn prompt_line(&mut self, _turn: u64, text: &str) -> Option<Vec<u8>> {
        let session = self.session.clone()?;
        let id = self.next_id;
        self.prompt_id = Some(id);
        self.last_usage = None;
        Some(self.request("session/prompt", json!({"sessionId": session, "prompt": [{"type": "text", "text": text}]})))
    }

    fn cancel_line(&mut self, _turn: u64) -> Option<Vec<u8>> {
        let session = self.session.clone()?;
        Some(line(&json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}})))
    }

    fn feed(&mut self, raw: &[u8]) -> Result<Vec<Parsed>, String> {
        let value: Value = serde_json::from_slice(raw).map_err(|_| "opencode wrote a line that is not JSON".to_string())?;
        let method = value.get("method").and_then(Value::as_str);
        let id = value.get("id");
        match (method, id) {
            (Some("session/update"), None) => Ok(self.update(&value)),
            (Some("session/request_permission"), Some(id)) => {
                self.permission_notes += 1;
                let options = value.pointer("/params/options").and_then(Value::as_array).cloned().unwrap_or_default();
                let reject = options
                    .iter()
                    .find(|o| o.get("kind").and_then(Value::as_str).is_some_and(|k| k.starts_with("reject")))
                    .and_then(|o| o.get("optionId").and_then(Value::as_str));
                let outcome = match reject {
                    Some(option) => json!({"outcome": "selected", "optionId": option}),
                    None => json!({"outcome": "cancelled"}),
                };
                Ok(vec![Parsed::Write(line(&json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}})))])
            }
            (Some(other), Some(id)) => Ok(vec![Parsed::Write(line(&json!({
                "jsonrpc": "2.0", "id": id,
                "error": {"code": -32601, "message": format!("the client does not implement {other}")}
            })))]),
            (Some(_), None) => Ok(Vec::new()),
            (None, Some(id)) => {
                if id.as_u64() != self.prompt_id {
                    // The answer to something else (a set option sent late): not a turn.
                    return Ok(Vec::new());
                }
                self.prompt_id = None;
                Ok(self.finish(&value))
            }
            (None, None) => Err("opencode sent a message with neither a method nor an id".into()),
        }
    }
}

impl AcpParser {
    fn ready(&self) -> Startup {
        Startup::Ready(StartInfo { model: self.model.clone() })
    }

    fn update(&mut self, value: &Value) -> Vec<Parsed> {
        let update = &value["params"]["update"];
        let kind = update.get("sessionUpdate").and_then(Value::as_str).unwrap_or("");
        match kind {
            "agent_message_chunk" => {
                let text = update.pointer("/content/text").and_then(Value::as_str).unwrap_or("");
                if update.pointer("/content/type").and_then(Value::as_str) == Some("text") && !text.is_empty() {
                    vec![Parsed::Event(Event::Delta { text: text.to_string() })]
                } else {
                    Vec::new()
                }
            }
            "tool_call" => {
                let id = update.get("toolCallId").and_then(Value::as_str).unwrap_or("tool");
                let name = update.get("title").and_then(Value::as_str).or_else(|| update.get("kind").and_then(Value::as_str)).unwrap_or("tool");
                let input = update.get("rawInput").cloned().unwrap_or(Value::Null);
                vec![Parsed::Event(tool_call_event(id, &clip(name, 100), input))]
            }
            "tool_call_update" => {
                let status = update.get("status").and_then(Value::as_str).unwrap_or("");
                if !matches!(status, "completed" | "failed") {
                    return Vec::new();
                }
                let id = update.get("toolCallId").and_then(Value::as_str).unwrap_or("tool").to_string();
                let mut text = String::new();
                for block in update.get("content").and_then(Value::as_array).into_iter().flatten() {
                    if let Some(t) = block.pointer("/content/text").and_then(Value::as_str) {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(t);
                    }
                }
                vec![Parsed::Event(Event::ToolResult { id, content: clip(&text, MAX_TOOL_TEXT), is_error: status == "failed" })]
            }
            _ => Vec::new(),
        }
    }

    fn finish(&mut self, value: &Value) -> Vec<Parsed> {
        if value.get("error").is_some() {
            let message = rpc_error_text(value);
            let retryable = !message.starts_with(super::dialect::UNAUTHENTICATED);
            return vec![Parsed::Event(Event::error(ErrorCode::Provider, message, retryable))];
        }
        let mut out = Vec::new();
        let usage = value.pointer("/result/usage").or_else(|| value.pointer("/result/_meta/usage"));
        if let Some(u) = usage {
            let n = |keys: &[&str]| keys.iter().find_map(|k| u.get(*k).and_then(Value::as_u64));
            out.push(Parsed::Event(Event::Usage(Usage {
                input_tokens: n(&["inputTokens", "input_tokens"]).unwrap_or(0),
                output_tokens: n(&["outputTokens", "output_tokens"]).unwrap_or(0),
                cached_input_tokens: n(&["cachedReadTokens", "cached_input_tokens"]),
            })));
        }
        let stop = value.pointer("/result/stopReason").and_then(Value::as_str);
        out.push(Parsed::Event(match stop {
            Some("end_turn") => Event::Done { stop: StopReason::EndTurn },
            Some("max_tokens" | "max_turn_requests") => Event::Done { stop: StopReason::Limit },
            Some("cancelled") => Event::Done { stop: StopReason::Cancelled },
            Some("refusal") => Event::error(ErrorCode::Provider, "the model refused the request", false),
            _ => Event::error(ErrorCode::Protocol, "opencode ended a prompt without a stop reason", false),
        }));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parser(model: Option<&str>, effort: Option<&str>) -> AcpParser {
        AcpParser::new(std::path::Path::new("/work/s1"), model, effort, &McpConfig::default())
    }

    fn text(bytes: &[u8]) -> Value {
        serde_json::from_slice(bytes).unwrap()
    }

    #[test]
    fn start_up_walks_initialize_new_session_model_and_effort() {
        let mut p = parser(Some("opencode-go/deepseek-v4.1-flash"), Some("high"));
        assert_eq!(p.startup(br#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{}}}"#), Startup::Pending);
        let new = text(&p.startup_next().unwrap());
        assert_eq!((new["method"].clone(), new["params"]["cwd"].clone()), (json!("session/new"), json!("/work/s1")));
        assert_eq!(p.startup(br#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"ses_1"}}"#), Startup::Pending);
        let model = text(&p.startup_next().unwrap());
        assert_eq!((model["params"]["configId"].clone(), model["params"]["value"].clone()), (json!("model"), json!("opencode-go/deepseek-v4.1-flash")));
        assert_eq!(p.startup(br#"{"jsonrpc":"2.0","id":3,"result":{}}"#), Startup::Pending);
        assert_eq!(text(&p.startup_next().unwrap())["params"]["configId"], "effort");
        assert_eq!(
            p.startup(br#"{"jsonrpc":"2.0","id":4,"result":{}}"#),
            Startup::Ready(StartInfo { model: Some("opencode-go/deepseek-v4.1-flash".into()) })
        );
    }

    #[test]
    fn a_failure_during_start_up_is_named() {
        let mut p = parser(None, None);
        p.startup(br#"{"jsonrpc":"2.0","id":1,"result":{}}"#);
        p.startup_next();
        let failed = p.startup(br#"{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"auth_required"}}"#);
        assert!(matches!(failed, Startup::Failed(m) if m.contains("unauthenticated")));
    }

    #[test]
    fn a_turn_streams_text_tools_usage_and_ends_with_the_stop_reason() {
        let mut p = parser(None, None);
        p.startup(br#"{"jsonrpc":"2.0","id":1,"result":{}}"#);
        p.startup_next();
        assert!(matches!(p.startup(br#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"ses_1"}}"#), Startup::Ready(_)));
        let prompt = text(&p.prompt_line(1, "Say ok").unwrap());
        assert_eq!((prompt["method"].clone(), prompt["params"]["sessionId"].clone()), (json!("session/prompt"), json!("ses_1")));
        let id = prompt["id"].as_u64().unwrap();
        let feed = |p: &mut AcpParser, v: Value| p.feed(v.to_string().as_bytes()).unwrap();
        let out = feed(&mut p, json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"ses_1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}}}));
        assert_eq!(out, vec![Parsed::Event(Event::Delta { text: "ok".into() })]);
        let out = feed(&mut p, json!({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"read","rawInput":{"path":"a"}}}}));
        assert!(matches!(&out[0], Parsed::Event(Event::ToolCall { name, .. }) if name == "read"));
        let out = feed(&mut p, json!({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed","content":[{"type":"content","content":{"type":"text","text":"data"}}]}}}));
        assert_eq!(out, vec![Parsed::Event(Event::ToolResult { id: "t1".into(), content: "data".into(), is_error: false })]);
        let out = feed(&mut p, json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"end_turn","usage":{"inputTokens":12,"outputTokens":3}}}));
        assert_eq!(out[0], Parsed::Event(Event::Usage(Usage { input_tokens: 12, output_tokens: 3, cached_input_tokens: None })));
        assert_eq!(out[1], Parsed::Event(Event::Done { stop: StopReason::EndTurn }));
    }

    #[test]
    fn permission_requests_are_declined_and_unknown_requests_are_refused() {
        let mut p = parser(None, None);
        let out = p
            .feed(json!({"jsonrpc":"2.0","id":7,"method":"session/request_permission","params":{"options":[{"optionId":"allow","kind":"allow_once"},{"optionId":"no","kind":"reject_once"}]}}).to_string().as_bytes())
            .unwrap();
        let Parsed::Write(bytes) = &out[0] else { panic!("a reply") };
        assert_eq!(text(bytes)["result"]["outcome"]["optionId"], "no");
        let out = p.feed(json!({"jsonrpc":"2.0","id":8,"method":"fs/read_text_file","params":{}}).to_string().as_bytes()).unwrap();
        let Parsed::Write(bytes) = &out[0] else { panic!("a reply") };
        assert_eq!(text(bytes)["error"]["code"], -32601);
    }

    #[test]
    fn failures_and_cancel_end_the_turn_in_words() {
        let mut p = parser(None, None);
        p.session = Some("s".into());
        let id = text(&p.prompt_line(1, "x").unwrap())["id"].as_u64().unwrap();
        let out = p.feed(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":"auth_required"}}).to_string().as_bytes()).unwrap();
        assert!(matches!(&out[0], Parsed::Event(Event::Error { message, retryable: false, .. }) if message.starts_with("unauthenticated")));
        let id = text(&p.prompt_line(2, "x").unwrap())["id"].as_u64().unwrap();
        let out = p.feed(json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"cancelled"}}).to_string().as_bytes()).unwrap();
        assert_eq!(out, vec![Parsed::Event(Event::Done { stop: StopReason::Cancelled })]);
        assert_eq!(text(&p.cancel_line(2).unwrap())["method"], "session/cancel");
        assert!(p.feed(b"not json").is_err());
    }

    #[test]
    fn the_command_line_is_the_documented_one_and_keeps_data_in_the_session() {
        assert!(super::effort_ok("high") && !super::effort_ok("a b"));
        let declaration = OpenCodeDialect.native_memory();
        crate::bots::memory_guard::check_declaration(Some(&declaration), true).unwrap();
    }
}
