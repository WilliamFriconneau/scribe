// SPDX-License-Identifier: AGPL-3.0-only
//! Turn engine of the chat: runs a turn of a bot, routes delegations, applies
//! the perimeter to every event, and persists what happened.
//!
//! One root turn is one assistant message and one run. Delegation (#208) is a
//! server operation: the asking bot hands a *question*, never its context, to
//! a descendant, to an ancestor, or to any other space through the lowest common
//! ancestor. The answer comes back as a short text; the nested events stream to
//! the client under an agent id, and every nested run is a row of its own with
//! the run that asked as parent. Cancelling the root turn stops every level.
//!
//! Limits other than a fixed maximum depth (a stopgap) belong to #251.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;

use arcula_core::bots::read::SettingsRow;
use arcula_core::bots::write::RunEnd;
use serde_json::{json, Value};

use super::attachments::{self, Attachment};
use super::binding::{self, Binding, DEMO};
use super::chat::{Channel, ChatHub};
use super::demo_script::{self, Plan};
use super::provider_config::{BuildError, ProvidersRuntime};
use super::perimeter::{Denial, Route, Tree};
use super::provider::cli::MemoryBinding;
use super::provider::{
    CancelToken, ErrorCode, Event, ProviderError, Redactor, SecretRedactor, Session, SessionRequest, StopReason, Turn, UserMessage,
};
use super::stdio_memory::Mode;
use super::tickets::{self, Ctx};

mod mcp_turn;
use super::widget;
use arcula_core::tickets::Actor;
use crate::App;

/// Deepest chain of delegations from the root turn.
///
/// STOPGAP: a fixed depth so that a loop cannot run away before the real limits
/// (fan-out, budgets, per-branch concurrency, inherited and tightenable caps)
/// exist in #251. It is deliberately not configurable and not the final design.
pub const MAX_DELEGATION_DEPTH: usize = 4;

/// Most bytes of events kept in the message of one turn.
const MAX_STORED_EVENT_BYTES: usize = 256 * 1024;
/// Longest short answer a delegation hands back, in characters.
const MAX_ANSWER_CHARS: usize = 400;
/// Longest tool input forwarded to the client, in bytes.
const MAX_TOOL_INPUT_BYTES: usize = 4 * 1024;
/// Longest tool result forwarded to the client, in characters.
const MAX_TOOL_RESULT_CHARS: usize = 2000;

fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// Live view of a turn for a supervisor (the autonomy worker): when the last event came, the run
/// of the turn and the tokens counted so far. The engine only writes it; reading never blocks it.
#[derive(Debug, Default)]
pub struct Progress {
    last_event: AtomicI64,
    run: AtomicI64,
    input_tokens: AtomicU64,
    output_tokens: AtomicU64,
}

impl Progress {
    /// A view whose last event is `now` (the start of the supervised work).
    pub fn starting_at(now: i64) -> Self {
        let progress = Progress::default();
        progress.last_event.store(now, Ordering::SeqCst);
        progress
    }

    /// Unix seconds of the last event of the turn (or of its start).
    pub fn last_event(&self) -> i64 {
        self.last_event.load(Ordering::SeqCst)
    }

    /// The `bot_runs` row of the turn, once it exists.
    pub fn run(&self) -> Option<i64> {
        Some(self.run.load(Ordering::SeqCst)).filter(|run| *run > 0)
    }

    /// Tokens counted so far: input, output.
    pub fn tokens(&self) -> (u64, u64) {
        (self.input_tokens.load(Ordering::SeqCst), self.output_tokens.load(Ordering::SeqCst))
    }

    fn touch(&self) {
        self.last_event.fetch_max(arcula_core::now(), Ordering::SeqCst);
    }
}

/// What the events of a turn add up to.
#[derive(Default)]
struct Outcome {
    /// Text of the bot itself (not of nested bots), bounded: the short answer.
    text: String,
    cancelled: bool,
    failed: Option<(String, String)>,
    input_tokens: u64,
    output_tokens: u64,
}

impl Outcome {
    fn push_text(&mut self, text: &str) {
        let room = MAX_ANSWER_CHARS.saturating_sub(self.text.chars().count());
        self.text.extend(text.chars().take(room));
    }

    fn absorb(&mut self, other: Outcome) {
        self.cancelled |= other.cancelled;
        if self.failed.is_none() {
            self.failed = other.failed;
        }
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.push_text(&other.text);
    }

    fn stop(&self) -> bool {
        self.cancelled || self.failed.is_some()
    }
}

/// Where the events of a bot go: to the top level of the message, or inside an agent.
#[derive(Clone)]
struct Scope {
    agent: Option<String>,
    run: i64,
    depth: usize,
    /// Value of `$space` in the widgets of the demo fixtures.
    space: String,
}

/// What is kept of the events of a turn: coalesced and bounded.
struct Recorder {
    events: Vec<Value>,
    bytes: usize,
    text: String,
    truncated: bool,
}

impl Recorder {
    fn new() -> Self {
        Recorder { events: Vec::new(), bytes: 0, text: String::new(), truncated: false }
    }

    fn record(&mut self, value: &Value) {
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        if kind == "delta" {
            if let Some(text) = value.get("text").and_then(Value::as_str) {
                if self.text.len() < 128 * 1024 {
                    self.text.push_str(text);
                }
            }
        }
        // Text of the same speaker is stored as one event.
        if matches!(kind, "delta" | "agent_delta") {
            if let Some(last) = self.events.last_mut() {
                let same = last.get("type") == value.get("type") && last.get("id") == value.get("id");
                if same {
                    let add = value.get("text").and_then(Value::as_str).unwrap_or("");
                    if self.bytes + add.len() > MAX_STORED_EVENT_BYTES {
                        self.mark_truncated();
                        return;
                    }
                    if let Some(Value::String(existing)) = last.get_mut("text") {
                        existing.push_str(add);
                        self.bytes += add.len();
                        return;
                    }
                }
            }
        }
        let size = value.to_string().len();
        let small = matches!(kind, "agent_end" | "error" | "widget_action" | "done");
        if self.bytes + size > MAX_STORED_EVENT_BYTES && !small {
            self.mark_truncated();
            return;
        }
        self.bytes += size;
        self.events.push(value.clone());
    }

    fn mark_truncated(&mut self) {
        if !self.truncated {
            self.truncated = true;
            self.events.push(json!({ "type": "delta", "text": " [stored output truncated]" }));
        }
    }
}

/// The context of one root turn.
pub struct Engine {
    pub hub: Arc<ChatHub>,
    pub app: App,
    pub channel: Arc<Channel>,
    pub account: String,
    pub cancel: CancelToken,
    tree: Tree,
    labels: BTreeMap<String, String>,
    settings: BTreeMap<String, SettingsRow>,
    instructions: BTreeMap<String, String>,
    memory: Arc<arcula_core::State>,
    rec: Recorder,
    message: Option<i64>,
    root: Option<String>,
    agent_seq: u32,
    /// The ticket the bots of this turn touched last: what a demo widget's `$ticket` means.
    last_ticket: Option<String>,
    /// The mode enforced on the tool calls of the running turn of a real harness (none for the demo).
    turn_mode: Option<arcula_core::org::Mode>,
    /// How to build the provider of a bound space (none: only the demo provider can answer).
    providers: Option<Arc<ProvidersRuntime>>,
    /// The earlier messages of the space, bounded and rendered, for a real provider.
    history: String,
    /// Set by a supervisor that watches the turn (autonomy).
    progress: Option<Arc<Progress>>,
    /// Set when the turn is the run of a disposable worker, and the options of its session.
    worker: Option<i64>,
    options: Option<Value>,
}

/// Messages of the history sent to a real provider with each turn, at most.
const HISTORY_MESSAGES: usize = 12;
/// Characters of the history sent to a real provider with each turn, at most.
const HISTORY_CHARS: usize = 6000;
/// Characters kept of one message of the history.
const HISTORY_MESSAGE_CHARS: usize = 1500;

/// Why a turn could not start.
pub struct Unavailable(pub String);

impl Engine {
    /// Prepare a turn on the memory of an account. Fails when the memory is busy.
    pub fn new(
        hub: Arc<ChatHub>,
        app: App,
        channel: Arc<Channel>,
        account: &str,
        cancel: CancelToken,
    ) -> Result<Self, Unavailable> {
        let busy = || Unavailable("The memory is busy or locked.".into());
        let store = app.memory(account).ok_or_else(busy)?;
        let memory = store.state().map_err(|_| busy())?;
        let spaces = super::api::visible(&memory, account);
        let labels = spaces.keys().map(|name| (name.clone(), super::api::label_of(&memory, account, name))).collect();
        let tree = Tree::new(&spaces);
        let settings = store.bot_settings_of(account).map_err(|_| busy())?;
        let instructions = store
            .bots_of(account)
            .map_err(|_| busy())?
            .into_iter()
            .filter(|(_, bot)| bot.retired_at.is_none())
            .map(|(space, bot)| (space, bot.instructions))
            .collect();
        Ok(Engine {
            hub,
            app,
            channel,
            account: account.to_string(),
            cancel,
            tree,
            labels,
            settings,
            instructions,
            memory,
            rec: Recorder::new(),
            message: None,
            root: None,
            agent_seq: 0,
            last_ticket: None,
            turn_mode: None,
            providers: None,
            history: String::new(),
            progress: None,
            worker: None,
            options: None,
        })
    }

    /// Let the bots of bound spaces answer through their provider.
    pub fn with_providers(mut self, providers: Arc<ProvidersRuntime>) -> Self {
        self.providers = Some(providers);
        self
    }

    /// Let a supervisor watch this engine: its events, run and tokens are mirrored in `progress`.
    pub fn with_progress(mut self, progress: Arc<Progress>) -> Self {
        self.progress = Some(progress);
        self
    }

    /// Make this turn the run of a disposable worker, with the options of its session (tools, budget).
    pub fn with_worker(mut self, id: i64, options: Value) -> Self {
        self.worker = Some(id);
        self.options = Some(options);
        self
    }

    fn touch(&self) {
        if let Some(progress) = &self.progress {
            progress.touch();
        }
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    fn label(&self, space: &str) -> String {
        self.labels.get(space).cloned().unwrap_or_else(|| space.to_string())
    }

    fn store(&self) -> Option<arcula_core::Store> {
        self.app.memory(&self.account)
    }

    fn audit(&self, space: &str, run: Option<i64>, kind: &str, subject: &str, detail: Value) {
        let Some(store) = self.store() else { return };
        if let Err(error) = store.bot_audit(&self.account, space, run, kind, subject, &detail, arcula_core::now()) {
            tracing::warn!(%error, kind, "bots: audit row not written");
        }
    }

    /// Journal a refusal under the space that was refused.
    pub fn audit_denial(&self, space: &str, run: Option<i64>, kind: &str, subject: &str, denial: &Denial) {
        self.audit(space, run, kind, subject, json!({ "code": denial.code, "message": clip(&denial.message, 300) }));
    }

    // ---- output ---------------------------------------------------------------------

    /// Send a frame to every client of the space, and keep it for the stored message.
    fn emit(&mut self, value: Value) {
        self.touch();
        self.rec.record(&value);
        self.channel.publish(value);
    }

    fn say(&mut self, scope: &Scope, text: &str) {
        let value = match &scope.agent {
            Some(id) => json!({ "type": "agent_delta", "id": id, "text": text }),
            None => json!({ "type": "delta", "text": text }),
        };
        self.emit(value);
    }

    /// A short refusal shown through the localized error line of the chat, never raw English.
    fn refuse(&mut self, scope: &Scope, code: &str, message: &str) {
        let mut value = json!({ "type": "error", "code": code, "message": clip(message, 240), "retryable": false });
        if let Some(id) = &scope.agent {
            value["agent"] = json!(id);
        }
        self.emit(value);
    }

    /// Send a frame to the clients only: it is not part of the stored message.
    fn publish_only(&mut self, value: Value) {
        self.touch();
        self.channel.publish(value);
    }

    fn persist(&mut self, space: &str) {
        let (Some(id), Some(store)) = (self.message, self.store()) else { return };
        let events = Value::Array(self.rec.events.clone()).to_string();
        if let Err(error) = store.bot_update_message(&self.account, space, id, &self.rec.text, &events) {
            tracing::warn!(%error, "bots: message not stored");
        }
    }

    fn next_agent(&mut self) -> String {
        self.agent_seq += 1;
        format!("a{}", self.agent_seq)
    }

    // ---- entry points ---------------------------------------------------------------

    /// A message of the person: store it, run the turn, store the answer. Attachments are
    /// already resolved against the folder; their metadata is stored with the message and their
    /// text (or a `file_get` reference) is given to the provider.
    pub async fn message(&mut self, space: &str, text: &str, attachments: &[Attachment]) {
        let Some(store) = self.store() else {
            return self.abort("unavailable", "The memory is busy or locked.");
        };
        let now = arcula_core::now();
        match store.bot_ensure(&self.account, space, now) {
            Ok(true) => {}
            Ok(false) => return self.abort("not_found", "The bot of this space was retired."),
            Err(_) => return self.abort("unavailable", "The memory is busy or locked."),
        }
        let events = if attachments.is_empty() {
            "[]".to_string()
        } else {
            Value::Array(attachments.iter().map(Attachment::event).collect()).to_string()
        };
        if store.bot_add_message(&self.account, space, None, "user", text, &events, now).is_err() {
            return self.abort("unavailable", "The message could not be stored.");
        }
        drop(store);
        let prompt = attachments::prompt_for(&self.app, &self.account, text, attachments);
        self.turn(space, Input::Message { text: text.to_string(), prompt }).await;
    }

    /// A task of the autonomy worker: stored like a message of the person, but handed to the
    /// provider as it is, not read by the demo script (a word in a ticket must not pick a widget).
    pub async fn task(&mut self, space: &str, text: &str) {
        let Some(store) = self.store() else {
            return self.abort("unavailable", "The memory is busy or locked.");
        };
        let now = arcula_core::now();
        match store.bot_ensure(&self.account, space, now) {
            Ok(true) => {}
            Ok(false) => return self.abort("not_found", "The bot of this space was retired."),
            Err(_) => return self.abort("unavailable", "The memory is busy or locked."),
        }
        if store.bot_add_message(&self.account, space, None, "user", text, "[]", now).is_err() {
            return self.abort("unavailable", "The message could not be stored.");
        }
        drop(store);
        self.turn(space, Input::Prompt(text.to_string())).await;
    }

    /// An action on a widget of the space.
    pub async fn action(&mut self, space: &str, widget_id: &str, action: &str, values: &Value) {
        let Some(store) = self.store() else {
            return self.abort("unavailable", "The memory is busy or locked.");
        };
        let echo = |ok: bool, error: Option<(&str, Option<String>)>| {
            let mut frame = json!({ "type": "widget_action", "widget": widget_id, "action": action, "values": values, "ok": ok });
            if let Some((message, field)) = error {
                frame["error"] = json!(message);
                if let Some(field) = field {
                    frame["field"] = json!(field);
                }
            }
            frame
        };
        let now = arcula_core::now();
        let stored = store
            .bot_widget(&self.account, space, widget_id)
            .ok()
            .flatten()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let Some(stored) = stored else {
            // Unknown in this space: forged, from another space, or never sent.
            let _ = store.bot_ensure(&self.account, space, now);
            self.audit(space, None, "widget_action_refused", widget_id, json!({ "code": "unknown_widget", "action": clip(action, 40) }));
            self.publish_only(echo(false, Some(("Unknown component in this space.", None))));
            return self.finish_quiet("end_turn");
        };
        // The perimeter applies to the data inside the widget and to the action.
        let as_event = Event::Widget {
            id: widget_id.to_string(),
            kind: stored.get("kind").and_then(Value::as_str).unwrap_or("").to_string(),
            props: stored.get("props").cloned().unwrap_or(Value::Null),
            expires: None,
        };
        if let Err(denial) = self.tree.check_event(space, &as_event) {
            self.audit_denial(space, None, "widget_action_refused", widget_id, &denial);
            self.publish_only(echo(false, Some(("This component points outside the perimeter.", None))));
            return self.finish_quiet("end_turn");
        }
        let kind = stored.get("kind").and_then(Value::as_str).unwrap_or("").to_string();
        let accepted = match widget::check_action(&stored, action, values, now) {
            Ok(accepted) => accepted,
            Err(refused) => {
                self.audit(space, None, "widget_action_refused", widget_id, json!({ "code": refused.code, "action": clip(action, 40), "kind": kind }));
                self.publish_only(echo(false, Some((&refused.message, refused.field.clone()))));
                return self.finish_quiet("end_turn");
            }
        };
        let mut accepted = accepted;
        if kind == "ticket" {
            // The ticket service decides, as for the routes; the answer is the resolved ticket.
            let ticket = match stored.get("props").and_then(|p| p.get("ticket_id")) {
                Some(Value::String(id)) => id.clone(),
                Some(Value::Number(number)) => number.to_string(),
                _ => String::new(),
            };
            let ctx = Ctx {
                store: &store,
                tree: &self.tree,
                account: &self.account,
                root: space,
                actor: Actor::Person(self.account.clone()),
                run: None,
                parent: self.tree.parent_of(space),
            };
            match tickets::widget_action(&ctx, &ticket, action, &accepted.values) {
                Ok((resolved, sentence)) => {
                    accepted.patch = Some(tickets::widget_patch(&resolved));
                    accepted.result = sentence;
                }
                Err(failure) => {
                    self.audit(space, None, "widget_action_refused", widget_id, json!({ "code": failure.code, "action": clip(action, 40), "kind": kind }));
                    self.publish_only(echo(false, Some((&failure.message, failure.field.map(str::to_string)))));
                    return self.finish_quiet("end_turn");
                }
            }
        }
        if accepted.settling {
            let claimed = store
                .bot_widget_settle(&self.account, space, widget_id, &json!({ "action": clip(action, 40), "kind": kind }), now)
                .unwrap_or(false);
            if !claimed {
                self.audit(space, None, "widget_action_refused", widget_id, json!({ "code": "replay", "action": clip(action, 40), "kind": kind }));
                self.publish_only(echo(false, Some(("This action was already taken.", None))));
                return self.finish_quiet("end_turn");
            }
        }
        self.audit(space, None, "widget_action", widget_id, json!({ "action": clip(action, 40), "kind": kind }));
        // An approval that was asked for an MCP tool call is answered by running (or dropping) that call.
        let mcp = if kind == "approval" { self.mcp_claim(&store, space, widget_id, action) } else { None };
        drop(store);

        let mut frame = json!({
            "type": "widget_action", "widget": widget_id, "action": action,
            "values": accepted.values, "ok": true, "result": accepted.result,
        });
        if let Some(patch) = &accepted.patch {
            frame["patch"] = patch.clone();
        }
        let input = match accepted.feedback {
            _ if mcp.is_some() => mcp.map(Input::Mcp),
            widget::Feedback::UserText(text) => Some(Input::Text(text)),
            widget::Feedback::Notice(notice) => Some(Input::Prompt(notice.to_string())),
            widget::Feedback::None => None,
        };
        match input {
            Some(input) => self.turn_with(space, input, Some(frame)).await,
            None => self.turn_with(space, Input::Nothing, Some(frame)).await,
        }
    }

    /// Error before a run exists: tell the clients and end.
    fn abort(&mut self, code: &str, message: &str) {
        self.publish_only(json!({ "type": "error", "code": code, "message": message }));
        self.finish_quiet("error");
    }

    fn finish_quiet(&mut self, stop: &str) {
        self.publish_only(json!({ "type": "done", "stop": stop }));
    }

    async fn turn(&mut self, space: &str, input: Input) {
        self.turn_with(space, input, None).await
    }

    /// Open the run and the message, play the input, close both.
    async fn turn_with(&mut self, space: &str, input: Input, echo: Option<Value>) {
        self.root = Some(space.to_string());
        let provider_name = self.provider_name(space);
        let now = arcula_core::now();
        let Some(store) = self.store() else {
            return self.abort("unavailable", "The memory is busy or locked.");
        };
        let model = self.binding(space).and_then(|b| b.model).or_else(|| self.settings.get(space).and_then(|s| s.model.clone()));
        self.history = self.render_history(&store, space, &input);
        let run = store.bot_run_start(&self.account, space, None, &provider_name, model.as_deref(), now);
        let Ok(run) = run else {
            return self.abort("unavailable", "The run could not be recorded.");
        };
        if let Some(progress) = &self.progress {
            progress.run.store(run, Ordering::SeqCst);
        }
        self.message = store.bot_add_message(&self.account, space, Some(run), "assistant", "", "[]", now).ok();
        drop(store);
        if let Some(echo) = echo {
            self.emit(echo);
            self.persist(space);
        }
        let scope = Scope { agent: None, run, depth: 0, space: space.to_string() };
        let outcome = match input {
            Input::Nothing => Outcome::default(),
            Input::Text(text) => self.drive(space, &text, &scope).await,
            Input::Message { text, prompt } => {
                // A folder without a model on a real instance files the request: with its
                // attachments named, as a model would have received it.
                if provider_name == DEMO && !self.has_assistants() {
                    self.drive(space, &text, &scope).await
                } else {
                    self.drive(space, &prompt, &scope).await
                }
            }
            Input::Prompt(prompt) => self.prompts(space, vec![prompt], &scope).await,
            Input::Mcp(resume) => self.mcp_resume(space, resume, &scope).await,
        };
        let (stop, end, error) = if outcome.cancelled {
            ("cancelled", RunEnd::Cancelled, None)
        } else if let Some((code, message)) = &outcome.failed {
            self.publish_only(json!({ "type": "error", "code": code, "message": message }));
            ("error", RunEnd::Failed, Some(message.clone()))
        } else {
            ("end_turn", RunEnd::Succeeded, None)
        };
        if let Some((code, message)) = &outcome.failed {
            self.rec.record(&json!({ "type": "error", "code": code, "message": message }));
        }
        // Keep the stop reason so a reload can tell a finished reply from a stopped or empty run.
        self.rec.record(&json!({ "type": "done", "stop": stop }));
        self.persist(space);
        if let Some(store) = self.store() {
            let _ = store.bot_run_finish(&self.account, run, end, outcome.input_tokens, outcome.output_tokens, error.as_deref(), arcula_core::now());
            if outcome.cancelled {
                let _ = store.bot_audit(&self.account, space, Some(run), "turn_cancelled", "", &json!({}), arcula_core::now());
            }
        }
        self.finish_quiet(stop);
    }

    /// The binding of a space: its own, else the nearest ancestor's, else none (the demo answers).
    fn binding(&self, space: &str) -> Option<Binding> {
        binding::resolve(&self.tree, &self.settings, space)
    }

    fn provider_name(&self, space: &str) -> String {
        self.binding(space).map(|b| b.provider).unwrap_or_else(|| DEMO.to_string())
    }

    /// The last messages of the space before this turn, oldest first, bounded.
    fn render_history(&self, store: &arcula_core::Store, space: &str, input: &Input) -> String {
        let Ok(rows) = store.bot_messages_before(&self.account, space, None, HISTORY_MESSAGES + 2) else {
            return String::new();
        };
        let mut rows = rows.into_iter().peekable();
        // The message that opens this turn was stored just before it: it is the prompt, not history.
        let opening = match input {
            Input::Text(text) => Some(text.as_str()),
            Input::Message { text, .. } => Some(text.as_str()),
            _ => None,
        };
        if let (Some(text), Some(first)) = (opening, rows.peek()) {
            if first.role == "user" && first.content == text {
                rows.next();
            }
        }
        let mut lines: Vec<String> = Vec::new();
        let mut size = 0usize;
        for row in rows.take(HISTORY_MESSAGES) {
            let who = match row.role.as_str() {
                "user" => "User",
                "assistant" => "Assistant",
                _ => continue,
            };
            let text = clip(row.content.trim(), HISTORY_MESSAGE_CHARS);
            if text.is_empty() {
                continue;
            }
            size += text.chars().count();
            if size > HISTORY_CHARS {
                break;
            }
            lines.push(format!("{who}: {text}"));
        }
        lines.reverse();
        lines.join("\n")
    }

    // ---- driving a bot ----------------------------------------------------------------

    /// Run the bot of `actor` on a text: the demo script decides what the demo
    /// bot does; any other provider receives the text as it is.
    fn drive<'a>(&'a mut self, actor: &'a str, text: &'a str, scope: &'a Scope) -> futures_boxed::Fut<'a, Outcome> {
        Box::pin(async move {
            if self.cancel.is_cancelled() {
                return Outcome { cancelled: true, ..Outcome::default() };
            }
            let demo = self.provider_name(actor) == DEMO;
            let plan = if demo && self.has_assistants() {
                // A real instance never answers with demo content: what a folder without a
                // model is asked is filed in its todo.
                ask_plan(text, actor, &self.tree, &self.labels).unwrap_or_else(|| Plan::File(text.to_string()))
            } else if demo {
                let labels = self.labels.clone();
                demo_script::plan(text, actor, &self.tree, &move |space| {
                    labels.get(space).cloned().unwrap_or_else(|| space.to_string())
                })
            } else {
                ask_plan(text, actor, &self.tree, &self.labels).unwrap_or_else(|| Plan::Prompts(vec![text.to_string()]))
            };
            match plan {
                Plan::Prompts(list) => self.prompts(actor, list, scope).await,
                Plan::Delegate { target, question } => self.delegate(actor, &target, &question, scope).await,
                Plan::File(request) => self.file_request(actor, &request, scope),
                Plan::Mcp { server, tool, args } => self.mcp_call(actor, scope, &server, &tool, args).await,
                Plan::McpHelp => self.mcp_help(actor, scope),
            }
        })
    }

    /// Whether the account has a real model to talk to.
    fn has_assistants(&self) -> bool {
        self.store()
            .and_then(|store| store.providers_of(&self.account).ok())
            .is_some_and(|rows| rows.iter().any(|row| row.enabled && row.kind != DEMO))
    }

    /// The folder has no model: the request becomes a ticket of its todo, and the answer says so.
    fn file_request(&mut self, actor: &str, text: &str, scope: &Scope) -> Outcome {
        let fail = |message: &str| Outcome { failed: Some(("unavailable".into(), message.to_string())), ..Outcome::default() };
        let Some(store) = self.store() else { return fail("The memory is busy or locked.") };
        let ctx = Ctx {
            store: &store,
            tree: &self.tree,
            account: &self.account,
            root: actor,
            actor: Actor::Person(self.account.clone()),
            run: Some(scope.run),
            parent: self.tree.parent_of(actor),
        };
        let first = text.lines().find(|line| !line.trim().is_empty()).unwrap_or("-").trim();
        let title = super::stdio_memory::clip_bytes(first, arcula_core::tickets::TITLE_MAX);
        // The chat of the folder keeps the whole message when a ticket cannot hold it.
        let mut body = super::stdio_memory::clip_bytes(text, arcula_core::tickets::BODY_MAX - 8);
        if body.len() < text.len() {
            body.push_str(" […]");
        }
        let created = ctx.create_with(Some(actor), &title, &body, None, super::stdio_memory::HANDOFF_PRIORITY);
        drop(store);
        let ticket = match created {
            Ok(ticket) => ticket,
            Err(failure) => return fail(&failure.message),
        };
        let answer = arcula_core::prompt_text::filed_without_model(&self.label(actor), &ticket.id);
        self.say(scope, &answer);
        let mut outcome = Outcome::default();
        outcome.push_text(&answer);
        outcome
    }

    async fn prompts(&mut self, actor: &str, list: Vec<String>, scope: &Scope) -> Outcome {
        let mut total = Outcome::default();
        for prompt in list {
            if self.cancel.is_cancelled() {
                total.cancelled = true;
                break;
            }
            let outcome = self.provider_turn(actor, &prompt, scope).await;
            total.absorb(outcome);
            if total.stop() {
                break;
            }
        }
        total
    }

    /// What the bot of `actor` is told: the effective laws and truths of its folder (the general
    /// ones first, then each folder of the branch), the legacy pinned notes of the branch and its
    /// todo, within the budget; then the text set on the bot itself, if any.
    fn built(&self, actor: &str) -> super::prompt_build::Built {
        let general = Some(self.hub.general_space()).filter(|name| !name.is_empty()).unwrap_or("");
        let store = self.store();
        super::prompt_build::build(store.as_ref(), &self.memory, &self.account, general, &self.settings, &self.instructions, actor, arcula_core::now())
    }

    fn system_prompt(&self, actor: &str) -> String {
        let mut text = self.built(actor).prompt.text;
        if actor == self.hub.dispatcher_space() && !actor.is_empty() {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(super::autonomy::goals::DISPATCHER_PROMPT);
        }
        text
    }

    async fn provider_turn(&mut self, actor: &str, prompt: &str, scope: &Scope) -> Outcome {
        match self.binding(actor) {
            None => self.hub_turn(actor, DEMO, prompt, scope).await,
            Some(binding) => self.bound_turn(actor, &binding, prompt, scope).await,
        }
    }

    /// A turn on a provider registered in the hub (the demo provider, or a test double).
    async fn hub_turn(&mut self, actor: &str, name: &str, prompt: &str, scope: &Scope) -> Outcome {
        let provider = match self.hub.provider(name) {
            Ok(provider) => provider,
            Err(error) => return Outcome { failed: Some(("unavailable".into(), error.to_string())), ..Outcome::default() },
        };
        let request = SessionRequest {
            system: self.system_prompt(actor),
            model: self.settings.get(actor).and_then(|s| s.model.clone()),
            options: self.session_options(actor),
        };
        let started: Result<(Box<dyn Session>, Turn), ProviderError> = async {
            let session = provider.start_session(request).await?;
            let turn = session.send(UserMessage::new(prompt)).await?;
            Ok((session, turn))
        }
        .await;
        let (session, mut turn) = match started {
            Ok(pair) => pair,
            Err(error) => {
                return Outcome { failed: Some(("unavailable".into(), error.to_string())), ..Outcome::default() };
            }
        };
        let outcome = self.pump(actor, &mut turn, scope).await;
        session.close().await;
        outcome
    }

    /// A turn on a provider of the registry: the harness runs in the sandbox, with the scoped
    /// memory of the folder of the bot as its only memory, and the usage and cost are recorded.
    async fn bound_turn(&mut self, actor: &str, binding: &Binding, prompt: &str, scope: &Scope) -> Outcome {
        let fail = |code: &str, message: String| Outcome { failed: Some((code.to_string(), message)), ..Outcome::default() };
        let Some(runtime) = self.providers.clone() else {
            return fail("unavailable", "Providers are not set up on this server.".into());
        };
        let Some(store) = self.store() else {
            return fail("unavailable", "The memory is busy or locked.".into());
        };
        let row = match store.provider_get(&self.account, &binding.provider) {
            Ok(Some(row)) => row,
            Ok(None) => return fail("provider_missing", format!("The provider `{}` is not registered. Ask an administrator to add it or to unbind this folder.", clip(&binding.provider, 40))),
            Err(_) => return fail("unavailable", "The memory is busy or locked.".into()),
        };
        drop(store);
        if !row.enabled {
            return fail("provider_disabled", format!("The provider `{}` is switched off.", clip(&row.id, 40)));
        }
        if row.kind == "demo" {
            return self.hub_turn(actor, DEMO, prompt, scope).await;
        }
        let Some(home) = runtime.config.home.clone() else {
            return fail("unavailable", "The provider home is not configured on this server.".into());
        };
        let account_dir = self.app.accounts_dir.join(&self.account);
        if crate::keyring::Keyring::path(&account_dir).exists() {
            return fail("unavailable", "A harness cannot reach the memory of an encrypted account.".into());
        }
        let journal_dir = home.join("memory-journal");
        let workspace = runtime.config.workspace_root.join(format!("chat-{}-{}", row.id, uuid::Uuid::new_v4()));
        if std::fs::create_dir_all(&workspace).is_err() || std::fs::create_dir_all(&journal_dir).is_err() {
            return fail("unavailable", "The working folder of the harness cannot be created.".into());
        }
        let outcome = self.run_bound(actor, binding, &row, &runtime, &workspace, journal_dir, prompt, scope).await;
        let _ = std::fs::remove_dir_all(&workspace);
        outcome
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_bound(
        &mut self,
        actor: &str,
        binding: &Binding,
        row: &arcula_core::bots::providers::ProviderRow,
        runtime: &ProvidersRuntime,
        workspace: &std::path::Path,
        journal_dir: std::path::PathBuf,
        prompt: &str,
        scope: &Scope,
    ) -> Outcome {
        let fail = |code: &str, message: String| Outcome { failed: Some((code.to_string(), message)), ..Outcome::default() };
        let memory = match runtime.config.server_program() {
            Ok(exe) => MemoryBinding {
                exe,
                db: self.app.db_path.clone(),
                account: self.account.clone(),
                space: actor.to_string(),
                mode: Mode::ReadWrite,
                tools: None,
                general: self.hub.general_space().to_string(),
                journal: journal_dir.join(format!("{}.jsonl", self.account)),
            },
            Err(_) => return fail("unavailable", "The server cannot find its own program.".into()),
        };
        let provider = match runtime.build(row, workspace, Some(memory)).await {
            Ok(provider) => provider,
            Err(BuildError::Sandbox(error)) => return fail("sandbox_unavailable", plain_failure(&error.to_string())),
            Err(BuildError::NoHome) => return fail("unavailable", "The provider home is not configured on this server.".into()),
            Err(BuildError::Invalid(i)) => return fail("provider_invalid", format!("The provider is misconfigured ({}: {}).", i.field, i.message)),
            Err(BuildError::Other(message)) => return fail("provider_error", plain_failure(&message)),
        };
        let mut options = json!({});
        if let Some(effort) = &binding.effort {
            options["effort"] = json!(effort);
        }
        // The mode and the ceiling of the roles decide the tools; the row grants the rest.
        let built = self.built(actor);
        let granted: Option<Vec<String>> = serde_json::from_str::<Value>(&row.options)
            .ok()
            .and_then(|o| o.get("tools").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()));
        if let Some(tools) = super::role_policy::tools_for(&row.kind, built.mode, granted.as_deref(), built.roles.tool_ceiling.as_deref()) {
            options["tools"] = json!(tools);
        }
        let request = SessionRequest { system: built.prompt.text, model: binding.model.clone(), options };
        let session = match provider.open(request).await {
            Ok(session) => session,
            Err(error) => return fail(failure_code(&error.to_string()), plain_failure(&error.to_string())),
        };
        let text = if scope.agent.is_none() && !self.history.is_empty() {
            format!("Earlier in this conversation (oldest first):\n{}\n\nNew message from the user:\n{prompt}", self.history)
        } else {
            prompt.to_string()
        };
        let mut outcome = match session.send(UserMessage::new(text)).await {
            Ok(mut turn) => {
                let before = self.turn_mode.replace(built.mode);
                let outcome = self.pump(actor, &mut turn, scope).await;
                self.turn_mode = before;
                outcome
            }
            Err(error) => fail(failure_code(&error.to_string()), plain_failure(&error.to_string())),
        };
        let usage = session.usage();
        let cost = session.cost_usd();
        Box::new(session).close().await;
        if let Some((code, message)) = outcome.failed.take() {
            outcome.failed = Some((if code == "provider" { failure_code(&message).to_string() } else { code }, plain_failure(&message)));
        }
        self.audit(
            actor,
            Some(scope.run),
            "run_usage",
            &clip(&row.id, 40),
            json!({
                "provider": clip(&row.id, 40),
                "model": binding.model.clone().or_else(|| row.default_model.clone()),
                "input_tokens": usage.input_tokens,
                "output_tokens": usage.output_tokens,
                "cached_input_tokens": usage.cached_input_tokens,
                "cost_usd": cost,
            }),
        );
        outcome
    }

    /// Forward the events of one provider turn: perimeter, schema, ids, bounds.
    async fn pump(&mut self, actor: &str, turn: &mut Turn, scope: &Scope) -> Outcome {
        let mut out = Outcome::default();
        let mut ids: HashMap<String, String> = HashMap::new();
        let mut hidden: HashSet<String> = HashSet::new();
        let mut open: Vec<String> = Vec::new();
        let cancel = self.cancel.clone();
        let mut cancel_sent = false;
        loop {
            let event = tokio::select! {
                event = turn.next() => event,
                _ = cancel.cancelled(), if !cancel_sent => {
                    turn.cancel();
                    cancel_sent = true;
                    continue;
                }
            };
            let Some(mut event) = event else { break };
            self.touch();
            // The demo fixtures name the space of the bot as `$space`: bind it before the check.
            if let Event::Widget { props, .. } = &mut event {
                bind_space(props, &scope.space);
                if let Some(ticket) = &self.last_ticket {
                    bind_ticket(props, ticket);
                }
            }
            let checked = self.tree.check_event(actor, &event);
            if let Err(denial) = checked {
                let subject = match &event {
                    Event::NestedAgentStart { space: Some(space), .. } => space.clone(),
                    Event::ToolCall { name, .. } => name.clone(),
                    Event::Widget { kind, .. } => kind.clone(),
                    _ => String::new(),
                };
                self.audit_denial(actor, Some(scope.run), "event_denied", &subject, &denial);
                match &event {
                    Event::NestedAgentStart { id, .. } | Event::ToolCall { id, .. } => {
                        hidden.insert(id.clone());
                    }
                    _ => {}
                }
                if matches!(event, Event::NestedAgentStart { .. } | Event::ToolCall { .. } | Event::Widget { .. }) {
                    self.refuse(scope, "refused", &denial.message);
                }
                continue;
            }
            // A planning bot never runs a tool outside its set, whatever the harness was told.
            if let (Some(mode), Event::ToolCall { id, name, .. }) = (self.turn_mode, &event) {
                if let Err(denial) = super::role_policy::check_call(mode, name) {
                    self.audit_denial(actor, Some(scope.run), "tool_denied_by_mode", name, &denial);
                    hidden.insert(id.clone());
                    self.refuse(scope, "refused", &denial.message);
                    if !cancel_sent {
                        turn.cancel();
                        cancel_sent = true;
                    }
                    continue;
                }
            }
            match event {
                Event::Delta { text } => {
                    out.push_text(&text);
                    self.say(scope, &text);
                }
                Event::ToolCall { id, name, input } => {
                    // A `ticket_*` call is run by the server for this bot, inside its perimeter.
                    let ticket_call = (tickets::is_ticket_tool(&name) || super::autonomy::tools::is_tool(&name)).then(|| (id.clone(), name.clone(), input.clone()));
                    let input = if input.to_string().len() > MAX_TOOL_INPUT_BYTES { json!({ "truncated": true }) } else { input };
                    let mut frame = json!({ "type": "tool_call", "id": id, "name": clip(&name, 80), "input": input });
                    if let Some(agent) = &scope.agent {
                        frame["agent"] = json!(agent);
                    }
                    self.emit(frame);
                    if let Some((call, name, input)) = ticket_call {
                        // The provider cannot have run it: any result it sends for this call is dropped.
                        hidden.insert(call.clone());
                        self.ticket_tool(actor, scope, &call, &name, &input);
                    }
                }
                Event::ToolResult { id, content, is_error } => {
                    if hidden.contains(&id) {
                        continue;
                    }
                    let mut frame = json!({ "type": "tool_result", "id": id, "content": clip(&content, MAX_TOOL_RESULT_CHARS), "is_error": is_error });
                    if let Some(agent) = &scope.agent {
                        frame["agent"] = json!(agent);
                    }
                    self.emit(frame);
                }
                Event::NestedAgentStart { id, label, space, provider } => {
                    let global = self.next_agent();
                    ids.insert(id, global.clone());
                    if let Some(space) = &space {
                        if let Ok(route) = self.tree.route(actor, space) {
                            self.journal_route(actor, space, &route, scope);
                        }
                    }
                    let mut frame = json!({ "type": "agent_start", "id": global, "label": clip(&label, 80) });
                    if let Some(space) = space {
                        frame["space"] = json!(clip(&space, 80));
                    }
                    if let Some(provider) = provider {
                        frame["provider"] = json!(clip(&provider, 40));
                    }
                    if let Some(parent) = &scope.agent {
                        frame["parent"] = json!(parent);
                    }
                    open.push(global);
                    self.emit(frame);
                }
                Event::NestedAgentDelta { id, text } => {
                    if let Some(global) = ids.get(&id) {
                        let frame = json!({ "type": "agent_delta", "id": global, "text": text });
                        self.emit(frame);
                    }
                }
                Event::NestedAgentEnd { id } => {
                    if let Some(global) = ids.get(&id).cloned() {
                        open.retain(|open| *open != global);
                        self.emit(json!({ "type": "agent_end", "id": global }));
                    }
                }
                Event::Widget { id, kind, mut props, expires } => {
                    if kind == "ticket" {
                        // A ticket widget shows the ticket, not what a provider says about it.
                        match self.resolve_ticket(actor, scope, &props) {
                            Ok(resolved) => props = resolved,
                            Err(reason) => {
                                self.audit(actor, Some(scope.run), "widget_refused", &kind, json!({ "reason": clip(&reason, 200) }));
                                self.say(scope, &widget::placeholder(&kind, &reason));
                                continue;
                            }
                        }
                    }
                    if let Err(reason) = widget::validate(&kind, &props) {
                        self.audit(actor, Some(scope.run), "widget_refused", &kind, json!({ "reason": clip(&reason, 200) }));
                        self.say(scope, &widget::placeholder(&kind, &reason));
                        continue;
                    }
                    // Ids are unique per space: the run number keeps two turns apart.
                    let global = format!("r{}-{}", scope.run, clip(&id, 60));
                    let mut frame = json!({ "type": "widget", "id": global, "kind": kind, "props": props });
                    if let Some(expires) = expires {
                        frame["expires"] = json!(expires);
                    }
                    if let Some(agent) = &scope.agent {
                        frame["agent"] = json!(agent);
                    }
                    self.emit(frame);
                    // A widget is usable at once: it must be stored before the turn ends.
                    let root = self.root_space_hint(scope);
                    self.persist(&root);
                }
                Event::Usage(usage) => {
                    out.input_tokens += usage.input_tokens;
                    out.output_tokens += usage.output_tokens;
                    if let Some(progress) = &self.progress {
                        progress.input_tokens.fetch_add(usage.input_tokens, Ordering::SeqCst);
                        progress.output_tokens.fetch_add(usage.output_tokens, Ordering::SeqCst);
                    }
                }
                Event::Done { stop } => {
                    out.cancelled |= stop == StopReason::Cancelled;
                    break;
                }
                Event::Error { code, message, .. } => {
                    let reason = match code {
                        ErrorCode::Unavailable | ErrorCode::Timeout => "unavailable",
                        ErrorCode::Limit => "limit",
                        ErrorCode::Provider | ErrorCode::Protocol => "provider",
                    };
                    out.failed = Some((reason.to_string(), clip(&message, 400)));
                    if scope.agent.is_some() {
                        self.refuse(scope, reason, &message);
                        out.failed = None;
                    }
                    break;
                }
            }
        }
        for global in open.into_iter().rev() {
            self.emit(json!({ "type": "agent_end", "id": global }));
        }
        out
    }

    /// The props of a ticket widget, read from the ticket inside the perimeter of the bot.
    fn resolve_ticket(&self, actor: &str, scope: &Scope, props: &Value) -> Result<Value, String> {
        let id = props.get("ticket_id").and_then(Value::as_str).ok_or("the ticket is not named")?;
        let store = self.store().ok_or("the memory is busy")?;
        let ctx = Ctx { store: &store, tree: &self.tree, account: &self.account, root: actor, actor: Actor::Bot(actor.to_string()), run: Some(scope.run), parent: self.tree.parent_of(actor) };
        ctx.get(id).map(|detail| tickets::widget_props(&detail.ticket)).map_err(|failure| failure.message)
    }

    /// Run one typed `ticket_*` call of the bot of `actor` and report the outcome in the transcript.
    fn ticket_tool(&mut self, actor: &str, scope: &Scope, call: &str, name: &str, input: &Value) {
        if super::autonomy::tools::is_tool(name) {
            return self.manager_tool(actor, scope, call, name, input);
        }
        // A disposable worker reports; and a plan bot does not take an execution ticket.
        let refusal = if self.worker.is_some() {
            Some("A disposable worker reports; it does not touch tickets.".to_string())
        } else {
            self.plan_refusal(actor, name, input)
        };
        if let Some(message) = refusal {
            self.audit(actor, Some(scope.run), "ticket_tool_refused", &clip(name, 40), json!({ "call": clip(call, 60), "reason": "mode" }));
            let mut frame = json!({ "type": "tool_result", "id": call, "content": message, "is_error": true });
            if let Some(agent) = &scope.agent {
                frame["agent"] = json!(agent);
            }
            return self.emit(frame);
        }
        let (content, is_error, last) = match tickets::Tool::parse(name, input) {
            Err(message) => (message, true, None),
            Ok(tool) => match self.store() {
                None => ("The memory is busy or locked.".to_string(), true, None),
                Some(store) => {
                    let ctx = Ctx { store: &store, tree: &self.tree, account: &self.account, root: actor, actor: Actor::Bot(actor.to_string()), run: Some(scope.run), parent: self.tree.parent_of(actor) };
                    match tool.run(&ctx) {
                        Ok((value, last)) => (value.to_string(), false, last),
                        Err(failure) => (failure.body()["error"].to_string(), true, None),
                    }
                }
            },
        };
        if last.is_some() {
            self.last_ticket = last;
        }
        self.audit(actor, Some(scope.run), if is_error { "ticket_tool_refused" } else { "ticket_tool" }, &clip(name, 40), json!({ "call": clip(call, 60) }));
        let mut frame = json!({ "type": "tool_result", "id": call, "content": clip(&content, MAX_TOOL_RESULT_CHARS), "is_error": is_error });
        if let Some(agent) = &scope.agent {
            frame["agent"] = json!(agent);
        }
        self.emit(frame);
    }

    /// A plan bot takes no execution ticket: refuse a claim, or a move to in progress, of a ticket
    /// that is not a plan ticket. The queue never hands one to it; this keeps its own tool calls to
    /// the same rule.
    fn plan_refusal(&self, actor: &str, name: &str, input: &Value) -> Option<String> {
        let takes = name == "ticket_claim" || (name == "ticket_transition" && input.get("state").and_then(Value::as_str) == Some("in_progress"));
        if !takes {
            return None;
        }
        let store = self.store()?;
        if store.autonomy_mode_of(&self.account, actor).ok()? != arcula_core::bots::autonomy::modes::Mode::Plan {
            return None;
        }
        let id = input.get("ticket").and_then(Value::as_str)?;
        (store.autonomy_ticket(id).ok()?.kind != "plan").then(|| "A plan bot does not take execution tickets: it orders and clarifies them. Leave this one to a bot that executes.".to_string())
    }

    /// Run one goal, budget, worker or wake call. See `autonomy::tools` for who has which.
    fn manager_tool(&mut self, actor: &str, scope: &Scope, call: &str, name: &str, input: &Value) {
        let (content, is_error) = match self.store() {
            None => ("The memory is busy or locked.".to_string(), true),
            Some(store) => {
                let mode = store.autonomy_mode_of(&self.account, actor).unwrap_or(arcula_core::bots::autonomy::modes::Mode::Hybrid);
                let ctx = super::autonomy::tools::ToolCtx {
                    store: &store,
                    account: &self.account,
                    actor,
                    tree: super::api::visible(&self.memory, &self.account),
                    mode,
                    dispatcher: self.hub.dispatcher_space(),
                    worker: self.worker,
                    limits: arcula_core::bots::autonomy::workers::WorkerLimits::default(),
                    now: arcula_core::now(),
                };
                match super::autonomy::tools::run(&ctx, name, input) {
                    Ok(value) => (value.to_string(), false),
                    Err(message) => (message, true),
                }
            }
        };
        self.audit(actor, Some(scope.run), if is_error { "manager_tool_refused" } else { "manager_tool" }, &clip(name, 40), json!({ "call": clip(call, 60) }));
        let mut frame = json!({ "type": "tool_result", "id": call, "content": clip(&content, MAX_TOOL_RESULT_CHARS), "is_error": is_error });
        if let Some(agent) = &scope.agent {
            frame["agent"] = json!(agent);
        }
        self.emit(frame);
    }

    /// What the provider session is told besides the prompt: the mode, and for a worker the tools it may use.
    fn session_options(&self, actor: &str) -> Value {
        if let Some(options) = &self.options {
            return options.clone();
        }
        match self.store().and_then(|store| store.autonomy_mode_of(&self.account, actor).ok()) {
            Some(arcula_core::bots::autonomy::modes::Mode::Plan) => json!({ "mode": "plan" }),
            _ => Value::Null,
        }
    }

    /// The space whose conversation holds the message being built.
    fn root_space_hint(&self, scope: &Scope) -> String {
        self.root.clone().unwrap_or_else(|| scope.space.clone())
    }

    /// Journal the way a delegation travels.
    fn journal_route(&self, from: &str, to: &str, route: &Route, scope: &Scope) {
        let (kind, via) = match route {
            Route::Down => ("delegation", None),
            Route::Up => ("delegation", None),
            Route::ViaAncestor(ancestor) => ("delegation_via_ancestor", Some(ancestor.clone())),
        };
        let way = match route {
            Route::Down => "down",
            Route::Up => "up",
            Route::ViaAncestor(_) => "via_ancestor",
        };
        self.audit(from, Some(scope.run), kind, to, json!({ "from": from, "to": to, "route": way, "via": via, "depth": scope.depth + 1 }));
    }

    // ---- delegation ---------------------------------------------------------------

    /// Hand a question to another space and return its short answer. The nested
    /// events stream under agent ids; the asking bot only keeps the answer.
    async fn delegate(&mut self, actor: &str, target: &str, question: &str, scope: &Scope) -> Outcome {
        let refuse = |this: &mut Engine, denial: Denial, scope: &Scope| -> Outcome {
            this.audit_denial(actor, Some(scope.run), "delegation_denied", target, &denial);
            this.refuse(scope, "refused", &denial.message);
            Outcome::default()
        };
        let depth = scope.depth + 1;
        if depth > MAX_DELEGATION_DEPTH {
            let denial = Denial { code: "depth", message: format!("Delegation is limited to {MAX_DELEGATION_DEPTH} levels.") };
            return refuse(self, denial, scope);
        }
        let route = match self.tree.route(actor, target) {
            Ok(route) => route,
            Err(denial) => return refuse(self, denial, scope),
        };
        let now = arcula_core::now();
        let Some(store) = self.store() else {
            let denial = Denial { code: "unavailable", message: "The memory is busy or locked.".into() };
            return refuse(self, denial, scope);
        };
        // A space gets its bot the first time it is asked (until bots are managed elsewhere).
        match store.bot_ensure(&self.account, target, now) {
            Ok(true) => {}
            _ => {
                drop(store);
                let denial = Denial { code: "no_bot", message: format!("`{target}` has no active bot.") };
                return refuse(self, denial, scope);
            }
        }
        let provider = self.provider_name(target);
        let child_run = match store.bot_run_start(&self.account, target, Some(scope.run), &provider, None, now) {
            Ok(run) => run,
            Err(_) => {
                drop(store);
                let denial = Denial { code: "unavailable", message: "The run could not be recorded.".into() };
                return refuse(self, denial, scope);
            }
        };
        drop(store);
        self.journal_route(actor, target, &route, scope);

        // The asking bot sees a relay when the question goes through an ancestor.
        let mut relay: Option<String> = None;
        let mut parent = scope.agent.clone();
        if let Route::ViaAncestor(ancestor) = &route {
            let id = self.next_agent();
            let mut frame = json!({ "type": "agent_start", "id": id, "label": clip(&self.label(ancestor), 80), "space": ancestor, "provider": self.provider_name(ancestor) });
            if let Some(parent) = &parent {
                frame["parent"] = json!(parent);
            }
            self.emit(frame);
            let note = format!("Relaying the question from `{}` to `{}`. ", clip(actor, 60), clip(target, 60));
            self.emit(json!({ "type": "agent_delta", "id": id, "text": note }));
            parent = Some(id.clone());
            relay = Some(id);
        }
        let agent = self.next_agent();
        let mut frame = json!({ "type": "agent_start", "id": agent, "label": clip(&self.label(target), 80), "space": target, "provider": provider });
        if let Some(parent) = &parent {
            frame["parent"] = json!(parent);
        }
        self.emit(frame);

        let child = Scope { agent: Some(agent.clone()), run: child_run, depth, space: target.to_string() };
        let outcome = self.drive(target, question, &child).await;
        self.emit(json!({ "type": "agent_end", "id": agent }));
        if let Some(relay) = relay {
            self.emit(json!({ "type": "agent_end", "id": relay }));
        }
        let end = if outcome.cancelled {
            RunEnd::Cancelled
        } else if outcome.failed.is_some() {
            RunEnd::Failed
        } else {
            RunEnd::Succeeded
        };
        if let Some(store) = self.store() {
            let error = outcome.failed.as_ref().map(|(_, message)| message.as_str());
            let _ = store.bot_run_finish(&self.account, child_run, end, outcome.input_tokens, outcome.output_tokens, error, arcula_core::now());
        }
        let mut result = Outcome { cancelled: outcome.cancelled, input_tokens: outcome.input_tokens, output_tokens: outcome.output_tokens, ..Outcome::default() };
        if let Some((_, message)) = &outcome.failed {
            self.say(scope, &format!("[`{}` failed: {}] ", clip(target, 60), clip(message, 200)));
        } else if !outcome.cancelled {
            // Only the short answer comes back to the asking bot, never the nested transcript.
            let answer = format!("Answer from {}: {}", self.label(target), outcome.text.trim());
            result.push_text(&answer);
            self.say(scope, &format!("{answer} "));
        }
        result
    }
}

/// `/ask <folder> <question>` hands a question to another folder, for a bot whose provider
/// does not decide delegations itself. The folder is named by its space name or its label.
fn ask_plan(text: &str, actor: &str, tree: &Tree, labels: &BTreeMap<String, String>) -> Option<Plan> {
    let rest = text.trim().strip_prefix("/ask")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim_start();
    let (name, question) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let question = question.trim();
    if name.is_empty() || question.is_empty() {
        return None;
    }
    let target = tree
        .spaces()
        .find(|space| space.as_str() == name)
        .or_else(|| tree.spaces().find(|space| labels.get(*space).is_some_and(|label| label.eq_ignore_ascii_case(name))))
        .cloned()
        .unwrap_or_else(|| name.to_string());
    let _ = actor;
    Some(Plan::Delegate { target, question: question.to_string() })
}

/// The class of a failure of a harness, from its text.
fn failure_code(message: &str) -> &'static str {
    let lower = message.to_ascii_lowercase();
    for (code, needles) in [
        ("credential_missing", &["credential_missing"][..]),
        ("unauthenticated", &["unauthenticated", "unauthorized", "401", "not logged in", "invalid api key", "no api key", "authentication"]),
        ("quota", &["over_budget", "quota", "rate limit", "rate_limit", "429", "insufficient", "billing", "usage limit"]),
        ("sandbox_unavailable", &["sandbox_unavailable"]),
        ("executable_unavailable", &["executable_unavailable"]),
        ("model_unavailable", &["model_unavailable", "model not found", "unknown model"]),
        ("version_refused", &["version_refused"]),
        ("native_memory", &["native_memory", "memory_outside_scribe"]),
        ("timeout", &["timeout", "timed out"]),
    ] {
        if needles.iter().any(|needle| lower.contains(needle)) {
            return code;
        }
    }
    "provider_error"
}

/// What a person reads when a harness fails: plain words, no path, no secret.
fn plain_failure(message: &str) -> String {
    let said = match failure_code(message) {
        "credential_missing" => "The assistant has no credentials on this server. An administrator must put the credential file of the provider in place.".to_string(),
        "unauthenticated" => "The assistant is not signed in, or its credential was refused. An administrator must sign in again.".to_string(),
        "quota" => "The assistant reached its usage limit or its budget. Try again later.".to_string(),
        "sandbox_unavailable" => "The protected environment for assistants is not available on this server, so the assistant was not started.".to_string(),
        "executable_unavailable" => "The assistant program cannot be started on this server.".to_string(),
        "model_unavailable" => "The model chosen for this folder is not available.".to_string(),
        "version_refused" => "The installed version of the assistant program is not accepted.".to_string(),
        "native_memory" => "The assistant tried to keep a memory outside Scribe; the run was stopped.".to_string(),
        "timeout" => "The assistant took too long and was stopped.".to_string(),
        _ => format!("The assistant failed: {}", clip(message.trim(), 240)),
    };
    SecretRedactor::new().redact(&said)
}

/// What a turn starts from.
pub enum Input {
    /// A message (from the person, or an option they picked).
    Text(String),
    /// A message with its provider prompt (text plus attachments), and its raw text for the demo.
    Message { text: String, prompt: String },
    /// A fixed prompt for the provider (a notice about an action).
    Prompt(String),
    /// Only the echo of an action.
    Nothing,
    /// The answer of the person to the approval of an MCP tool call (#265).
    Mcp(mcp_turn::Resume),
}

/// Replace `$space` in the strings of the props of a demo widget.
fn bind_space(value: &mut Value, space: &str) {
    match value {
        Value::String(text) if text.contains("$space") => *text = text.replace("$space", space),
        Value::Array(items) => items.iter_mut().for_each(|item| bind_space(item, space)),
        Value::Object(map) => map.values_mut().for_each(|item| bind_space(item, space)),
        _ => {}
    }
}

/// Replace `$ticket` in the `ticket_id` of a demo widget.
fn bind_ticket(props: &mut Value, ticket: &str) {
    if let Some(Value::String(id)) = props.get_mut("ticket_id") {
        if id == "$ticket" {
            *id = ticket.to_string();
        }
    }
}

mod futures_boxed {
    use std::future::Future;
    use std::pin::Pin;
    pub type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
}
