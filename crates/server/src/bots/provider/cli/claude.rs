// SPDX-License-Identifier: AGPL-3.0-only
//! Claude Code, driven in non-interactive streaming mode.
//!
//! Sources (read on 2026-12-29, Claude Code 2.1.322): `claude --help` of the
//! installed version, and the pages `headless`, `memory`, `agent-sdk/agent-loop`
//! and `agent-sdk/streaming-output` of https://code.claude.com/docs. See
//! `docs/bots-providers.md`.
//!
//! One `claude -p --input-format stream-json --output-format stream-json`
//! process serves one session: user messages go in as JSON lines, the stream of
//! messages comes out, and each user message ends with a `result` message.
//! `--bare` is not used: it never reads the subscription login.

use super::dialect::{
    clip, error_message, tool_call_event, xdg_env, Dialect, Parsed, Plan, PlanCtx, StreamParser,
    MAX_TOOL_TEXT, OVER_BUDGET,
};
use super::stage::StagedFile;
use crate::bots::memory_guard::{ConfigFile, NativeMemory};
use super::version::{Range, Version};
use crate::bots::provider::{ErrorCode, Event, StopReason, Usage};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

/// Newest version the fixtures were checked against; the minimum is the oldest
/// version documented to have `--permission-prompts` (v2.1.259).
pub const RANGE: Range = Range {
    minimum: Version::new(2, 1, 259),
    tested: Version::new(2, 1, 322),
};

/// Efforts accepted by `--effort` (`claude --help`).
pub const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

/// Built-in tools when the branch gives no allow-list: read only.
pub const DEFAULT_TOOLS: &[&str] = &["Read", "Glob", "Grep"];

pub struct ClaudeDialect;

/// The user settings file of the session: native memory off, and every
/// instruction file of the workspace ignored (#266).
const SETTINGS_JSON: &str = r#"{
  "autoMemoryEnabled": false,
  "claudeMdExcludes": ["**/CLAUDE.md", "**/CLAUDE.local.md", "**/AGENTS.md", "**/.claude/rules/**"]
}"#;

/// `Bash(git *)` is the rule, `Bash` the built-in tool it needs.
fn builtin_of(rule: &str) -> &str {
    rule.split('(').next().unwrap_or(rule)
}

impl Dialect for ClaudeDialect {
    fn kind(&self) -> &'static str {
        "claude"
    }

    fn default_program(&self) -> &'static str {
        "claude"
    }

    fn range(&self) -> Range {
        RANGE
    }

    fn credential_files(&self) -> &'static [&'static str] {
        // The login written by `claude auth login`, and the account metadata.
        &[".credentials.json", ".claude.json"]
    }

    fn refreshed_files(&self) -> &'static [&'static str] {
        &[".credentials.json"]
    }

    /// Sources: https://code.claude.com/docs/en/memory (`autoMemoryEnabled`,
    /// `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1`, `claudeMdExcludes`), read on
    /// 2026-12-29; the names were also found in the 2.1.322 binary.
    fn native_memory(&self) -> NativeMemory {
        NativeMemory {
            can_disable: true,
            flags: ["--setting-sources", "user", "--disable-slash-commands"]
                .map(String::from)
                .to_vec(),
            env: BTreeMap::from([("CLAUDE_CODE_DISABLE_AUTO_MEMORY".to_string(), "1".to_string())]),
            config_files: vec![ConfigFile {
                path: "settings.json".into(),
                content: SETTINGS_JSON.into(),
            }],
        }
    }

    fn plan(&self, ctx: &PlanCtx<'_>) -> Result<Plan, String> {
        let config = ctx.dirs.config.to_string_lossy().into_owned();
        let default_tools: Vec<String> = DEFAULT_TOOLS.iter().map(|s| s.to_string()).collect();
        let rules: &[String] = ctx.tools.unwrap_or(&default_tools);
        let mut builtins: Vec<&str> = rules.iter().map(|r| builtin_of(r)).collect();
        builtins.sort_unstable();
        builtins.dedup();
        let mut allowed: Vec<String> = rules.to_vec();
        for server in &ctx.mcp.servers {
            // Every tool of the Scribe-provided servers is pre-approved.
            allowed.push(format!("mcp__{}", server.name));
        }

        let mut args: Vec<String> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            // Nobody answers prompts: what is not allowed is denied.
            "--permission-mode",
            "dontAsk",
            "--permission-prompts",
            "none",
            // Only the settings file written below, not project or local ones.
            "--setting-sources",
            "user",
            "--disable-slash-commands",
            "--no-chrome",
            "--strict-mcp-config",
            "--mcp-config",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        args.push(format!("{config}/mcp.json"));
        args.push(if ctx.resume { "--resume" } else { "--session-id" }.into());
        args.push(ctx.session_uuid.to_string());
        args.push("--tools".into());
        args.push(builtins.join(","));
        args.push("--allowedTools".into());
        args.push(allowed.join(","));
        if let Some(model) = ctx.model {
            args.push("--model".into());
            args.push(model.to_string());
        }
        if let Some(effort) = ctx.effort {
            if !EFFORTS.contains(&effort) {
                return Err(format!("unknown effort {effort:?}"));
            }
            args.push("--effort".into());
            args.push(effort.to_string());
        }
        if let Some(budget) = ctx.budget_usd {
            if !budget.is_finite() || budget <= 0.0 {
                return Err("no budget is left for this session".into());
            }
            args.push("--max-budget-usd".into());
            args.push(format!("{budget:.4}"));
        }

        let mut files = vec![
            StagedFile {
                rel: "mcp.json".into(),
                contents: serde_json::to_vec_pretty(&ctx.mcp.render_claude())
                    .map_err(|e| e.to_string())?,
            },
            // The user settings file of the session: native memory off, and
            // every instruction file of the workspace ignored (#266).
            StagedFile {
                rel: "settings.json".into(),
                contents: SETTINGS_JSON.as_bytes().to_vec(),
            },
        ];
        if !ctx.system.trim().is_empty() {
            files.push(StagedFile {
                rel: "system.txt".into(),
                contents: ctx.system.as_bytes().to_vec(),
            });
            args.push("--append-system-prompt-file".into());
            args.push(format!("{config}/system.txt"));
        }

        let mut env = BTreeMap::new();
        env.insert("CLAUDE_CONFIG_DIR".into(), config);
        env.insert("CLAUDE_CODE_DISABLE_AUTO_MEMORY".into(), "1".into());
        env.insert("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".into(), "1".into());
        env.insert("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS".into(), "1".into());
        env.insert("DISABLE_TELEMETRY".into(), "1".into());
        env.insert("DISABLE_AUTOUPDATER".into(), "1".into());
        env.insert("HOME".into(), ctx.dirs.home.to_string_lossy().into_owned());
        env.insert("TMPDIR".into(), ctx.dirs.tmp.to_string_lossy().into_owned());
        xdg_env(ctx.dirs, &mut env);
        Ok(Plan { args, env, files })
    }

    fn prompt_line(&self, _turn: u64, text: &str) -> Vec<u8> {
        let mut bytes = serde_json::to_vec(&json!({
            "type": "user",
            "message": {"role": "user", "content": text},
            "parent_tool_use_id": null,
            "session_id": "",
        }))
        .unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }

    fn cancel_line(&self, turn: u64) -> Option<Vec<u8>> {
        let mut bytes = serde_json::to_vec(&json!({
            "type": "control_request",
            "request_id": format!("c{turn}"),
            "request": {"subtype": "interrupt"},
        }))
        .ok()?;
        bytes.push(b'\n');
        Some(bytes)
    }

    fn parser(&self) -> Box<dyn StreamParser> {
        Box::new(ClaudeParser::default())
    }
}

/// Text of a `tool_result` block: a string, or a list of text blocks.
fn block_text(content: &Value) -> String {
    let text = match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    clip(&text, MAX_TOOL_TEXT)
}

#[derive(Default)]
pub struct ClaudeParser {
    /// Message currently streaming (from `message_start`).
    current: Option<String>,
    /// Messages whose text already went out as deltas.
    streamed: HashSet<String>,
    /// Last usage seen per message of this turn (id -> input, output, cache read).
    usage: BTreeMap<String, (u64, u64, u64)>,
    /// Total cost reported so far; `total_cost_usd` is cumulative.
    last_total: f64,
    api_error: Option<String>,
    widget_calls: HashSet<String>,
}

impl ClaudeParser {
    fn result(&mut self, value: &Value) -> Result<Vec<Parsed>, String> {
        let subtype = value
            .get("subtype")
            .and_then(Value::as_str)
            .ok_or("a `result` message has no `subtype`")?;
        let is_error = value.get("is_error").and_then(Value::as_bool).unwrap_or(false);
        let mut out = Vec::new();

        let (mut input, mut output, mut cached) = (0, 0, 0);
        for (i, o, c) in self.usage.values() {
            input += i;
            output += o;
            cached += c;
        }
        if input + output + cached > 0 {
            out.push(Parsed::Event(Event::Usage(Usage {
                input_tokens: input,
                output_tokens: output,
                cached_input_tokens: (cached > 0).then_some(cached),
            })));
        }
        if let Some(total) = value.get("total_cost_usd").and_then(Value::as_f64) {
            let step = if total >= self.last_total {
                total - self.last_total
            } else {
                total
            };
            self.last_total = total;
            if step > 0.0 {
                out.push(Parsed::Cost(step));
            }
        }
        let api_error = self.api_error.take();
        let text = value.get("result").and_then(Value::as_str).unwrap_or("");
        let stop_reason = value.get("stop_reason").and_then(Value::as_str);
        self.usage.clear();
        self.streamed.clear();
        self.widget_calls.clear();
        self.current = None;

        let terminal = match (subtype, is_error) {
            ("success", false) => Event::Done {
                stop: if stop_reason == Some("max_tokens") {
                    StopReason::Limit
                } else {
                    StopReason::EndTurn
                },
            },
            ("success", true) => {
                let why = if text.is_empty() {
                    api_error.as_deref().unwrap_or("the request failed")
                } else {
                    text
                };
                let message = error_message(why);
                let retryable = !message.starts_with(super::dialect::UNAUTHENTICATED);
                Event::error(ErrorCode::Provider, message, retryable)
            }
            ("error_max_budget_usd", _) => Event::error(
                ErrorCode::Limit,
                format!("{OVER_BUDGET}: the session budget is used up"),
                false,
            ),
            ("error_max_turns", _) => Event::Done {
                stop: StopReason::Limit,
            },
            (other, _) => Event::error(
                ErrorCode::Provider,
                format!("the run ended with `{}`", clip(other, 80)),
                true,
            ),
        };
        out.push(Parsed::Event(terminal));
        Ok(out)
    }
}

impl StreamParser for ClaudeParser {
    fn feed(&mut self, raw: &[u8]) -> Result<Vec<Parsed>, String> {
        let value: Value = serde_json::from_slice(raw)
            .map_err(|_| "claude wrote a line that is not JSON".to_string())?;
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| "a claude message has no `type`".to_string())?;
        // Subagent messages are not forwarded (they would need nested agents).
        let sub = !value.get("parent_tool_use_id").is_none_or(Value::is_null);
        let mut out = Vec::new();
        match kind {
            "system" => {
                if value.get("subtype").and_then(Value::as_str) == Some("api_retry") {
                    if let Some(e) = value.get("error").and_then(Value::as_str) {
                        let status = value.get("error_status").and_then(Value::as_i64);
                        self.api_error = Some(match status {
                            Some(s) => format!("{e} (HTTP {s})"),
                            None => e.to_string(),
                        });
                    }
                }
            }
            "stream_event" if !sub => {
                let event = value
                    .get("event")
                    .ok_or("a `stream_event` has no `event`")?;
                match event.get("type").and_then(Value::as_str) {
                    Some("message_start") => {
                        self.current = event
                            .pointer("/message/id")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                    }
                    Some("content_block_delta")
                        if event.pointer("/delta/type").and_then(Value::as_str)
                            == Some("text_delta") =>
                    {
                        let text = event
                            .pointer("/delta/text")
                            .and_then(Value::as_str)
                            .ok_or("a `text_delta` has no `text`")?;
                        if let Some(id) = &self.current {
                            self.streamed.insert(id.clone());
                        }
                        if !text.is_empty() {
                            out.push(Parsed::Event(Event::Delta { text: text.into() }));
                        }
                    }
                    _ => {}
                }
            }
            "assistant" if !sub => {
                let message = value
                    .get("message")
                    .ok_or("an `assistant` message has no `message`")?;
                let id = message
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if let Some(usage) = message.get("usage") {
                    let n = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
                    self.usage.insert(
                        id.clone(),
                        (n("input_tokens"), n("output_tokens"), n("cache_read_input_tokens")),
                    );
                }
                let blocks = message
                    .get("content")
                    .and_then(Value::as_array)
                    .ok_or("an `assistant` message has no `content` list")?;
                for block in blocks {
                    match block.get("type").and_then(Value::as_str) {
                        Some("text") if !self.streamed.contains(&id) => {
                            if let Some(text) = block.get("text").and_then(Value::as_str) {
                                if !text.is_empty() {
                                    out.push(Parsed::Event(Event::Delta { text: text.into() }));
                                }
                            }
                        }
                        Some("tool_use") => {
                            let call = block
                                .get("id")
                                .and_then(Value::as_str)
                                .ok_or("a `tool_use` block has no `id`")?;
                            let name = block
                                .get("name")
                                .and_then(Value::as_str)
                                .ok_or("a `tool_use` block has no `name`")?;
                            let input = block.get("input").cloned().unwrap_or(Value::Null);
                            if super::dialect::is_widget_tool(name) {
                                self.widget_calls.insert(call.to_string());
                            }
                            out.push(Parsed::Event(tool_call_event(call, name, input)));
                        }
                        _ => {}
                    }
                }
            }
            "user" if !sub => {
                let blocks = value
                    .pointer("/message/content")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for block in blocks {
                    if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                        continue;
                    }
                    let id = block
                        .get("tool_use_id")
                        .and_then(Value::as_str)
                        .ok_or("a `tool_result` block has no `tool_use_id`")?;
                    if self.widget_calls.remove(id) {
                        continue;
                    }
                    out.push(Parsed::Event(Event::ToolResult {
                        id: id.into(),
                        content: block.get("content").map(block_text).unwrap_or_default(),
                        is_error: block
                            .get("is_error")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    }));
                }
            }
            "result" => return self.result(&value),
            // init, rate limits, control responses, hooks, suggestions, ...
            _ => {}
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::provider::cli::mcp::{McpConfig, McpServerSpec};
    use crate::bots::provider::cli::stage::SessionDirs;

    fn dirs() -> SessionDirs {
        SessionDirs {
            root: "/w/s".into(),
            work: "/w/s/work".into(),
            config: "/w/s/config".into(),
            home: "/w/s/home".into(),
            tmp: "/w/s/tmp".into(),
            xdg: "/w/s/xdg".into(),
        }
    }

    fn plan(resume: bool, tools: Option<&[String]>, budget: Option<f64>) -> Plan {
        let d = dirs();
        let mcp = McpConfig {
            servers: vec![McpServerSpec {
                name: "memory".into(),
                command: "/bin/true".into(),
                args: vec![],
                env: Default::default(),
            }],
        };
        ClaudeDialect
            .plan(&PlanCtx {
                session_uuid: "11111111-2222-3333-4444-555555555555",
                resume,
                system: "Be brief.",
                model: Some("sonnet"),
                effort: Some("medium"),
                budget_usd: budget,
                tools,
                mcp: &mcp,
                dirs: &d,
            })
            .unwrap()
    }

    #[test]
    fn the_command_line_is_closed_and_memory_is_off() {
        let p = plan(false, None, Some(2.0));
        let args = p.args.join(" ");
        for flag in [
            "-p",
            "--input-format stream-json",
            "--output-format stream-json",
            "--include-partial-messages",
            "--permission-mode dontAsk",
            "--permission-prompts none",
            "--setting-sources user",
            "--strict-mcp-config",
            "--mcp-config /w/s/config/mcp.json",
            "--session-id 11111111-2222-3333-4444-555555555555",
            "--tools Glob,Grep,Read",
            "--allowedTools Read,Glob,Grep,mcp__memory",
            "--model sonnet",
            "--effort medium",
            "--max-budget-usd 2.0000",
            "--append-system-prompt-file /w/s/config/system.txt",
        ] {
            assert!(args.contains(flag), "{flag} in {args}");
        }
        assert!(!args.contains("--bare"), "--bare would ignore the login");
        assert!(!args.contains("--dangerously"));
        assert_eq!(p.env["CLAUDE_CODE_DISABLE_AUTO_MEMORY"], "1");
        assert_eq!(p.env["CLAUDE_CONFIG_DIR"], "/w/s/config");
        let settings = p.files.iter().find(|f| f.rel.ends_with("settings.json")).unwrap();
        let doc: Value = serde_json::from_slice(&settings.contents).unwrap();
        assert_eq!(doc["autoMemoryEnabled"], false);
        assert!(doc["claudeMdExcludes"].as_array().unwrap().len() >= 3);
    }

    #[test]
    fn a_restart_resumes_and_the_allow_list_restricts_builtins() {
        let tools = vec!["Bash(git *)".to_string(), "Edit".to_string()];
        let p = plan(true, Some(&tools), None);
        let args = p.args.join(" ");
        assert!(args.contains("--resume 1111"));
        assert!(!args.contains("--session-id"));
        assert!(args.contains("--tools Bash,Edit"));
        assert!(args.contains("--allowedTools Bash(git *),Edit,mcp__memory"));
        assert!(!args.contains("--max-budget-usd"));
    }

    #[test]
    fn no_budget_left_refuses_to_start() {
        let d = dirs();
        let mcp = McpConfig::default();
        let r = ClaudeDialect.plan(&PlanCtx {
            session_uuid: "u",
            resume: false,
            system: "",
            model: None,
            effort: None,
            budget_usd: Some(0.0),
            tools: None,
            mcp: &mcp,
            dirs: &d,
        });
        assert!(r.is_err());
    }
}
