// SPDX-License-Identifier: AGPL-3.0-only
//! What differs between agent CLIs, kept apart from process handling.
//!
//! A [`Dialect`] knows how to build the command line, which lines to write to
//! the program and how to read its output. A [`StreamParser`] turns the output
//! lines of one process into normalized events. Both are pure (no I/O), so the
//! recorded transcripts in `fixtures/` can be replayed against the parsers in
//! unit tests.

use super::mcp::McpConfig;
use super::stage::{SessionDirs, StagedFile};
use super::version::Range;
use crate::bots::memory_guard::NativeMemory;
use crate::bots::provider::Event;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Prefixes of the error messages the dialects produce, so that callers (the
/// provider `test`) can tell the cases apart without parsing prose.
pub const UNAUTHENTICATED: &str = "unauthenticated";
pub const OVER_BUDGET: &str = "over_budget";
pub const CREDENTIAL_MISSING: &str = "credential_missing";

/// Name of the tool through which an agent may show a widget. The call becomes
/// a `widget` event; there is no other path from an agent to a widget.
pub const WIDGET_TOOL: &str = "scribe_widget";

/// Largest tool result and tool input forwarded in an event, in bytes.
pub const MAX_TOOL_TEXT: usize = 16 * 1024;
pub const MAX_TOOL_INPUT: usize = 32 * 1024;

/// What the runner tells a dialect when it builds a command.
pub struct PlanCtx<'a> {
    pub session_uuid: &'a str,
    /// The conversation already exists on disk (a restart after a first turn).
    pub resume: bool,
    pub system: &'a str,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    /// What is left of the session budget, in US dollars.
    pub budget_usd: Option<f64>,
    /// Tool allow-list of the branch. `None` keeps the dialect default.
    pub tools: Option<&'a [String]>,
    pub mcp: &'a McpConfig,
    pub dirs: &'a SessionDirs,
}

/// A command line, an environment and the files to write before starting.
#[derive(Debug, Default)]
pub struct Plan {
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub files: Vec<StagedFile>,
}

/// What the program said about itself during start-up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartInfo {
    /// `provider/model` as the agent resolved it, when it says.
    pub model: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Startup {
    Pending,
    Ready(StartInfo),
    Failed(String),
}

/// One item read from the stream.
#[derive(Debug, PartialEq)]
pub enum Parsed {
    Event(Event),
    /// A line the program is waiting for (the answer to a request of the
    /// agent). The runner writes it to the program as it is.
    Write(Vec<u8>),
    /// Cost of work done since the last report, in US dollars.
    Cost(f64),
}

/// Reads the output of one process, line by line. It lives as long as the
/// process, so it can keep state across turns.
pub trait StreamParser: Send + Sync {
    /// A line during start-up. Dialects with no handshake never see it.
    fn startup(&mut self, _line: &[u8]) -> Startup {
        Startup::Ready(StartInfo::default())
    }

    /// The next line of a start-up that takes several steps, written after a
    /// [`Startup::Pending`] answer. Dialects with one step never return one.
    fn startup_next(&mut self) -> Option<Vec<u8>> {
        None
    }

    /// The prompt line of a dialect whose protocol keeps state (a session id).
    /// `None` uses [`Dialect::prompt_line`].
    fn prompt_line(&mut self, _turn: u64, _text: &str) -> Option<Vec<u8>> {
        None
    }

    /// The cancel line of such a dialect. `None` uses [`Dialect::cancel_line`].
    fn cancel_line(&mut self, _turn: u64) -> Option<Vec<u8>> {
        None
    }

    /// A line during a turn. An unknown but well formed message is ignored
    /// (new versions add messages); a line that is not JSON, or a known
    /// message that lost a required field, is an error naming the problem.
    fn feed(&mut self, line: &[u8]) -> Result<Vec<Parsed>, String>;
}

pub trait Dialect: Send + Sync + 'static {
    /// `pi` or `claude`.
    fn kind(&self) -> &'static str;
    /// Name looked up on `PATH` when no executable is configured.
    fn default_program(&self) -> &'static str;
    fn range(&self) -> Range;
    /// Credential files copied from the credential source into the session's
    /// config directory before start.
    fn credential_files(&self) -> &'static [&'static str];
    /// The subset that the program may refresh and that is copied back.
    fn refreshed_files(&self) -> &'static [&'static str];
    /// How the program's own memory features are turned off (#266). The
    /// launcher refuses a provider that cannot say; the flags, variables and
    /// files named here are exactly the ones [`Dialect::plan`] applies.
    fn native_memory(&self) -> NativeMemory;
    /// System files the program reads that the sandbox does not grant by
    /// default. Those that do not exist on the machine are skipped.
    fn system_read_only(&self) -> &'static [&'static str] {
        &[]
    }
    /// The tools of the program that only read: all that a plan bot is given.
    fn read_only_tools(&self) -> &'static [&'static str] {
        &["Read", "Glob", "Grep"]
    }
    fn plan(&self, ctx: &PlanCtx<'_>) -> Result<Plan, String>;
    /// Line written right after start; the answer goes to `StreamParser::startup`.
    fn startup_line(&self) -> Option<Vec<u8>> {
        None
    }
    fn prompt_line(&self, turn: u64, text: &str) -> Vec<u8>;
    fn cancel_line(&self, turn: u64) -> Option<Vec<u8>>;
    fn parser(&self) -> Box<dyn StreamParser>;
    /// A parser that knows the session (working directory, model, effort,
    /// MCP servers). Dialects without per-session start-up use [`Dialect::parser`].
    fn parser_with(&self, _ctx: &ParserCtx<'_>) -> Box<dyn StreamParser> {
        self.parser()
    }
}

/// What a stateful parser needs to know about the session.
pub struct ParserCtx<'a> {
    pub cwd: &'a std::path::Path,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    pub mcp: &'a McpConfig,
}

/// The XDG variables of a session, pointing into its scratch directory so that
/// nothing is written to the (empty, watched) home directory.
pub fn xdg_env(dirs: &SessionDirs, env: &mut BTreeMap<String, String>) {
    for (name, sub) in [
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_STATE_HOME", "state"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_CONFIG_HOME", "config"),
    ] {
        env.insert(name.into(), dirs.xdg.join(sub).to_string_lossy().into_owned());
    }
}

/// Cut text at a character boundary.
pub fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}... [truncated]", &text[..end])
}

/// Keep a tool input small enough for an event.
pub fn shrink_input(input: Value) -> Value {
    match serde_json::to_string(&input) {
        Ok(text) if text.len() <= MAX_TOOL_INPUT => input,
        Ok(text) => json!({ "truncated": true, "bytes": text.len() }),
        Err(_) => Value::Null,
    }
}

/// Whether a tool call of an agent is the widget tool: its own name, or the
/// name of an MCP tool from any server.
pub fn is_widget_tool(name: &str) -> bool {
    name == WIDGET_TOOL || name.rsplit("__").next() == Some(WIDGET_TOOL)
}

/// Turn a tool call of an agent into an event.
///
/// - the documented widget tool becomes a `widget` event (kind and props are
///   validated later by the widget layer of the server);
/// - any other name that the server reserves (`ticket_*`, which the server
///   itself runs and answers, see `docs/bots-provider-protocol.md`) is renamed
///   with a `cli_` prefix, so an agent tool of that name can never make the
///   server run a ticket operation a second time.
pub fn tool_call_event(id: &str, name: &str, input: Value) -> Event {
    if is_widget_tool(name) {
        let kind = input
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let props = input.get("props").cloned().unwrap_or(Value::Null);
        let expires = input.get("expires").and_then(Value::as_i64);
        return Event::Widget {
            id: id.to_string(),
            kind,
            props,
            expires,
        };
    }
    let name = if name.starts_with("ticket_") {
        format!("cli_{name}")
    } else {
        name.to_string()
    };
    Event::ToolCall {
        id: id.to_string(),
        name,
        input: shrink_input(input),
    }
}

/// Classify a failure text from a provider.
pub fn error_message(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let unauthenticated = [
        "401",
        "403",
        "unauthorized",
        "unauthenticated",
        "authentication",
        "invalid api key",
        "invalid x-api-key",
        "no api key",
        "please run /login",
        "oauth token has expired",
        "not logged in",
    ];
    if unauthenticated.iter().any(|m| lower.contains(m)) {
        return format!("{UNAUTHENTICATED}: {}", clip(text, 400));
    }
    clip(text, 400)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widgets_only_through_the_documented_tool() {
        let call = tool_call_event(
            "c1",
            "mcp__scribe__scribe_widget",
            json!({"kind": "choice", "props": {"a": 1}, "expires": 5}),
        );
        assert_eq!(
            call,
            Event::Widget {
                id: "c1".into(),
                kind: "choice".into(),
                props: json!({"a": 1}),
                expires: Some(5)
            }
        );
        assert!(matches!(
            tool_call_event("c2", "widget", json!({"kind": "choice"})),
            Event::ToolCall { .. }
        ));
    }

    #[test]
    fn reserved_ticket_names_cannot_be_forged() {
        let Event::ToolCall { name, .. } = tool_call_event("c", "ticket_create", json!({})) else {
            panic!("a tool call");
        };
        assert_eq!(name, "cli_ticket_create");
        let Event::ToolCall { name, .. } = tool_call_event("c", "Bash", json!({})) else {
            panic!("a tool call");
        };
        assert_eq!(name, "Bash");
    }

    #[test]
    fn big_inputs_and_texts_are_cut() {
        let big = json!({ "content": "x".repeat(MAX_TOOL_INPUT + 1) });
        assert_eq!(shrink_input(big)["truncated"], true);
        assert!(clip(&"é".repeat(100), 11).ends_with("[truncated]"));
        assert_eq!(clip("short", 100), "short");
    }

    #[test]
    fn authentication_failures_are_named() {
        assert!(error_message("HTTP 401 invalid x-api-key").starts_with(UNAUTHENTICATED));
        assert!(error_message("Please run /login").starts_with(UNAUTHENTICATED));
        assert!(!error_message("overloaded").starts_with(UNAUTHENTICATED));
    }
}
