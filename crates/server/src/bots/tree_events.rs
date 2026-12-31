// SPDX-License-Identifier: AGPL-3.0-only
//! Live folder-tree changes: `GET /api/bots/v1/tree/events`.
//!
//! One channel per account, speaking the same `scribe.v1` numbered-frame protocol as
//! the chat WebSocket. A committed folder write publishes one frame with the kind of
//! change only; the client then reads `GET /tree`, which applies its own permissions.
//! A reconnecting client asks for `?after=<seq>`; when the buffer cannot replay what
//! it missed, it receives `{"type":"resync"}` and reloads the tree.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::Extension;
use arcula_core::EventKind;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::broadcast;

use super::auth::Identity;
use super::chat::{Attach, Channel};
use super::web::{error, BotsState};

const SUBPROTOCOL: &str = "scribe.v1";
const MAX_CLIENT_FRAME: usize = 32 * 1024;

/// Broadcast channels keyed by account.
pub struct TreeHub {
    channels: Mutex<HashMap<String, Arc<Channel>>>,
}

impl TreeHub {
    pub fn new() -> Self {
        TreeHub { channels: Mutex::new(HashMap::new()) }
    }

    pub fn channel(&self, account: &str) -> Arc<Channel> {
        let mut channels = self.channels.lock().unwrap_or_else(|e| e.into_inner());
        channels
            .entry(account.to_string())
            .or_insert_with(|| Arc::new(Channel::new()))
            .clone()
    }

    /// One frame per completed folder write, carrying no folder name, label or content.
    pub fn publish(&self, account: &str, kind: EventKind) {
        self.channel(account).publish(json!({ "type": "folders", "change": kind.as_str() }));
    }

    /// One frame when a bot starts, waits, ends or fails; the client reloads `GET tree`.
    pub fn publish_bots(&self, account: &str) {
        self.channel(account).publish(json!({ "type": "bots", "change": "state" }));
    }
}

impl Default for TreeHub {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
pub struct TreeQuery {
    after: Option<String>,
}

/// `GET /api/bots/v1/tree/events`
pub async fn events(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Query(query): Query<TreeQuery>,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let Ok(upgrade) = upgrade else {
        return error(StatusCode::UPGRADE_REQUIRED, "upgrade_required", "This route is a WebSocket.");
    };
    let offered = headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|item| item.trim() == SUBPROTOCOL);
    if !offered {
        return error(StatusCode::BAD_REQUEST, "invalid", "The `scribe.v1` subprotocol is required.");
    }
    let after = match query.after.as_deref() {
        None | Some("") => None,
        Some(text) => match text.parse::<u64>() {
            Ok(value) => Some(value),
            Err(_) => return super::api::bad_field("after", "The event id is not one this server issued."),
        },
    };
    let account = identity.account.clone();
    let Some(store) = state.app.memory(&account) else { return super::api::unavailable() };
    if store.state().is_err() {
        return super::api::unavailable();
    }
    drop(store);
    let channel = state.app.tree_events.channel(&account);
    upgrade
        .protocols([SUBPROTOCOL])
        .max_message_size(MAX_CLIENT_FRAME)
        .max_frame_size(MAX_CLIENT_FRAME)
        .on_upgrade(move |socket| serve(socket, channel, after))
}

async fn send(socket: &mut WebSocket, text: String) -> bool {
    socket.send(Message::Text(text.into())).await.is_ok()
}

async fn serve(mut socket: WebSocket, channel: Arc<Channel>, after: Option<u64>) {
    let Attach { mut rx, backlog, resync, .. } = channel.attach(after);
    if resync && !send(&mut socket, json!({ "type": "resync", "seq": channel.last_seq() }).to_string()).await {
        return;
    }
    // After a resync the next frames start again at the server's current number.
    let mut last = if resync { 0 } else { after.unwrap_or(0) };
    for frame in backlog {
        last = frame.seq;
        if !send(&mut socket, frame.text.to_string()).await {
            return;
        }
    }
    loop {
        tokio::select! {
            frame = rx.recv() => match frame {
                Ok(frame) => {
                    if frame.seq > last {
                        last = frame.seq;
                        if !send(&mut socket, frame.text.to_string()).await {
                            return;
                        }
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let _ = socket
                        .send(Message::Close(Some(CloseFrame { code: 1013, reason: "slow consumer".into() })))
                        .await;
                    return;
                }
                Err(broadcast::error::RecvError::Closed) => return,
            },
            message = socket.recv() => match message {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                Some(Ok(_)) => {}
            },
        }
    }
}
