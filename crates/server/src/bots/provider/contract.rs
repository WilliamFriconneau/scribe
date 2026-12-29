// SPDX-License-Identifier: AGPL-3.0-only
//! Contract tests for providers.
//!
//! Any [`Provider`] can run [`check`] (or [`assert_contract`] in a test). The
//! provider is driven only through the trait, so the same suite covers an
//! in-process provider, a plugin process and a test double.
//!
//! The suite cannot invent prompts: the caller says, in a [`ContractSpec`],
//! which prompts make the provider produce a short turn, a long one, and (if it
//! applies) a turn that mentions a secret. What is checked:
//!
//! - the stream of every turn follows the event rules ([`check_stream`]) and
//!   ends with exactly one terminal event, within a deadline;
//! - the usage report equals the usage events that were delivered;
//! - turns run one after the other, a second concurrent turn is refused;
//! - cancelling ends the turn with `done` / `cancelled` quickly and leaves the
//!   session usable;
//! - a secret known to the redaction hook never appears in an event;
//! - the session closes within a deadline.

use super::event::{Envelope, Event, Limits, StopReason};
use super::guard::TurnGuard;
use super::{Provider, ProviderError, Session, SessionRequest, Turn, UserMessage};
use std::sync::Arc;
use std::time::Duration;

/// A secret that the provider's redaction hook knows, and a prompt that makes
/// the provider try to emit it.
#[derive(Clone, Debug)]
pub struct SecretProbe {
    pub secret: String,
    pub prompt: String,
}

/// What the suite needs to know about the provider under test.
#[derive(Clone, Debug)]
pub struct ContractSpec {
    pub request: SessionRequest,
    /// A prompt that gives a short turn ending with `done` / `end_turn`.
    pub quick_prompt: String,
    /// A prompt that gives a turn lasting several seconds, with events spread
    /// over time. Without it, the cancel and concurrency checks are skipped.
    pub slow_prompt: Option<String>,
    pub secret_probe: Option<SecretProbe>,
    /// Deadline for any turn of the suite.
    pub turn_deadline: Duration,
    /// Deadline for a cancel to end the turn.
    pub cancel_deadline: Duration,
}

impl ContractSpec {
    pub fn new(quick_prompt: impl Into<String>) -> Self {
        ContractSpec {
            request: SessionRequest::default(),
            quick_prompt: quick_prompt.into(),
            slow_prompt: None,
            secret_probe: None,
            turn_deadline: Duration::from_secs(20),
            cancel_deadline: Duration::from_secs(5),
        }
    }
}

/// Check the rules of the event model on a finished stream: every event is in
/// bounds and in order, nested agents are balanced, and exactly the last event
/// is terminal.
pub fn check_stream(events: &[Event]) -> Result<(), String> {
    let Some(last) = events.last() else {
        return Err("the stream is empty".into());
    };
    if !last.is_terminal() {
        return Err("the stream does not end with a terminal event".into());
    }
    let mut guard = TurnGuard::new(Limits::default(), Arc::new(super::guard::NoRedaction));
    for (i, event) in events.iter().enumerate() {
        let admitted = guard
            .admit(event.clone())
            .map_err(|v| format!("event {i} ({}): {v}", kind(event)))?;
        if admitted.len() != 1 || admitted[0] != *event {
            return Err(format!(
                "event {i} ({}) needed a repair (a long text, or an agent left open)",
                kind(event)
            ));
        }
        let line = Envelope::to_line(event);
        let back = serde_json::from_str::<serde_json::Value>(&line)
            .map_err(|e| e.to_string())
            .and_then(|v| Envelope::from_value(v).map_err(|e| e.to_string()))?;
        if back != *event {
            return Err(format!(
                "event {i} ({}) does not survive serialization",
                kind(event)
            ));
        }
        if event.is_terminal() != (i + 1 == events.len()) {
            return Err(format!(
                "event {i} ({}): terminal event in the wrong place",
                kind(event)
            ));
        }
    }
    Ok(())
}

fn kind(event: &Event) -> String {
    serde_json::to_value(event)
        .ok()
        .and_then(|v| v["type"].as_str().map(str::to_string))
        .unwrap_or_default()
}

async fn collect(turn: &mut Turn, deadline: Duration) -> Result<Vec<Event>, String> {
    let mut events = Vec::new();
    let run = async {
        while let Some(event) = turn.next().await {
            events.push(event);
        }
    };
    tokio::time::timeout(deadline, run)
        .await
        .map_err(|_| format!("the stream did not end within {deadline:?}"))?;
    Ok(events)
}

async fn run_turn(
    session: &dyn Session,
    prompt: &str,
    deadline: Duration,
) -> Result<Vec<Event>, String> {
    let mut turn = session
        .send(UserMessage::new(prompt))
        .await
        .map_err(|e| format!("send failed: {e}"))?;
    let events = collect(&mut turn, deadline).await?;
    check_stream(&events)?;
    Ok(events)
}

fn usage_of(events: &[Event]) -> (u64, u64) {
    events.iter().fold((0, 0), |(i, o), e| match e {
        Event::Usage(u) => (i + u.input_tokens, o + u.output_tokens),
        _ => (i, o),
    })
}

/// Run the suite. Returns every failed check, not just the first.
pub async fn check(provider: &dyn Provider, spec: &ContractSpec) -> Result<(), Vec<String>> {
    let mut failures = Vec::new();
    let mut fail = |what: &str, why: String| failures.push(format!("{what}: {why}"));

    if provider.name().trim().is_empty() {
        fail("name", "the provider name is empty".into());
    }

    if let Some(probe) = &spec.secret_probe {
        let masked = provider
            .redactor()
            .redact(&format!("before {} after", probe.secret));
        if masked.contains(&probe.secret) {
            fail("redaction hook", "the hook did not mask the secret".into());
        }
    }

    let session = match provider.start_session(spec.request.clone()).await {
        Ok(s) => s,
        Err(e) => {
            fail("start_session", e.to_string());
            return Err(failures);
        }
    };
    let session: Box<dyn Session> = session;

    // Idle cancel is harmless.
    if let Err(e) = session.cancel().await {
        fail("cancel on an idle session", e.to_string());
    }

    // A quick turn.
    let mut input = 0;
    let mut output = 0;
    match run_turn(session.as_ref(), &spec.quick_prompt, spec.turn_deadline).await {
        Ok(events) => {
            if !matches!(
                events.last(),
                Some(Event::Done {
                    stop: StopReason::EndTurn
                })
            ) {
                fail(
                    "quick turn",
                    "the quick prompt did not end with done / end_turn".into(),
                );
            }
            let (i, o) = usage_of(&events);
            input += i;
            output += o;
        }
        Err(e) => fail("quick turn", e),
    }
    let report = session.usage();
    if (report.input_tokens, report.output_tokens, report.turns) != (input, output, 1) {
        fail(
            "usage report",
            format!("{report:?} does not match the {input} / {output} tokens and 1 turn delivered"),
        );
    }

    // A second turn on the same session.
    match run_turn(session.as_ref(), &spec.quick_prompt, spec.turn_deadline).await {
        Ok(events) => {
            let (i, o) = usage_of(&events);
            input += i;
            output += o;
        }
        Err(e) => fail("second turn", e),
    }
    let report = session.usage();
    if (report.input_tokens, report.output_tokens, report.turns) != (input, output, 2) {
        fail("usage report after two turns", format!("{report:?}"));
    }

    // Concurrency and cancellation need a slow turn.
    if let Some(slow) = &spec.slow_prompt {
        match session.send(UserMessage::new(slow.clone())).await {
            Err(e) => fail("slow turn", format!("send failed: {e}")),
            Ok(mut turn) => {
                // Wait for the first event so that the turn is really running.
                let first = tokio::time::timeout(spec.turn_deadline, turn.next()).await;
                let mut events = Vec::new();
                match first {
                    Ok(Some(e)) => events.push(e),
                    _ => fail("slow turn", "no event arrived".into()),
                }
                if !events.is_empty() {
                    match session.send(UserMessage::new("second")).await {
                        Err(ProviderError::Busy) => {}
                        Err(e) => fail("concurrent send", format!("expected Busy, got {e}")),
                        Ok(_) => fail(
                            "concurrent send",
                            "a second concurrent turn was accepted".into(),
                        ),
                    }
                    let started = std::time::Instant::now();
                    if let Err(e) = session.cancel().await {
                        fail("cancel", e.to_string());
                    }
                    match collect(&mut turn, spec.cancel_deadline).await {
                        Ok(rest) => {
                            events.extend(rest);
                            if let Err(e) = check_stream(&events) {
                                fail("cancelled stream", e);
                            } else if !matches!(
                                events.last(),
                                Some(Event::Done {
                                    stop: StopReason::Cancelled
                                })
                            ) {
                                fail(
                                    "cancel",
                                    "the turn did not end with done / cancelled".into(),
                                );
                            }
                        }
                        Err(e) => fail("cancel", format!("{e} (after {:?})", started.elapsed())),
                    }
                }
            }
        }
        // The session still works after a cancel.
        match run_turn(session.as_ref(), &spec.quick_prompt, spec.turn_deadline).await {
            Ok(_) => {}
            Err(e) => fail("turn after cancel", e),
        }
    }

    if let Some(probe) = &spec.secret_probe {
        match run_turn(session.as_ref(), &probe.prompt, spec.turn_deadline).await {
            Ok(events) => {
                let all = serde_json::to_string(&events).unwrap_or_default();
                if all.contains(&probe.secret) {
                    fail("secret probe", "a secret reached an event".into());
                }
            }
            Err(e) => fail("secret probe", e),
        }
    }

    if tokio::time::timeout(spec.turn_deadline, session.close())
        .await
        .is_err()
    {
        fail("close", "the session did not close in time".into());
    }

    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures)
    }
}

/// [`check`] for tests: panics with the list of failed checks.
pub async fn assert_contract(provider: &dyn Provider, spec: &ContractSpec) {
    if let Err(failures) = check(provider, spec).await {
        panic!(
            "provider `{}` breaks the contract:\n- {}",
            provider.name(),
            failures.join("\n- ")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::provider::event::{ErrorCode, Usage};
    use serde_json::json;

    #[test]
    fn check_stream_accepts_a_well_formed_stream() {
        let events = vec![
            Event::Delta { text: "a".into() },
            Event::ToolCall {
                id: "t".into(),
                name: "n".into(),
                input: json!({}),
            },
            Event::ToolResult {
                id: "t".into(),
                content: "r".into(),
                is_error: false,
            },
            Event::Usage(Usage::default()),
            Event::Done {
                stop: StopReason::EndTurn,
            },
        ];
        assert_eq!(check_stream(&events), Ok(()));
    }

    #[test]
    fn check_stream_rejects_broken_streams() {
        assert!(check_stream(&[]).is_err());
        assert!(check_stream(&[Event::Delta { text: "a".into() }]).is_err());
        let two_terminals = [
            Event::error(ErrorCode::Provider, "x", false),
            Event::Done {
                stop: StopReason::EndTurn,
            },
        ];
        assert!(check_stream(&two_terminals).is_err());
        let open_agent = [
            Event::NestedAgentStart {
                id: "a".into(),
                label: "l".into(),
                space: None,
                provider: None,
            },
            Event::Done {
                stop: StopReason::EndTurn,
            },
        ];
        assert!(check_stream(&open_agent).is_err());
        let huge = [
            Event::Delta {
                text: "x".repeat(Limits::default().max_text_bytes + 1),
            },
            Event::Done {
                stop: StopReason::EndTurn,
            },
        ];
        assert!(check_stream(&huge).is_err());
    }
}
