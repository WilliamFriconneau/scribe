// SPDX-License-Identifier: AGPL-3.0-only
//! Redaction, usage accounting and the per-turn guard.
//!
//! Every provider, in process or plugin, sends its events through a
//! [`TurnGuard`] before they reach the caller. The guard is the one place that
//! enforces the bounds and the ordering rules of the event model, so a provider
//! cannot flood the server or break the stream invariants.

use super::event::{ErrorCode, Event, Limits, StopReason, UsageReport};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

/// Masks secrets in text that is about to leave the provider layer.
///
/// The key vault (a later ticket) will feed the real values. Events must never
/// carry a secret, so the hook is applied to every text field of every event.
pub trait Redactor: Send + Sync {
    fn redact(&self, text: &str) -> String;
}

/// A redactor that changes nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRedaction;

impl Redactor for NoRedaction {
    fn redact(&self, text: &str) -> String {
        text.to_string()
    }
}

/// Replaces every occurrence of a registered secret value by a fixed marker.
///
/// Limits: matching is exact and per text field. A secret that a provider
/// splits across two separate delta events is not caught, so secrets must
/// also stay out of the provider's context in the first place.
#[derive(Debug, Default)]
pub struct SecretRedactor {
    secrets: RwLock<Vec<String>>,
}

/// Marker that replaces a secret.
pub const REDACTED: &str = "[redacted]";

/// Shorter values are refused: masking them would mangle ordinary text.
pub const MIN_SECRET_LEN: usize = 6;

impl SecretRedactor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a value to mask. Returns false when it is too short.
    pub fn add(&self, secret: &str) -> bool {
        if secret.len() < MIN_SECRET_LEN {
            return false;
        }
        let mut secrets = self.secrets.write().unwrap_or_else(|e| e.into_inner());
        if !secrets.iter().any(|s| s == secret) {
            secrets.push(secret.to_string());
            // Longest first so that a secret containing another is fully masked.
            secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
        }
        true
    }
}

impl Redactor for SecretRedactor {
    fn redact(&self, text: &str) -> String {
        let secrets = self.secrets.read().unwrap_or_else(|e| e.into_inner());
        let mut out = text.to_string();
        for secret in secrets.iter() {
            if out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), REDACTED);
            }
        }
        out
    }
}

/// Apply a redactor to every string inside a JSON value (keys are kept).
pub fn redact_value(redactor: &dyn Redactor, value: &mut Value) {
    match value {
        Value::String(s) => *s = redactor.redact(s),
        Value::Array(items) => items.iter_mut().for_each(|v| redact_value(redactor, v)),
        Value::Object(map) => map.values_mut().for_each(|v| redact_value(redactor, v)),
        _ => {}
    }
}

/// Shared running total of the usage of one session.
#[derive(Clone, Debug, Default)]
pub struct UsageMeter {
    total: Arc<Mutex<UsageReport>>,
}

impl UsageMeter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Count a delivered event.
    pub fn observe(&self, event: &Event) {
        let mut total = self.total.lock().unwrap_or_else(|e| e.into_inner());
        match event {
            Event::Usage(usage) => total.add(usage),
            e if e.is_terminal() => total.turns += 1,
            _ => {}
        }
    }

    pub fn report(&self) -> UsageReport {
        *self.total.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A rule of the event model that a provider broke.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Violation {
    #[error("protocol violation: {0}")]
    Protocol(String),
    #[error("limit exceeded: {0}")]
    Limit(String),
    #[error("timeout: {0}")]
    Timeout(String),
}

impl Violation {
    pub fn code(&self) -> ErrorCode {
        match self {
            Violation::Protocol(_) => ErrorCode::Protocol,
            Violation::Limit(_) => ErrorCode::Limit,
            Violation::Timeout(_) => ErrorCode::Timeout,
        }
    }
}

/// Enforces bounds, ordering and redaction on the events of one turn.
pub struct TurnGuard {
    limits: Limits,
    redactor: Arc<dyn Redactor>,
    started: Instant,
    events: usize,
    bytes: usize,
    tool_calls: HashSet<String>,
    tool_results: HashSet<String>,
    agents_seen: HashSet<String>,
    agents_open: Vec<String>,
    widgets: HashSet<String>,
    finished: bool,
}

impl TurnGuard {
    pub fn new(limits: Limits, redactor: Arc<dyn Redactor>) -> Self {
        TurnGuard {
            limits,
            redactor,
            started: Instant::now(),
            events: 0,
            bytes: 0,
            tool_calls: HashSet::new(),
            tool_results: HashSet::new(),
            agents_seen: HashSet::new(),
            agents_open: Vec::new(),
            widgets: HashSet::new(),
            finished: false,
        }
    }

    /// Whether a terminal event was already produced.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Check one event and return the events to deliver: the redacted event,
    /// split when a delta is too long, preceded by synthesized
    /// `nested_agent_end` events when a terminal event closes open agents.
    pub fn admit(&mut self, event: Event) -> Result<Vec<Event>, Violation> {
        if self.finished {
            return Err(Violation::Protocol("event after the terminal event".into()));
        }
        if self.started.elapsed() > self.limits.max_turn_duration {
            return Err(Violation::Timeout("turn duration exceeded".into()));
        }
        let mut event = event;
        self.redact(&mut event);
        self.check_order(&event)?;
        let mut out = Vec::new();
        match event {
            Event::Delta { text } => {
                for chunk in split_text(&text, self.limits.max_text_bytes) {
                    out.push(Event::Delta { text: chunk });
                }
            }
            Event::NestedAgentDelta { id, text } => {
                for chunk in split_text(&text, self.limits.max_text_bytes) {
                    out.push(Event::NestedAgentDelta {
                        id: id.clone(),
                        text: chunk,
                    });
                }
            }
            terminal if terminal.is_terminal() => {
                for id in self.agents_open.drain(..).rev() {
                    out.push(Event::NestedAgentEnd { id });
                }
                self.finished = true;
                out.push(terminal);
            }
            other => out.push(other),
        }
        for e in &out {
            self.account(e)?;
        }
        Ok(out)
    }

    /// Events that end the turn after a violation (open agents are closed,
    /// then one error). Empty when the turn already ended.
    pub fn violation_events(&mut self, violation: &Violation) -> Vec<Event> {
        self.terminate(Event::error(violation.code(), violation.to_string(), false))
    }

    /// Events that end a turn whose stream stopped without a terminal event.
    /// Empty when the turn already ended.
    pub fn close(&mut self) -> Vec<Event> {
        self.terminate(Event::error(
            ErrorCode::Unavailable,
            "the provider ended the stream without a terminal event",
            true,
        ))
    }

    /// End the turn with a given terminal event, closing open agents first.
    pub fn terminate(&mut self, terminal: Event) -> Vec<Event> {
        if self.finished {
            return Vec::new();
        }
        self.finished = true;
        let mut out: Vec<Event> = self
            .agents_open
            .drain(..)
            .rev()
            .map(|id| Event::NestedAgentEnd { id })
            .collect();
        let mut terminal = terminal;
        self.redact(&mut terminal);
        out.push(terminal);
        out
    }

    /// Convenience: terminate as cancelled.
    pub fn cancelled(&mut self) -> Vec<Event> {
        self.terminate(Event::Done {
            stop: StopReason::Cancelled,
        })
    }

    fn redact(&self, event: &mut Event) {
        let r = self.redactor.as_ref();
        match event {
            Event::Delta { text } | Event::NestedAgentDelta { text, .. } => *text = r.redact(text),
            Event::ToolCall { name, input, .. } => {
                *name = r.redact(name);
                redact_value(r, input);
            }
            Event::ToolResult { content, .. } => *content = r.redact(content),
            Event::NestedAgentStart { label, .. } => *label = r.redact(label),
            Event::Widget { props, .. } => redact_value(r, props),
            Event::Error { message, .. } => *message = r.redact(message),
            Event::NestedAgentEnd { .. } | Event::Usage(_) | Event::Done { .. } => {}
        }
    }

    fn check_order(&mut self, event: &Event) -> Result<(), Violation> {
        let bad = |m: &str| Err(Violation::Protocol(m.to_string()));
        match event {
            Event::ToolCall { id, .. } => {
                if id.is_empty() {
                    return bad("tool_call without id");
                }
                if !self.tool_calls.insert(id.clone()) {
                    return bad("duplicate tool_call id");
                }
            }
            Event::ToolResult { id, .. } => {
                if !self.tool_calls.contains(id) {
                    return bad("tool_result for an unknown tool_call");
                }
                if !self.tool_results.insert(id.clone()) {
                    return bad("duplicate tool_result");
                }
            }
            Event::NestedAgentStart { id, .. } => {
                if id.is_empty() {
                    return bad("nested_agent_start without id");
                }
                if !self.agents_seen.insert(id.clone()) {
                    return bad("duplicate nested agent id");
                }
                self.agents_open.push(id.clone());
            }
            Event::NestedAgentDelta { id, .. } => {
                if !self.agents_open.contains(id) {
                    return bad("nested_agent_delta for an agent that is not open");
                }
            }
            Event::NestedAgentEnd { id } => {
                match self.agents_open.iter().position(|open| open == id) {
                    Some(at) => {
                        self.agents_open.remove(at);
                    }
                    None => return bad("nested_agent_end for an agent that is not open"),
                }
            }
            Event::Widget { id, kind, .. } => {
                if id.is_empty() || kind.is_empty() {
                    return bad("widget needs an id and a kind");
                }
                if !self.widgets.insert(id.clone()) {
                    return bad("duplicate widget id");
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn account(&mut self, event: &Event) -> Result<(), Violation> {
        let size = serde_json::to_vec(event).map(|b| b.len()).unwrap_or(0);
        if size > self.limits.max_event_bytes {
            return Err(Violation::Limit(format!(
                "event of {size} bytes exceeds {}",
                self.limits.max_event_bytes
            )));
        }
        self.events += 1;
        self.bytes = self.bytes.saturating_add(size);
        if self.events > self.limits.max_events_per_turn {
            return Err(Violation::Limit("too many events in one turn".into()));
        }
        if self.bytes > self.limits.max_turn_bytes {
            return Err(Violation::Limit("too many bytes in one turn".into()));
        }
        Ok(())
    }
}

/// Split text into pieces of at most `max` bytes on character boundaries.
/// Empty text yields one empty piece so that the event is not lost.
pub fn split_text(text: &str, max: usize) -> Vec<String> {
    let max = max.max(4);
    if text.len() <= max {
        return vec![text.to_string()];
    }
    let mut pieces = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let mut cut = max.min(rest.len());
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        let (head, tail) = rest.split_at(cut);
        pieces.push(head.to_string());
        rest = tail;
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn guard() -> TurnGuard {
        TurnGuard::new(Limits::default(), Arc::new(NoRedaction))
    }

    #[test]
    fn long_deltas_are_split_on_char_boundaries_without_loss() {
        let limits = Limits {
            max_text_bytes: 8,
            ..Limits::default()
        };
        let mut g = TurnGuard::new(limits, Arc::new(NoRedaction));
        let text = "héllo wörld, ça va très bien".to_string();
        let out = g.admit(Event::Delta { text: text.clone() }).unwrap();
        assert!(out.len() > 1);
        let joined: String = out
            .iter()
            .map(|e| match e {
                Event::Delta { text } => text.as_str(),
                _ => "",
            })
            .collect();
        assert_eq!(joined, text);
    }

    #[test]
    fn oversized_event_is_a_limit_violation() {
        let limits = Limits {
            max_event_bytes: 256,
            ..Limits::default()
        };
        let mut g = TurnGuard::new(limits, Arc::new(NoRedaction));
        let props = json!({"blob": "x".repeat(1000)});
        let err = g
            .admit(Event::Widget {
                id: "w".into(),
                kind: "note".into(),
                props,
                expires: None,
            })
            .unwrap_err();
        assert!(matches!(err, Violation::Limit(_)));
    }

    #[test]
    fn turn_budgets_are_enforced() {
        let limits = Limits {
            max_events_per_turn: 2,
            ..Limits::default()
        };
        let mut g = TurnGuard::new(limits, Arc::new(NoRedaction));
        g.admit(Event::Delta { text: "a".into() }).unwrap();
        g.admit(Event::Delta { text: "b".into() }).unwrap();
        assert!(matches!(
            g.admit(Event::Delta { text: "c".into() }),
            Err(Violation::Limit(_))
        ));
    }

    #[test]
    fn ordering_rules() {
        let mut g = guard();
        assert!(g
            .admit(Event::ToolResult {
                id: "x".into(),
                content: String::new(),
                is_error: false
            })
            .is_err());
        assert!(g
            .admit(Event::NestedAgentDelta {
                id: "n".into(),
                text: "t".into()
            })
            .is_err());
        g.admit(Event::ToolCall {
            id: "t".into(),
            name: "n".into(),
            input: json!({}),
        })
        .unwrap();
        assert!(g
            .admit(Event::ToolCall {
                id: "t".into(),
                name: "n".into(),
                input: json!({}),
            })
            .is_err());
    }

    #[test]
    fn terminal_closes_open_agents_and_nothing_follows() {
        let mut g = guard();
        g.admit(Event::NestedAgentStart {
            id: "a".into(),
            label: "l".into(),
            space: None,
            provider: None,
        })
        .unwrap();
        let out = g
            .admit(Event::Done {
                stop: StopReason::EndTurn,
            })
            .unwrap();
        assert!(matches!(out[0], Event::NestedAgentEnd { .. }));
        assert!(out[1].is_terminal());
        assert!(g.admit(Event::Delta { text: "x".into() }).is_err());
        assert!(g.close().is_empty());
    }

    #[test]
    fn missing_terminal_is_synthesized() {
        let mut g = guard();
        let out = g.close();
        assert!(matches!(
            out.last(),
            Some(Event::Error {
                code: ErrorCode::Unavailable,
                ..
            })
        ));
    }

    #[test]
    fn secrets_are_masked_in_every_text_field_and_nested_json() {
        let redactor = Arc::new(SecretRedactor::new());
        assert!(!redactor.add("short"));
        assert!(redactor.add("plain-marker-7391"));
        let mut g = TurnGuard::new(Limits::default(), redactor);
        let out = g
            .admit(Event::ToolCall {
                id: "t".into(),
                name: "run".into(),
                input: json!({"env": ["A=plain-marker-7391"], "n": {"k": "plain-marker-7391"}}),
            })
            .unwrap();
        let line = serde_json::to_string(&out).unwrap();
        assert!(!line.contains("plain-marker-7391"));
        assert!(line.contains(REDACTED));
        let out = g
            .admit(Event::Delta {
                text: "the key is plain-marker-7391".into(),
            })
            .unwrap();
        assert_eq!(
            out,
            vec![Event::Delta {
                text: format!("the key is {REDACTED}")
            }]
        );
    }

    #[test]
    fn usage_meter_counts_increments_and_turns() {
        let meter = UsageMeter::new();
        meter.observe(&Event::Usage(super::super::event::Usage {
            input_tokens: 3,
            output_tokens: 4,
            cached_input_tokens: Some(1),
        }));
        meter.observe(&Event::Done {
            stop: StopReason::EndTurn,
        });
        let r = meter.report();
        assert_eq!(
            (
                r.input_tokens,
                r.output_tokens,
                r.cached_input_tokens,
                r.turns
            ),
            (3, 4, 1, 1)
        );
    }
}
