// SPDX-License-Identifier: AGPL-3.0-only
//! The pi coding agent, driven over its RPC mode.
//!
//! Sources (read on 2026-12-29, pi 1.10.0, repository `earendil-works/pi`):
//! `packages/coding-agent/docs/{rpc,rpc-commands,json,message-types,cli,mcp,
//! providers,configuration,environment-variables}.md`. See
//! `docs/bots-providers.md` for the table of what is used and where.
//!
//! `pi --mode rpc` reads JSON commands on stdin (one per line) and writes
//! responses and session events on stdout. One process serves one session; a
//! restart opens the same conversation again with `--session-id`.

use super::dialect::{
    clip, error_message, tool_call_event, xdg_env, Dialect, Parsed, Plan, PlanCtx, StartInfo, Startup,
    StreamParser, MAX_TOOL_TEXT, WIDGET_TOOL,
};
use super::stage::StagedFile;
use crate::bots::memory_guard::NativeMemory;
use super::version::{Range, Version};
use crate::bots::provider::{ErrorCode, Event, StopReason, Usage};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

/// Last version the fixtures were checked against, and the oldest version with
/// every flag used below (`--session-id`, `--no-approve`, `--offline`,
/// `--no-context-files`, `agent_settled`).
pub const RANGE: Range = Range {
    minimum: Version::new(1, 10, 0),
    tested: Version::new(1, 10, 0),
};

/// Thinking levels accepted by `--thinking` (docs/cli.md).
pub const THINKING_LEVELS: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh", "max"];

pub struct PiDialect;

impl Dialect for PiDialect {
    fn kind(&self) -> &'static str {
        "pi"
    }

    fn default_program(&self) -> &'static str {
        "pi"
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

    /// pi has no documented auto-memory feature. What it keeps (sessions, the
    /// agent directory) is redirected to the session directory, which is
    /// deleted at the end, and the discovery of instruction files, skills,
    /// prompt templates and extensions is switched off (docs/cli.md).
    fn native_memory(&self) -> NativeMemory {
        NativeMemory {
            can_disable: true,
            flags: [
                "--no-context-files",
                "--no-skills",
                "--no-prompt-templates",
                "--no-extensions",
                "--no-approve",
            ]
            .map(String::from)
            .to_vec(),
            env: BTreeMap::from([("PI_OFFLINE".to_string(), "1".to_string())]),
            config_files: Vec::new(),
        }
    }

    fn read_only_tools(&self) -> &'static [&'static str] {
        &["read", "grep", "find", "ls"]
    }

    fn plan(&self, ctx: &PlanCtx<'_>) -> Result<Plan, String> {
        let config = ctx.dirs.config.to_string_lossy().into_owned();
        let mut args: Vec<String> = vec![
            "--mode".into(),
            "rpc".into(),
            // Everything pi keeps (credentials, settings, sessions, MCP file)
            // lives in the staged config directory, which is deleted at the end.
            "--agent-dir".into(),
            config.clone(),
            "--session-dir".into(),
            format!("{config}/sessions"),
            "--session-id".into(),
            ctx.session_uuid.to_string(),
            // No network activity of its own (version check, model catalogue).
            "--offline".into(),
            // Ignore `.pi/` resources the workspace could carry.
            "--no-approve".into(),
            // Instructions come from Scribe, not from AGENTS.md or CLAUDE.md.
            "--no-context-files".into(),
            "--no-skills".into(),
            "--no-prompt-templates".into(),
            "--no-themes".into(),
        ];
        let mut files = Vec::new();
        if ctx.mcp.is_empty() {
            args.push("--no-extensions".into());
            args.push("--no-mcp".into());
        } else {
            // Extensions off, the built-in MCP support on (docs/cli.md).
            args.push("--no-extensions".into());
            args.push("-e".into());
            args.push("builtin:mcp".into());
            files.push(StagedFile {
                rel: "mcp.json".into(),
                contents: serde_json::to_vec_pretty(&ctx.mcp.render_pi()).map_err(|e| e.to_string())?,
            });
        }
        if let Some(model) = ctx.model {
            args.push("--model".into());
            args.push(model.to_string());
        }
        if let Some(effort) = ctx.effort {
            if !THINKING_LEVELS.contains(&effort) {
                return Err(format!("unknown thinking level {effort:?}"));
            }
            args.push("--thinking".into());
            args.push(effort.to_string());
        }
        if let Some(tools) = ctx.tools {
            // pi never declares to the model an MCP tool that no entry of `--tools` names
            // (docs/cli.md, "MCP tools"): a restricted bot would lose its memory without this.
            let mut names = tools.to_vec();
            names.extend(ctx.mcp.servers.iter().map(|server| format!("mcp__{}__*", server.name.replace('-', "_"))));
            args.push("--tools".into());
            args.push(names.join(","));
        }
        if !ctx.system.trim().is_empty() {
            files.push(StagedFile {
                rel: "system.txt".into(),
                contents: ctx.system.as_bytes().to_vec(),
            });
            args.push("--append-system-prompt".into());
            args.push(format!("{config}/system.txt"));
        }
        let mut env = BTreeMap::new();
        env.insert("PI_CODING_AGENT_DIR".into(), config.clone());
        env.insert("PI_CODING_AGENT_SESSION_DIR".into(), format!("{config}/sessions"));
        env.insert("PI_OFFLINE".into(), "1".into());
        env.insert("PI_SKIP_VERSION_CHECK".into(), "1".into());
        env.insert("HOME".into(), ctx.dirs.home.to_string_lossy().into_owned());
        env.insert("TMPDIR".into(), ctx.dirs.tmp.to_string_lossy().into_owned());
        xdg_env(ctx.dirs, &mut env);
        Ok(Plan { args, env, files })
    }

    /// Node reads its OpenSSL configuration at start-up and stops with
    /// "OpenSSL configuration error" when it cannot (seen under the sandbox).
    fn system_read_only(&self) -> &'static [&'static str] {
        &["/etc/ssl/openssl.cnf", "/etc/ssl/ct_log_list.cnf"]
    }

    fn startup_line(&self) -> Option<Vec<u8>> {
        Some(line(&json!({"id": "start", "type": "get_state"})))
    }

    fn prompt_line(&self, turn: u64, text: &str) -> Vec<u8> {
        line(&json!({"id": format!("t{turn}"), "type": "prompt", "message": text}))
    }

    fn cancel_line(&self, turn: u64) -> Option<Vec<u8>> {
        Some(line(&json!({"id": format!("c{turn}"), "type": "abort"})))
    }

    fn parser(&self) -> Box<dyn StreamParser> {
        Box::new(PiParser::default())
    }
}

fn line(value: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(value).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

/// Text of a tool result (`{"content":[{"type":"text","text":...}]}`).
fn result_text(result: &Value) -> String {
    let mut out = String::new();
    if let Some(blocks) = result.get("content").and_then(Value::as_array) {
        for block in blocks {
            if block.get("type").and_then(Value::as_str) == Some("text") {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(text);
                }
            }
        }
    }
    clip(&out, MAX_TOOL_TEXT)
}

#[derive(Default)]
pub struct PiParser {
    failure: Option<String>,
    length: bool,
    widget_calls: HashSet<String>,
}

impl PiParser {
    fn settled(&mut self, aborted: bool) -> Event {
        let failure = self.failure.take();
        let length = std::mem::take(&mut self.length);
        self.widget_calls.clear();
        if aborted {
            return Event::Done {
                stop: StopReason::Cancelled,
            };
        }
        if let Some(text) = failure {
            let message = error_message(&text);
            let retryable = !message.starts_with(super::dialect::UNAUTHENTICATED);
            return Event::error(ErrorCode::Provider, message, retryable);
        }
        Event::Done {
            stop: if length {
                StopReason::Limit
            } else {
                StopReason::EndTurn
            },
        }
    }
}

fn need<'a>(value: &'a Value, field: &str, kind: &str) -> Result<&'a Value, String> {
    value
        .get(field)
        .ok_or_else(|| format!("pi sent a `{kind}` record without `{field}`"))
}

impl StreamParser for PiParser {
    fn startup(&mut self, raw: &[u8]) -> Startup {
        let Ok(value) = serde_json::from_slice::<Value>(raw) else {
            return Startup::Failed("pi wrote a line that is not JSON during start-up".into());
        };
        if value.get("type").and_then(Value::as_str) != Some("response")
            || value.get("command").and_then(Value::as_str) != Some("get_state")
        {
            // Notices (`extension_ui_request`) can come first.
            return Startup::Pending;
        }
        if value.get("success").and_then(Value::as_bool) != Some(true) {
            let why = value.get("error").and_then(Value::as_str).unwrap_or("refused");
            return Startup::Failed(format!("pi refused to start: {}", clip(why, 300)));
        }
        let model = value.pointer("/data/model").and_then(|m| {
            let provider = m.get("provider")?.as_str()?;
            let id = m.get("id")?.as_str()?;
            Some(format!("{provider}/{id}"))
        });
        Startup::Ready(StartInfo { model })
    }

    fn feed(&mut self, raw: &[u8]) -> Result<Vec<Parsed>, String> {
        let value: Value = serde_json::from_slice(raw)
            .map_err(|_| "pi wrote a line that is not JSON".to_string())?;
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| "a pi record has no `type`".to_string())?;
        let mut out = Vec::new();
        match kind {
            "message_update" => {
                let update = need(&value, "assistantMessageEvent", kind)?;
                if update.get("type").and_then(Value::as_str) == Some("text_delta") {
                    let text = need(update, "delta", "text_delta")?
                        .as_str()
                        .ok_or("`delta` of a text_delta is not text")?;
                    if !text.is_empty() {
                        out.push(Parsed::Event(Event::Delta { text: text.into() }));
                    }
                }
            }
            "tool_execution_start" => {
                let id = need(&value, "toolCallId", kind)?
                    .as_str()
                    .ok_or("`toolCallId` is not text")?;
                let name = need(&value, "toolName", kind)?
                    .as_str()
                    .ok_or("`toolName` is not text")?;
                let args = value.get("args").cloned().unwrap_or(Value::Null);
                if super::dialect::is_widget_tool(name) {
                    self.widget_calls.insert(id.to_string());
                }
                out.push(Parsed::Event(tool_call_event(id, name, args)));
            }
            "tool_execution_end" => {
                let id = need(&value, "toolCallId", kind)?
                    .as_str()
                    .ok_or("`toolCallId` is not text")?;
                if !self.widget_calls.remove(id) {
                    let is_error = value.get("isError").and_then(Value::as_bool).unwrap_or(false);
                    let content = value.get("result").map(result_text).unwrap_or_default();
                    out.push(Parsed::Event(Event::ToolResult {
                        id: id.into(),
                        content,
                        is_error,
                    }));
                }
            }
            "message_end" => {
                let message = need(&value, "message", kind)?;
                if message.get("role").and_then(Value::as_str) == Some("assistant") {
                    let usage = need(message, "usage", "assistant message")?;
                    let n = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
                    let cached = n("cacheRead");
                    out.push(Parsed::Event(Event::Usage(Usage {
                        input_tokens: n("input"),
                        output_tokens: n("output"),
                        cached_input_tokens: (cached > 0).then_some(cached),
                    })));
                    if let Some(cost) = usage.pointer("/cost/total").and_then(Value::as_f64) {
                        out.push(Parsed::Cost(cost));
                    }
                    match message.get("stopReason").and_then(Value::as_str) {
                        Some("error") => {
                            let why = message
                                .get("errorMessage")
                                .and_then(Value::as_str)
                                .unwrap_or("the provider reported an error");
                            self.failure = Some(why.to_string());
                        }
                        Some("length") => self.length = true,
                        _ => {}
                    }
                }
            }
            "auto_retry_end" => {
                if value.get("success").and_then(Value::as_bool) == Some(false) {
                    let why = value
                        .get("finalError")
                        .and_then(Value::as_str)
                        .unwrap_or("the provider kept failing");
                    self.failure = Some(why.to_string());
                }
            }
            "response" => {
                let command = value.get("command").and_then(Value::as_str).unwrap_or("");
                let ok = value.get("success").and_then(Value::as_bool);
                if command == "prompt" {
                    if ok == Some(false) {
                        let why = value
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("the prompt was refused");
                        out.push(Parsed::Event(Event::error(
                            ErrorCode::Provider,
                            error_message(why),
                            false,
                        )));
                    } else if value.pointer("/data/disposition").and_then(Value::as_str)
                        == Some("handled")
                    {
                        // No run started, so no `agent_settled` will come.
                        out.push(Parsed::Event(Event::Done {
                            stop: StopReason::EndTurn,
                        }));
                    }
                }
            }
            "agent_settled" => {
                let aborted = value.get("aborted").and_then(Value::as_bool).unwrap_or(false);
                out.push(Parsed::Event(self.settled(aborted)));
            }
            // thinking, queue, compaction, session and extension records.
            _ => {}
        }
        Ok(out)
    }
}

/// The tool through which an agent may show a widget, for documentation and tests.
pub const WIDGET_TOOL_NAME: &str = WIDGET_TOOL;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::provider::cli::mcp::McpConfig;
    use crate::bots::provider::cli::stage::SessionDirs;
    use std::path::Path;

    fn dirs() -> SessionDirs {
        SessionDirs {
            root: "/w/.scribe-sessions/u".into(),
            work: "/w/.scribe-sessions/u/work".into(),
            config: "/w/.scribe-sessions/u/config".into(),
            home: "/w/.scribe-sessions/u/home".into(),
            tmp: "/w/.scribe-sessions/u/tmp".into(),
            xdg: "/w/.scribe-sessions/u/xdg".into(),
        }
    }

    #[test]
    fn the_command_line_turns_every_memory_and_discovery_feature_off() {
        let d = dirs();
        let mcp = McpConfig::default();
        let plan = PiDialect
            .plan(&PlanCtx {
                session_uuid: "u",
                resume: false,
                system: "Be brief.",
                model: Some("opencode-go/deepseek-v4.1-flash"),
                effort: Some("low"),
                budget_usd: None,
                tools: Some(&["read".to_string(), "grep".to_string()]),
                mcp: &mcp,
                dirs: &d,
            })
            .unwrap();
        let args = plan.args.join(" ");
        for flag in [
            "--mode rpc",
            "--session-id u",
            "--offline",
            "--no-approve",
            "--no-context-files",
            "--no-skills",
            "--no-prompt-templates",
            "--no-extensions",
            "--no-mcp",
            "--model opencode-go/deepseek-v4.1-flash",
            "--thinking low",
            "--tools read,grep",
            "--agent-dir /w/.scribe-sessions/u/config",
        ] {
            assert!(args.contains(flag), "{flag} in {args}");
        }
        assert_eq!(plan.env["PI_OFFLINE"], "1");
        assert!(plan.files.iter().any(|f| f.rel == Path::new("system.txt")));
        assert!(!args.contains("Be brief"), "the prompt travels in a file");
    }

    #[test]
    fn mcp_servers_are_rendered_and_keep_only_the_builtin_extension() {
        let d = dirs();
        let mcp = McpConfig {
            servers: vec![crate::bots::provider::cli::mcp::McpServerSpec {
                name: "memory".into(),
                command: "/bin/true".into(),
                args: vec![],
                env: Default::default(),
            }],
        };
        let plan = PiDialect
            .plan(&PlanCtx {
                session_uuid: "u",
                resume: true,
                system: "",
                model: None,
                effort: None,
                budget_usd: None,
                tools: None,
                mcp: &mcp,
                dirs: &d,
            })
            .unwrap();
        let args = plan.args.join(" ");
        assert!(args.contains("-e builtin:mcp") && !args.contains("--no-mcp"));
        let file = plan.files.iter().find(|f| f.rel == Path::new("mcp.json")).unwrap();
        let doc: Value = serde_json::from_slice(&file.contents).unwrap();
        assert_eq!(doc["mcpServers"]["memory"]["command"], "/bin/true");
        assert_eq!(doc["mcpServers"]["memory"]["exposure"], "direct", "the model must see the memory tools");
    }

    #[test]
    fn a_restricted_tool_list_still_names_the_mcp_tools() {
        let d = dirs();
        let mcp = McpConfig {
            servers: vec![crate::bots::provider::cli::mcp::McpServerSpec {
                name: "scribe".into(),
                command: "/bin/true".into(),
                args: vec![],
                env: Default::default(),
            }],
        };
        let tools = ["read".to_string(), "grep".to_string()];
        let plan = PiDialect
            .plan(&PlanCtx {
                session_uuid: "u",
                resume: false,
                system: "",
                model: None,
                effort: None,
                budget_usd: None,
                tools: Some(&tools),
                mcp: &mcp,
                dirs: &d,
            })
            .unwrap();
        assert!(plan.args.join(" ").contains("--tools read,grep,mcp__scribe__*"), "{:?}", plan.args);
    }

    #[test]
    fn an_unknown_thinking_level_is_refused() {
        let d = dirs();
        let mcp = McpConfig::default();
        let result = PiDialect.plan(&PlanCtx {
            session_uuid: "u",
            resume: false,
            system: "",
            model: None,
            effort: Some("extreme"),
            budget_usd: None,
            tools: None,
            mcp: &mcp,
            dirs: &d,
        });
        assert!(result.is_err());
    }
}
