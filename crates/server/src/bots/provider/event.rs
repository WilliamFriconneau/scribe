// SPDX-License-Identifier: AGPL-3.0-only
//! Normalized event model shared by every provider.
//!
//! A turn of a conversation is a stream of [`Event`]s. The stream always ends
//! with exactly one terminal event ([`Event::Done`] or [`Event::Error`]).
//! Events are serialized as JSON objects with a `type` tag; on the wire and in
//! the session journal they are wrapped in an [`Envelope`] that carries the
//! protocol version.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

/// Version of the event model. Bumped on any incompatible change.
pub const EVENT_VERSION: u32 = 1;

/// Why a turn ended normally.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// The model finished its answer.
    EndTurn,
    /// The caller cancelled the turn.
    Cancelled,
    /// A limit (tokens, size, count) stopped the turn.
    Limit,
}

/// Machine readable class of an [`Event::Error`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The provider reported a failure of its own.
    Provider,
    /// The provider process ended or could not be started.
    Unavailable,
    /// A timeout elapsed.
    Timeout,
    /// The provider broke the protocol (bad line, unknown event, bad order).
    Protocol,
    /// A size or count bound was exceeded.
    Limit,
}

/// Token counters reported by a provider. Counters are per event (a delta, not
/// a running total); [`UsageReport`] holds the running total.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
}

/// Running total of the usage of a session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageReport {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_input_tokens: u64,
    /// Completed turns (a turn counts when its terminal event was delivered).
    pub turns: u64,
}

impl UsageReport {
    /// Add the counters of one usage event.
    pub fn add(&mut self, usage: &Usage) {
        self.input_tokens = self.input_tokens.saturating_add(usage.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(usage.output_tokens);
        self.cached_input_tokens = self
            .cached_input_tokens
            .saturating_add(usage.cached_input_tokens.unwrap_or(0));
    }
}

/// One normalized event of a turn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// A chunk of the assistant text.
    Delta { text: String },
    /// The model asks for a tool to run. `id` is unique within the turn.
    ToolCall {
        id: String,
        name: String,
        #[serde(default)]
        input: Value,
    },
    /// The outcome of the tool call with the same `id`.
    ToolResult {
        id: String,
        #[serde(default)]
        content: String,
        #[serde(default)]
        is_error: bool,
    },
    /// A delegated (nested) agent starts. `id` is unique within the turn.
    NestedAgentStart {
        id: String,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        space: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
    },
    /// A chunk of text produced by a nested agent.
    NestedAgentDelta { id: String, text: String },
    /// A nested agent ends.
    NestedAgentEnd { id: String },
    /// A declarative rich message (see the widget catalogue of #241). The
    /// provider only names a `kind` and its `props`; the server validates them
    /// and the client renders them from a fixed catalogue.
    Widget {
        id: String,
        kind: String,
        #[serde(default)]
        props: Value,
        /// Unix seconds after which the controls are disabled.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expires: Option<i64>,
    },
    /// Token usage of the turn so far (an increment).
    Usage(Usage),
    /// Terminal: the turn ended.
    Done { stop: StopReason },
    /// Terminal: the turn failed.
    Error {
        code: ErrorCode,
        message: String,
        #[serde(default)]
        retryable: bool,
    },
}

impl Event {
    /// Whether the event ends the turn.
    pub fn is_terminal(&self) -> bool {
        matches!(self, Event::Done { .. } | Event::Error { .. })
    }

    /// Build a terminal error event.
    pub fn error(code: ErrorCode, message: impl Into<String>, retryable: bool) -> Event {
        Event::Error {
            code,
            message: message.into(),
            retryable,
        }
    }
}

/// An event with the version of the model it was written under. This is the
/// shape used on the plugin wire and in the persisted session journal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub v: u32,
    #[serde(flatten)]
    pub event: Event,
}

/// Why an envelope could not be read.
#[derive(Debug, thiserror::Error)]
pub enum EnvelopeError {
    #[error("malformed event: {0}")]
    Malformed(String),
    #[error("unsupported event version {0} (supported: {EVENT_VERSION})")]
    Version(u32),
}

impl Envelope {
    pub fn new(event: Event) -> Self {
        Envelope {
            v: EVENT_VERSION,
            event,
        }
    }

    /// Parse one JSON value, refusing versions this build does not know.
    pub fn from_value(value: Value) -> Result<Event, EnvelopeError> {
        let v = value
            .get("v")
            .and_then(Value::as_u64)
            .ok_or_else(|| EnvelopeError::Malformed("missing version".into()))?;
        if v != u64::from(EVENT_VERSION) {
            return Err(EnvelopeError::Version(u32::try_from(v).unwrap_or(u32::MAX)));
        }
        serde_json::from_value::<Envelope>(value)
            .map(|e| e.event)
            .map_err(|e| EnvelopeError::Malformed(e.to_string()))
    }

    /// Serialize the event as one JSON line without the trailing newline.
    pub fn to_line(event: &Event) -> String {
        serde_json::to_string(&Envelope::new(event.clone())).unwrap_or_default()
    }
}

/// Bounds applied to every event before it leaves the provider layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Longest text carried by one delta; longer text is split, not dropped.
    pub max_text_bytes: usize,
    /// Largest serialized size of any one event.
    pub max_event_bytes: usize,
    /// Most events in one turn.
    pub max_events_per_turn: usize,
    /// Most serialized bytes in one turn.
    pub max_turn_bytes: usize,
    /// Wall clock budget of one turn.
    pub max_turn_duration: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_text_bytes: 16 * 1024,
            max_event_bytes: 64 * 1024,
            max_events_per_turn: 10_000,
            max_turn_bytes: 4 * 1024 * 1024,
            max_turn_duration: Duration::from_secs(600),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_variant_round_trips_with_the_version() {
        let events = vec![
            Event::Delta { text: "a".into() },
            Event::ToolCall {
                id: "t1".into(),
                name: "read".into(),
                input: json!({"path": "x"}),
            },
            Event::ToolResult {
                id: "t1".into(),
                content: "ok".into(),
                is_error: false,
            },
            Event::NestedAgentStart {
                id: "n1".into(),
                label: "child".into(),
                space: Some("s".into()),
                provider: None,
            },
            Event::NestedAgentDelta {
                id: "n1".into(),
                text: "x".into(),
            },
            Event::NestedAgentEnd { id: "n1".into() },
            Event::Widget {
                id: "w1".into(),
                kind: "choices".into(),
                props: json!({"prompt": "p", "options": []}),
                expires: Some(10),
            },
            Event::Usage(Usage {
                input_tokens: 1,
                output_tokens: 2,
                cached_input_tokens: None,
            }),
            Event::Done {
                stop: StopReason::EndTurn,
            },
            Event::error(ErrorCode::Timeout, "slow", true),
        ];
        for event in events {
            let line = Envelope::to_line(&event);
            let value: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(value["v"], EVENT_VERSION);
            assert!(value["type"].is_string());
            assert_eq!(Envelope::from_value(value).unwrap(), event);
        }
    }

    #[test]
    fn unknown_version_and_unknown_type_are_refused() {
        let future = json!({"v": 2, "type": "delta", "text": "x"});
        assert!(matches!(
            Envelope::from_value(future),
            Err(EnvelopeError::Version(2))
        ));
        let unknown = json!({"v": 1, "type": "teleport"});
        assert!(matches!(
            Envelope::from_value(unknown),
            Err(EnvelopeError::Malformed(_))
        ));
        let unversioned = json!({"type": "delta", "text": "x"});
        assert!(Envelope::from_value(unversioned).is_err());
    }

    #[test]
    fn extra_fields_are_ignored_for_forward_compatibility() {
        let value = json!({"v": 1, "type": "delta", "text": "x", "session": "s", "extra": 1});
        assert_eq!(
            Envelope::from_value(value).unwrap(),
            Event::Delta { text: "x".into() }
        );
    }
}
