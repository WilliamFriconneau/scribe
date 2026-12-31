// SPDX-License-Identifier: AGPL-3.0-only
//! One turn of the bot of a folder from the command line (`scribe bots ask`): the engine of the
//! chat, on the live data, with no server request and no sign-in. It is how an operator checks
//! that the bots of an instance reach their memory.

use std::sync::Arc;

use serde_json::{json, Value};

use super::chat::ChatHub;
use super::engine::Engine;
use super::provider::CancelToken;
use super::provider_config::{ProvidersConfig, ProvidersRuntime};
use crate::App;

/// Sends `text` to the bot of `space` and returns what happened: the answer, the tools called
/// (with `error` set when a call failed), the errors and how the turn stopped. The message and
/// the answer are stored in the chat of the folder, like any other.
pub async fn ask(app: App, config: ProvidersConfig, general: &str, account: &str, space: &str, text: &str) -> Result<Value, String> {
    let hub = Arc::new(ChatHub::demo().with_general(general));
    let channel = hub.channel(account, space);
    let engine = Engine::new(hub, app, channel.clone(), account, CancelToken::new()).map_err(|unavailable| unavailable.0)?;
    let mut engine = engine.with_providers(Arc::new(ProvidersRuntime::new(config)));
    if !engine.tree().contains(space) {
        return Err(format!("unknown folder `{space}`"));
    }
    let mut live = channel.attach(None);
    let turn = engine.message(space, text, &[]);
    tokio::pin!(turn);
    let mut frames: Vec<Value> = Vec::new();
    let mut running = true;
    while running {
        tokio::select! {
            () = &mut turn => running = false,
            frame = live.rx.recv() => {
                if let Ok(frame) = frame {
                    frames.extend(serde_json::from_str(&frame.text).ok());
                }
            }
        }
    }
    while let Ok(frame) = live.rx.try_recv() {
        frames.extend(serde_json::from_str(&frame.text).ok());
    }
    Ok(summary(&frames))
}

fn summary(frames: &[Value]) -> Value {
    let kind = |frame: &Value| frame["type"].as_str().unwrap_or("").to_string();
    let answer: String = frames.iter().filter(|f| kind(f) == "delta").filter_map(|f| f["text"].as_str()).collect();
    let tools: Vec<Value> = frames
        .iter()
        .filter(|f| kind(f) == "tool_call")
        .map(|call| {
            let failed = frames.iter().any(|f| kind(f) == "tool_result" && f["id"] == call["id"] && f["is_error"] == json!(true));
            json!({ "name": call["name"], "error": failed })
        })
        .collect();
    let errors: Vec<&Value> = frames.iter().filter(|f| kind(f) == "error").collect();
    let stop = frames.iter().rev().find(|f| kind(f) == "done").map(|f| f["stop"].clone()).unwrap_or(Value::Null);
    json!({ "answer": answer, "tools": tools, "errors": errors, "stop": stop })
}
