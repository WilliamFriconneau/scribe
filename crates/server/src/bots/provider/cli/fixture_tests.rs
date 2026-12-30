// SPDX-License-Identifier: AGPL-3.0-only
//! Recorded transcripts replayed against the parsers (#256).
//!
//! `fixtures/PROVENANCE.txt` says which files were recorded and which were
//! written from the documentation. A changed output format must fail one of
//! the named tests below instead of corrupting a conversation.

use super::dialect::{Dialect, Parsed, StartInfo, Startup, StreamParser};
use super::{ClaudeDialect, PiDialect};
use crate::bots::provider::{ErrorCode, Event, StopReason, Usage};
use serde_json::json;

const PI_STATE: &str = include_str!("fixtures/pi-1.10.0-get_state.jsonl");
const PI_TEXT: &str = include_str!("fixtures/pi-1.10.0-text.jsonl");
const PI_TOOLS: &str = include_str!("fixtures/pi-1.10.0-tools.jsonl");
const PI_AUTH: &str = include_str!("fixtures/pi-1.10.0-auth-error.jsonl");
const PI_ABORT: &str = include_str!("fixtures/pi-1.10.0-aborted.jsonl");
const PI_REFUSED: &str = include_str!("fixtures/pi-1.10.0-prompt-refused.jsonl");
const PI_CHANGED: &str = include_str!("fixtures/pi-1.10.0-format-change.jsonl");
const CL_TEXT: &str = include_str!("fixtures/claude-2.1.322-text.jsonl");
const CL_TOOLS: &str = include_str!("fixtures/claude-2.1.322-tools.jsonl");
const CL_SECOND: &str = include_str!("fixtures/claude-2.1.322-second-turn.jsonl");
const CL_AUTH: &str = include_str!("fixtures/claude-2.1.322-auth-error.jsonl");
const CL_BUDGET: &str = include_str!("fixtures/claude-2.1.322-budget.jsonl");
const CL_INTERRUPTED: &str = include_str!("fixtures/claude-2.1.322-interrupted.jsonl");
const CL_CHANGED: &str = include_str!("fixtures/claude-2.1.322-format-change.jsonl");

fn replay(parser: &mut dyn StreamParser, transcript: &str) -> Result<Vec<Parsed>, String> {
    let mut all = Vec::new();
    for line in transcript.lines().filter(|l| !l.trim().is_empty()) {
        all.extend(parser.feed(line.as_bytes())?);
    }
    Ok(all)
}

fn events(items: &[Parsed]) -> Vec<Event> {
    items
        .iter()
        .filter_map(|p| match p {
            Parsed::Event(e) => Some(e.clone()),
            Parsed::Cost(_) | Parsed::Write(_) => None,
        })
        .collect()
}

fn cost(items: &[Parsed]) -> f64 {
    items
        .iter()
        .filter_map(|p| match p {
            Parsed::Cost(c) => Some(*c),
            _ => None,
        })
        .sum()
}

fn end_turn() -> Event {
    Event::Done {
        stop: StopReason::EndTurn,
    }
}

#[test]
fn pi_start_up_reads_the_model_the_agent_resolved() {
    let mut parser = PiDialect.parser();
    assert_eq!(
        parser.startup(br#"{"type":"extension_ui_request","id":"n","method":"notify"}"#),
        Startup::Pending
    );
    assert_eq!(
        parser.startup(PI_STATE.trim().as_bytes()),
        Startup::Ready(StartInfo {
            model: Some("opencode-go/deepseek-v4.1-flash".into())
        })
    );
    assert!(matches!(
        parser.startup(br#"{"type":"response","command":"get_state","success":false,"error":"boom"}"#),
        Startup::Failed(m) if m.contains("boom")
    ));
    assert!(matches!(parser.startup(b"garbage"), Startup::Failed(_)));
}

#[test]
fn pi_text_turn() {
    let items = replay(PiDialect.parser().as_mut(), PI_TEXT).unwrap();
    assert_eq!(
        events(&items),
        vec![
            Event::Delta { text: "Hello".into() },
            Event::Delta { text: " there.".into() },
            Event::Usage(Usage {
                input_tokens: 120,
                output_tokens: 9,
                cached_input_tokens: Some(100)
            }),
            end_turn(),
        ]
    );
    assert!((cost(&items) - 0.0000237).abs() < 1e-9);
}

#[test]
fn pi_tool_turn_maps_calls_results_widgets_and_reserved_names() {
    let items = replay(PiDialect.parser().as_mut(), PI_TOOLS).unwrap();
    let all = events(&items);
    assert_eq!(all[0], Event::Delta { text: "Let me look.".into() });
    assert_eq!(
        all[2],
        Event::ToolCall {
            id: "call_1".into(),
            name: "read".into(),
            input: json!({"path": "notes.txt"})
        }
    );
    assert_eq!(
        all[3],
        Event::ToolResult {
            id: "call_1".into(),
            content: "file body".into(),
            is_error: false
        }
    );
    // `ticket_create` would make the server run a ticket operation: renamed.
    assert!(matches!(&all[4], Event::ToolCall { name, .. } if name == "cli_ticket_create"));
    assert!(matches!(&all[5], Event::ToolResult { is_error: true, .. }));
    // The widget tool becomes a widget event, and its result is not shown.
    assert_eq!(
        all[6],
        Event::Widget {
            id: "call_3".into(),
            kind: "choices".into(),
            props: json!({"prompt": "Pick", "options": ["a", "b"]}),
            expires: None
        }
    );
    assert!(!all.iter().any(|e| matches!(e, Event::ToolResult { id, .. } if id == "call_3")));
    assert_eq!(all.last(), Some(&end_turn()));
    assert_eq!(all.iter().filter(|e| e.is_terminal()).count(), 1);
    assert!((cost(&items) - 0.003).abs() < 1e-9);
}

#[test]
fn pi_authentication_failure_is_named() {
    let items = replay(PiDialect.parser().as_mut(), PI_AUTH).unwrap();
    let last = events(&items).pop().unwrap();
    let Event::Error { code, message, retryable } = last else {
        panic!("an error event");
    };
    assert_eq!(code, ErrorCode::Provider);
    assert!(message.starts_with("unauthenticated:"), "{message}");
    assert!(!retryable);
}

#[test]
fn pi_abort_and_refused_prompt() {
    let items = replay(PiDialect.parser().as_mut(), PI_ABORT).unwrap();
    assert_eq!(
        events(&items),
        vec![Event::Done { stop: StopReason::Cancelled }]
    );
    let items = replay(PiDialect.parser().as_mut(), PI_REFUSED).unwrap();
    assert!(matches!(
        events(&items).as_slice(),
        [Event::Error { code: ErrorCode::Provider, message, .. }] if message.contains("Model not found")
    ));
}

#[test]
fn pi_format_change_fails_loudly() {
    let error = replay(PiDialect.parser().as_mut(), PI_CHANGED).unwrap_err();
    assert!(error.contains("text_delta") && error.contains("delta"), "{error}");
    assert!(replay(PiDialect.parser().as_mut(), "not json").is_err());
}

#[test]
fn claude_text_turn_takes_text_from_deltas_only_once() {
    let items = replay(ClaudeDialect.parser().as_mut(), CL_TEXT).unwrap();
    assert_eq!(
        events(&items),
        vec![
            Event::Delta { text: "Hello".into() },
            Event::Delta { text: " there.".into() },
            Event::Usage(Usage {
                input_tokens: 3,
                output_tokens: 9,
                cached_input_tokens: Some(100)
            }),
            end_turn(),
        ]
    );
    assert!((cost(&items) - 0.0123).abs() < 1e-9);
}

#[test]
fn claude_tool_turn() {
    let items = replay(ClaudeDialect.parser().as_mut(), CL_TOOLS).unwrap();
    let all = events(&items);
    assert_eq!(all[0], Event::Delta { text: "Reading.".into() });
    assert_eq!(
        all[1],
        Event::ToolCall {
            id: "toolu_1".into(),
            name: "Read".into(),
            input: json!({"file_path": "notes.txt"})
        }
    );
    assert_eq!(
        all[2],
        Event::ToolResult {
            id: "toolu_1".into(),
            content: "file body".into(),
            is_error: false
        }
    );
    assert!(matches!(&all[3], Event::ToolCall { name, .. } if name == "mcp__scribe__ticket_create"));
    assert_eq!(
        all[4],
        Event::ToolResult {
            id: "toolu_2".into(),
            content: "denied".into(),
            is_error: true
        }
    );
    assert!(matches!(&all[5], Event::Widget { kind, .. } if kind == "choices"));
    // The text of a message that was not streamed comes from the message.
    assert_eq!(all[6], Event::Delta { text: "Finished.".into() });
    // The subagent's message is not forwarded and its usage is not counted.
    assert!(!all.iter().any(|e| matches!(e, Event::Delta { text } if text.contains("subagent"))));
    assert!(all.contains(&Event::Usage(Usage {
        input_tokens: 130,
        output_tokens: 34,
        cached_input_tokens: None
    })));
    assert_eq!(all.last(), Some(&end_turn()));
}

#[test]
fn claude_cost_is_cumulative_and_reported_as_steps() {
    let mut parser = ClaudeDialect.parser();
    let first = replay(parser.as_mut(), CL_TEXT).unwrap();
    let second = replay(parser.as_mut(), CL_SECOND).unwrap();
    assert!((cost(&first) - 0.0123).abs() < 1e-9);
    assert!((cost(&second) - (0.03 - 0.0123)).abs() < 1e-9);
    assert_eq!(events(&second)[0], Event::Delta { text: "Again.".into() });
}

#[test]
fn claude_failures_are_named() {
    let items = replay(ClaudeDialect.parser().as_mut(), CL_AUTH).unwrap();
    let Some(Event::Error { message, retryable, .. }) = events(&items).pop() else {
        panic!("an error event");
    };
    assert!(message.starts_with("unauthenticated:"), "{message}");
    assert!(!retryable);

    let items = replay(ClaudeDialect.parser().as_mut(), CL_BUDGET).unwrap();
    assert!(matches!(
        events(&items).as_slice(),
        [Event::Error { code: ErrorCode::Limit, message, .. }] if message.starts_with("over_budget:")
    ));

    // After an interrupt the result is an error; the runner discards it.
    let items = replay(ClaudeDialect.parser().as_mut(), CL_INTERRUPTED).unwrap();
    assert!(events(&items).last().unwrap().is_terminal());
}

#[test]
fn claude_format_change_fails_loudly() {
    let error = replay(ClaudeDialect.parser().as_mut(), CL_CHANGED).unwrap_err();
    assert!(error.contains("subtype"), "{error}");
}

#[test]
fn every_turn_has_exactly_one_terminal_event() {
    for (dialect, name, transcript) in [
        (&PiDialect as &dyn Dialect, "pi text", PI_TEXT),
        (&PiDialect, "pi tools", PI_TOOLS),
        (&PiDialect, "pi auth", PI_AUTH),
        (&ClaudeDialect, "claude text", CL_TEXT),
        (&ClaudeDialect, "claude tools", CL_TOOLS),
        (&ClaudeDialect, "claude auth", CL_AUTH),
    ] {
        let items = replay(dialect.parser().as_mut(), transcript).unwrap();
        let terminals = events(&items).iter().filter(|e| e.is_terminal()).count();
        assert_eq!(terminals, 1, "{name}");
    }
}
