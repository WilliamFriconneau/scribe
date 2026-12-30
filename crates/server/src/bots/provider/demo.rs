// SPDX-License-Identifier: AGPL-3.0-only
//! Deterministic demo provider (#213).
//!
//! A provider driven by fixtures, for tests and offline demos. It lives
//! outside the product path: nothing in the server depends on it, and the same
//! prompt always yields the same events (only the optional delays depend on the
//! clock).
//!
//! A fixture has a name, an optional `trigger` (a word looked for, ignoring
//! case, in the user message) and a list of steps. The first fixture whose
//! trigger matches answers; otherwise the fixture named `default` does. The
//! built-in set is in `demo_fixtures.json` and covers text chunks, nested agent
//! calls, tool calls, widgets, an error, a slow stream and a secret leak (for
//! the redaction hook). Custom sets can be loaded from JSON with
//! [`DemoProvider::from_json`].
//!
//! Steps:
//!
//! | `step` | Fields |
//! |---|---|
//! | `text` | `chunks`, `repeat` (default 1), `delay_ms` (after each chunk) |
//! | `nested_agent` | `id`, `label`, `space?`, `provider?`, `chunks`, `delay_ms` |
//! | `tool` | `id`, `name`, `input`, `result`, `is_error` |
//! | `widget` | `id`, `kind`, `props`, `expires?` |
//! | `usage` | `input_tokens`, `output_tokens` |
//! | `wait` | `ms` |
//! | `error` | `code`, `message`, `retryable` (terminal) |
//! | `raw` | `event` (any [`Event`], for edge cases) |
//!
//! A script that does not end with a terminal event ends with `done` /
//! `end_turn`. Every fixture is checked at load time by running its events
//! through the same guard as a live turn.

use super::event::{ErrorCode, Event, Limits, StopReason, Usage};
use super::guard::{NoRedaction, Redactor, TurnGuard, UsageMeter};
use super::{
    BoxFuture, CancelToken, Emitter, Flow, Provider, ProviderError, Session, SessionRequest, Turn,
    TurnSlot, UsageReport, UserMessage, TURN_CHANNEL_CAPACITY,
};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// The fixtures shipped with the provider.
pub const BUILTIN_FIXTURES: &str = include_str!("demo_fixtures.json");

/// Name of the fixture used when no trigger matches.
pub const DEFAULT_FIXTURE: &str = "default";

fn one() -> u32 {
    1
}

/// One scripted step.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Text {
        chunks: Vec<String>,
        #[serde(default = "one")]
        repeat: u32,
        #[serde(default)]
        delay_ms: u64,
    },
    NestedAgent {
        id: String,
        label: String,
        #[serde(default)]
        space: Option<String>,
        #[serde(default)]
        provider: Option<String>,
        chunks: Vec<String>,
        #[serde(default)]
        delay_ms: u64,
    },
    Tool {
        id: String,
        name: String,
        #[serde(default)]
        input: Value,
        result: String,
        #[serde(default)]
        is_error: bool,
    },
    Widget {
        id: String,
        kind: String,
        #[serde(default)]
        props: Value,
        #[serde(default)]
        expires: Option<i64>,
    },
    Usage {
        input_tokens: u64,
        output_tokens: u64,
    },
    Wait {
        ms: u64,
    },
    Error {
        code: ErrorCode,
        message: String,
        #[serde(default)]
        retryable: bool,
    },
    Raw {
        event: Event,
    },
}

/// A named script with an optional trigger word.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fixture {
    pub name: String,
    #[serde(default)]
    pub trigger: Option<String>,
    pub steps: Vec<Step>,
}

/// A compiled action: emit an event, or wait.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Emit(Event),
    Wait(Duration),
}

/// Most chunks a fixture can generate with `repeat` (keeps a typo from
/// producing an endless script).
const MAX_REPEAT: u32 = 10_000;

impl Fixture {
    /// Compile the steps to a flat list of actions.
    pub fn compile(&self) -> Vec<Action> {
        let mut out = Vec::new();
        let pause = |ms: u64, out: &mut Vec<Action>| {
            if ms > 0 {
                out.push(Action::Wait(Duration::from_millis(ms)));
            }
        };
        for step in &self.steps {
            match step {
                Step::Text {
                    chunks,
                    repeat,
                    delay_ms,
                } => {
                    for _ in 0..(*repeat).min(MAX_REPEAT) {
                        for text in chunks {
                            out.push(Action::Emit(Event::Delta { text: text.clone() }));
                            pause(*delay_ms, &mut out);
                        }
                    }
                }
                Step::NestedAgent {
                    id,
                    label,
                    space,
                    provider,
                    chunks,
                    delay_ms,
                } => {
                    out.push(Action::Emit(Event::NestedAgentStart {
                        id: id.clone(),
                        label: label.clone(),
                        space: space.clone(),
                        provider: provider.clone(),
                    }));
                    for text in chunks {
                        out.push(Action::Emit(Event::NestedAgentDelta {
                            id: id.clone(),
                            text: text.clone(),
                        }));
                        pause(*delay_ms, &mut out);
                    }
                    out.push(Action::Emit(Event::NestedAgentEnd { id: id.clone() }));
                }
                Step::Tool {
                    id,
                    name,
                    input,
                    result,
                    is_error,
                } => {
                    out.push(Action::Emit(Event::ToolCall {
                        id: id.clone(),
                        name: name.clone(),
                        input: input.clone(),
                    }));
                    out.push(Action::Emit(Event::ToolResult {
                        id: id.clone(),
                        content: result.clone(),
                        is_error: *is_error,
                    }));
                }
                Step::Widget {
                    id,
                    kind,
                    props,
                    expires,
                } => out.push(Action::Emit(Event::Widget {
                    id: id.clone(),
                    kind: kind.clone(),
                    props: props.clone(),
                    expires: *expires,
                })),
                Step::Usage {
                    input_tokens,
                    output_tokens,
                } => out.push(Action::Emit(Event::Usage(Usage {
                    input_tokens: *input_tokens,
                    output_tokens: *output_tokens,
                    cached_input_tokens: None,
                }))),
                Step::Wait { ms } => pause(*ms, &mut out),
                Step::Error {
                    code,
                    message,
                    retryable,
                } => out.push(Action::Emit(Event::error(
                    *code,
                    message.clone(),
                    *retryable,
                ))),
                Step::Raw { event } => out.push(Action::Emit(event.clone())),
            }
        }
        if !matches!(out.last(), Some(Action::Emit(e)) if e.is_terminal()) {
            out.push(Action::Emit(Event::Done {
                stop: StopReason::EndTurn,
            }));
        }
        out
    }

    /// Check the script against the stream rules, without delays.
    pub fn validate(&self) -> Result<(), String> {
        let mut guard = TurnGuard::new(Limits::default(), Arc::new(NoRedaction));
        for action in self.compile() {
            if let Action::Emit(event) = action {
                guard
                    .admit(event)
                    .map_err(|v| format!("fixture `{}`: {v}", self.name))?;
            }
        }
        Ok(())
    }

    fn matches(&self, prompt_lower: &str) -> bool {
        self.trigger
            .as_ref()
            .is_some_and(|t| !t.is_empty() && prompt_lower.contains(&t.to_lowercase()))
    }
}

/// The scripted provider.
pub struct DemoProvider {
    name: String,
    fixtures: Arc<Vec<Fixture>>,
    redactor: Arc<dyn Redactor>,
    limits: Limits,
}

impl DemoProvider {
    /// The built-in fixtures.
    pub fn builtin() -> Self {
        Self::from_json(BUILTIN_FIXTURES).expect("the built-in fixtures are valid")
    }

    /// Fixtures from a JSON array. Every fixture is validated; one fixture
    /// named [`DEFAULT_FIXTURE`] is required.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let fixtures: Vec<Fixture> =
            serde_json::from_str(text).map_err(|e| format!("invalid fixtures: {e}"))?;
        Self::new(fixtures)
    }

    pub fn new(fixtures: Vec<Fixture>) -> Result<Self, String> {
        for (i, f) in fixtures.iter().enumerate() {
            if fixtures[..i].iter().any(|o| o.name == f.name) {
                return Err(format!("duplicate fixture name `{}`", f.name));
            }
            f.validate()?;
        }
        if !fixtures.iter().any(|f| f.name == DEFAULT_FIXTURE) {
            return Err(format!("a fixture named `{DEFAULT_FIXTURE}` is required"));
        }
        Ok(DemoProvider {
            name: "demo".into(),
            fixtures: Arc::new(fixtures),
            redactor: Arc::new(NoRedaction),
            limits: Limits::default(),
        })
    }

    /// Use a redactor (a test can register the value a fixture leaks).
    pub fn with_redactor(mut self, redactor: Arc<dyn Redactor>) -> Self {
        self.redactor = redactor;
        self
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// The fixture that answers a prompt.
    pub fn select(&self, prompt: &str) -> &Fixture {
        select(&self.fixtures, prompt)
    }
}

/// A task of the autonomy worker names its ticket and its version. A fixture writes `"$ticket"`
/// and `"$version"` in the input of a tool call, and they are bound here from the task text.
fn bind_task(actions: Vec<Action>, text: &str) -> Vec<Action> {
    let first = |marker: &str| text.split(marker).nth(1).and_then(|rest| rest.split_whitespace().next()).map(str::to_string);
    let (Some(ticket), version) = (
        first("ticket ").filter(|_| text.starts_with("You are working on ticket") || text.starts_with("Your turn ended")),
        ["Its version is ", "expected_version "]
            .iter()
            .find_map(|marker| text.split(marker).nth(1))
            .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|digits| digits.parse::<i64>().ok()),
    ) else {
        return actions;
    };
    fn bind(value: &mut Value, ticket: &str, version: Option<i64>) {
        match value {
            Value::String(text) if text == "$ticket" => *text = ticket.to_string(),
            Value::String(text) if text == "$version" => {
                if let Some(version) = version {
                    *value = Value::from(version);
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| bind(item, ticket, version)),
            Value::Object(map) => map.values_mut().for_each(|item| bind(item, ticket, version)),
            _ => {}
        }
    }
    actions
        .into_iter()
        .map(|action| match action {
            Action::Emit(Event::ToolCall { id, name, mut input }) => {
                bind(&mut input, &ticket, version);
                Action::Emit(Event::ToolCall { id, name, input })
            }
            other => other,
        })
        .collect()
}

fn select<'a>(fixtures: &'a [Fixture], prompt: &str) -> &'a Fixture {
    let lower = prompt.to_lowercase();
    fixtures
        .iter()
        .find(|f| f.matches(&lower))
        .or_else(|| fixtures.iter().find(|f| f.name == DEFAULT_FIXTURE))
        .expect("a default fixture exists")
}

impl Provider for DemoProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn redactor(&self) -> Arc<dyn Redactor> {
        self.redactor.clone()
    }

    fn start_session(
        &self,
        _request: SessionRequest,
    ) -> BoxFuture<'_, Result<Box<dyn Session>, ProviderError>> {
        let session = DemoSession {
            fixtures: self.fixtures.clone(),
            redactor: self.redactor.clone(),
            limits: self.limits.clone(),
            slot: TurnSlot::new(),
            meter: UsageMeter::new(),
        };
        Box::pin(async move { Ok(Box::new(session) as Box<dyn Session>) })
    }
}

struct DemoSession {
    fixtures: Arc<Vec<Fixture>>,
    redactor: Arc<dyn Redactor>,
    limits: Limits,
    slot: TurnSlot,
    meter: UsageMeter,
}

impl Session for DemoSession {
    fn send(&self, message: UserMessage) -> BoxFuture<'_, Result<Turn, ProviderError>> {
        Box::pin(async move {
            let (permit, cancel) = self.slot.begin()?;
            let actions = bind_task(select(&self.fixtures, &message.text).compile(), &message.text);
            let (tx, rx) = mpsc::channel(TURN_CHANNEL_CAPACITY);
            let mut out = Emitter::new(
                tx,
                self.limits.clone(),
                self.redactor.clone(),
                self.meter.clone(),
            );
            let stop_flag = cancel.clone();
            tokio::spawn(async move {
                play(actions, &stop_flag, &mut out).await;
                drop(permit);
            });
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
        Box::pin(async move { self.slot.cancel() })
    }
}

/// Play a script. Cancellation is checked before every action and during
/// every wait, so a cancel is answered within a scheduling tick.
async fn play(actions: Vec<Action>, cancel: &CancelToken, out: &mut Emitter) {
    let mut interrupted = false;
    for action in actions {
        if cancel.is_cancelled() {
            interrupted = true;
            break;
        }
        match action {
            Action::Emit(event) => {
                if out.emit(event).await == Flow::Stop {
                    return;
                }
            }
            Action::Wait(d) => {
                tokio::select! {
                    _ = tokio::time::sleep(d) => {}
                    _ = cancel.cancelled() => {
                        interrupted = true;
                        break;
                    }
                }
            }
        }
    }
    if interrupted {
        out.terminate(Event::Done {
            stop: StopReason::Cancelled,
        })
        .await;
    } else {
        out.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::super::contract::{assert_contract, check_stream, ContractSpec, SecretProbe};
    use super::super::guard::SecretRedactor;
    use super::*;

    const MARKER: &str = "leak-marker-4242";

    async fn run(provider: &DemoProvider, prompt: &str) -> Vec<Event> {
        let session = provider
            .start_session(SessionRequest::default())
            .await
            .unwrap();
        let mut turn = session.send(UserMessage::new(prompt)).await.unwrap();
        let mut events = Vec::new();
        while let Some(e) = turn.next().await {
            events.push(e);
        }
        events
    }

    #[tokio::test]
    async fn the_demo_provider_passes_the_contract() {
        let redactor = Arc::new(SecretRedactor::new());
        redactor.add(MARKER);
        let provider = DemoProvider::builtin().with_redactor(redactor);
        let mut spec = ContractSpec::new("hello");
        spec.slow_prompt = Some("slow".into());
        spec.secret_probe = Some(SecretProbe {
            secret: MARKER.into(),
            prompt: "leak".into(),
        });
        assert_contract(&provider, &spec).await;
    }

    #[tokio::test]
    async fn every_builtin_fixture_is_a_valid_stream_and_is_deterministic() {
        let provider = DemoProvider::builtin();
        for prompt in ["hello", "nested", "tools", "widget", "error", "leak"] {
            let first = run(&provider, prompt).await;
            check_stream(&first).unwrap_or_else(|e| panic!("{prompt}: {e}"));
            assert_eq!(first, run(&provider, prompt).await, "{prompt}");
        }
    }

    #[tokio::test]
    async fn fixtures_cover_the_event_kinds() {
        let provider = DemoProvider::builtin();
        let kinds = |events: &[Event]| -> Vec<String> {
            events
                .iter()
                .map(|e| {
                    serde_json::to_value(e).unwrap()["type"]
                        .as_str()
                        .unwrap()
                        .to_string()
                })
                .collect()
        };
        let nested = kinds(&run(&provider, "nested").await);
        assert!(nested.contains(&"nested_agent_start".to_string()));
        assert!(nested.contains(&"nested_agent_delta".to_string()));
        assert!(nested.contains(&"nested_agent_end".to_string()));
        let tools = run(&provider, "tools").await;
        assert!(tools
            .iter()
            .any(|e| matches!(e, Event::ToolResult { is_error: true, .. })));
        let widget = run(&provider, "widget").await;
        assert_eq!(
            widget
                .iter()
                .filter(|e| matches!(e, Event::Widget { .. }))
                .count(),
            2
        );
        let error = run(&provider, "error").await;
        assert!(matches!(
            error.last(),
            Some(Event::Error {
                code: ErrorCode::Provider,
                retryable: true,
                ..
            })
        ));
        assert!(matches!(
            run(&provider, "something else").await.last(),
            Some(Event::Done {
                stop: StopReason::EndTurn
            })
        ));
    }

    #[tokio::test]
    async fn the_slow_stream_is_cancelled_quickly() {
        let provider = DemoProvider::builtin();
        let session = provider
            .start_session(SessionRequest::default())
            .await
            .unwrap();
        let mut turn = session.send(UserMessage::new("slow")).await.unwrap();
        assert!(matches!(turn.next().await, Some(Event::Delta { .. })));
        let started = std::time::Instant::now();
        turn.cancel();
        let mut last = None;
        while let Some(e) = turn.next().await {
            last = Some(e);
        }
        assert_eq!(
            last,
            Some(Event::Done {
                stop: StopReason::Cancelled
            })
        );
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn invalid_fixture_sets_are_refused() {
        let broken_order = r#"[{"name":"default","steps":[
            {"step":"raw","event":{"type":"tool_result","id":"x","content":"","is_error":false}}]}]"#;
        assert!(DemoProvider::from_json(broken_order).is_err());
        assert!(DemoProvider::from_json(r#"[{"name":"other","steps":[]}]"#)
            .err()
            .unwrap()
            .contains("default"));
        assert!(DemoProvider::from_json(
            r#"[{"name":"default","steps":[]},{"name":"default","steps":[]}]"#
        )
        .is_err());
        assert!(
            DemoProvider::from_json(r#"[{"name":"default","steps":[{"step":"nope"}]}]"#).is_err()
        );
    }

    #[tokio::test]
    async fn custom_fixtures_and_trigger_selection() {
        let provider = DemoProvider::from_json(
            r#"[{"name":"default","steps":[{"step":"text","chunks":["d"]}]},
                {"name":"b","trigger":"Bravo","steps":[{"step":"text","chunks":["b"]}]}]"#,
        )
        .unwrap()
        .with_name("scripted");
        assert_eq!(provider.name(), "scripted");
        assert_eq!(provider.select("say BRAVO now").name, "b");
        assert_eq!(provider.select("nothing").name, "default");
        let events = run(&provider, "bravo").await;
        assert_eq!(events[0], Event::Delta { text: "b".into() });
    }
}
