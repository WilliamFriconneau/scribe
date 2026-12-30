// SPDX-License-Identifier: AGPL-3.0-only
//! Chat WebSocket of a space (#222): `GET /api/bots/v1/spaces/{id}/chat`.
//!
//! The guard of [`super::web`] has already run when a handler here is called:
//! credential, origin and CSRF are checked, and a failure was answered with an
//! ordinary HTTP status before any upgrade. This module then checks that the
//! space belongs to the account and that the client speaks `scribe.v1`.
//!
//! Each `(account, space)` has one [`Channel`]: a turn runs as a task of the
//! server, not of the socket, and its frames are numbered (`seq`), kept in a
//! bounded buffer and broadcast. A client that reconnects with `?after=<seq>`
//! gets the frames it missed; when the buffer no longer reaches back far
//! enough, or the server restarted, it gets `{"type":"resync"}` and should
//! reload the stored messages. One turn runs at a time per space.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::Extension;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::broadcast;

use super::auth::Identity;
use super::engine::Engine;
use super::provider::{CancelToken, Provider, ProviderError, ProviderRegistry};
use super::web::{error, BotsState};

/// Longest message of a person, in characters.
pub const MAX_TEXT_CHARS: usize = 4000;
/// Frames kept per space for a client that reconnects.
pub const BUFFER_FRAMES: usize = 2000;
/// Frames a slow client may lag behind before it is disconnected (and resumes).
const BROADCAST_CAPACITY: usize = 512;
/// Largest frame a client may send, in bytes.
const MAX_CLIENT_FRAME: usize = 32 * 1024;
const SUBPROTOCOL: &str = "scribe.v1";

#[derive(Clone)]
pub struct Frame {
    pub seq: u64,
    pub text: Arc<str>,
}

struct ChannelState {
    seq: u64,
    buffer: VecDeque<Frame>,
    running: Option<CancelToken>,
}

/// The frames and the running turn of one space.
pub struct Channel {
    state: Mutex<ChannelState>,
    tx: broadcast::Sender<Frame>,
}

/// What a client that attaches gets.
pub struct Attach {
    pub rx: broadcast::Receiver<Frame>,
    pub backlog: Vec<Frame>,
    pub resync: bool,
}

impl Channel {
    pub(super) fn new() -> Self {
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        Channel { state: Mutex::new(ChannelState { seq: 0, buffer: VecDeque::new(), running: None }), tx }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ChannelState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Number a frame, keep it and send it to every attached client. Returns its number.
    pub fn publish(&self, mut value: Value) -> u64 {
        let mut state = self.lock();
        state.seq += 1;
        let seq = state.seq;
        value["seq"] = json!(seq);
        let frame = Frame { seq, text: Arc::from(value.to_string()) };
        state.buffer.push_back(frame.clone());
        while state.buffer.len() > BUFFER_FRAMES {
            state.buffer.pop_front();
        }
        let _ = self.tx.send(frame);
        seq
    }

    /// Subscribe and collect what was missed after `after`, atomically: a frame is
    /// either in the backlog or arrives on the receiver, never both and never neither.
    pub fn attach(&self, after: Option<u64>) -> Attach {
        let state = self.lock();
        let rx = self.tx.subscribe();
        let Some(after) = after else {
            return Attach { rx, backlog: Vec::new(), resync: false };
        };
        let first = state.buffer.front().map(|f| f.seq).unwrap_or(state.seq + 1);
        // The client is ahead of this server (it restarted), or the buffer lost frames it needs.
        let resync = after > state.seq || (after < state.seq && after + 1 < first);
        let backlog = if resync { Vec::new() } else { state.buffer.iter().filter(|f| f.seq > after).cloned().collect() };
        Attach { rx, backlog, resync }
    }

    /// Claim the single turn slot. The token cancels that turn.
    pub fn begin_turn(&self) -> Option<CancelToken> {
        let mut state = self.lock();
        if state.running.is_some() {
            return None;
        }
        let token = CancelToken::new();
        state.running = Some(token.clone());
        Some(token)
    }

    pub fn end_turn(&self) {
        self.lock().running = None;
    }

    pub fn cancel(&self) {
        if let Some(token) = self.lock().running.as_ref() {
            token.cancel();
        }
    }

    pub fn last_seq(&self) -> u64 {
        self.lock().seq
    }
}

/// Releases the turn slot when the task of a turn ends, however it ends.
struct TurnSlotGuard(Arc<Channel>);

impl Drop for TurnSlotGuard {
    fn drop(&mut self) {
        self.0.end_turn();
    }
}

/// Channels and providers of the chat.
pub struct ChatHub {
    registry: ProviderRegistry,
    channels: Mutex<HashMap<(String, String), Arc<Channel>>>,
    swept: Mutex<HashSet<String>>,
    general_space: String,
    dispatcher_space: String,
}

impl ChatHub {
    /// Name of the general folder, whose laws and truths every bot receives.
    pub fn with_general(mut self, name: &str) -> Self {
        self.general_space = name.to_string();
        self
    }

    pub fn general_space(&self) -> &str {
        &self.general_space
    }

    /// Folder of the Veilleur, the dispatcher bot: the general folder unless another is named.
    pub fn with_dispatcher(mut self, name: &str) -> Self {
        self.dispatcher_space = name.trim().to_string();
        self
    }

    pub fn dispatcher_space(&self) -> &str {
        if self.dispatcher_space.is_empty() {
            &self.general_space
        } else {
            &self.dispatcher_space
        }
    }

    /// A hub with the demo provider as the only (and default) provider.
    pub fn demo() -> Self {
        Self::with_provider(super::demo_script::shared_provider())
    }

    /// A hub whose default provider, named `demo`, is the given one.
    pub fn with_provider(provider: Arc<dyn Provider>) -> Self {
        let mut registry = ProviderRegistry::new();
        registry.register(provider).expect("one provider");
        registry.set_default("demo").expect("registered above");
        ChatHub { registry, channels: Mutex::new(HashMap::new()), swept: Mutex::new(HashSet::new()), general_space: String::new(), dispatcher_space: String::new() }
    }

    pub fn provider(&self, name: &str) -> Result<Arc<dyn Provider>, ProviderError> {
        self.registry.resolve(Some(name))
    }

    pub fn channel(&self, account: &str, space: &str) -> Arc<Channel> {
        let mut channels = self.channels.lock().unwrap_or_else(|e| e.into_inner());
        channels.entry((account.to_string(), space.to_string())).or_insert_with(|| Arc::new(Channel::new())).clone()
    }

    /// Runs that a previous process left `running` can never finish: close them, once per account.
    pub(super) fn sweep(&self, app: &crate::App, account: &str) {
        let first = self.swept.lock().unwrap_or_else(|e| e.into_inner()).insert(account.to_string());
        if first {
            if let Some(store) = app.memory(account) {
                let _ = store.bot_runs_fail_stale(account, arcula_core::now());
            }
        }
    }
}

#[derive(Deserialize)]
pub struct ChatQuery {
    after: Option<String>,
}

/// `GET /api/bots/v1/spaces/{id}/chat`
pub async fn chat(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(space): Path<String>,
    Query(query): Query<ChatQuery>,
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
    // The space must be one of the account: another account's space does not exist here.
    let account = identity.account.clone();
    let Some(store) = state.app.memory(&account) else { return super::api::unavailable() };
    let Ok(memory) = store.state() else { return super::api::unavailable() };
    if !super::api::visible(&memory, &account).contains_key(&space) {
        return super::api::no_space();
    }
    if store.bot(&account, &space).ok().flatten().is_some_and(|bot| bot.retired_at.is_some()) {
        return super::api::no_space();
    }
    drop(store);
    let hub = state.chat.clone();
    hub.sweep(&state.app, &account);
    upgrade
        .protocols([SUBPROTOCOL])
        .max_message_size(MAX_CLIENT_FRAME)
        .max_frame_size(MAX_CLIENT_FRAME)
        .on_upgrade(move |socket| serve(socket, state, account, space, after))
}

async fn send(socket: &mut WebSocket, text: String) -> bool {
    socket.send(Message::Text(text.into())).await.is_ok()
}

async fn serve(mut socket: WebSocket, state: BotsState, account: String, space: String, after: Option<u64>) {
    let hub = state.chat.clone();
    let channel = hub.channel(&account, &space);
    let Attach { mut rx, backlog, resync } = channel.attach(after);
    if resync && !send(&mut socket, json!({ "type": "resync", "seq": channel.last_seq() }).to_string()).await {
        return;
    }
    let mut last = after.unwrap_or(0);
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
                    // Too slow: let it come back and resume from what it has.
                    let _ = socket
                        .send(Message::Close(Some(CloseFrame { code: 1013, reason: "slow consumer".into() })))
                        .await;
                    return;
                }
                Err(broadcast::error::RecvError::Closed) => return,
            },
            message = socket.recv() => match message {
                Some(Ok(Message::Text(text))) => {
                    if !client_frame(&mut socket, &state, &channel, &account, &space, text.as_str()).await {
                        return;
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                Some(Ok(Message::Binary(_))) => {
                    if !reject(&mut socket, "invalid", "Frames are JSON text.").await {
                        return;
                    }
                }
                Some(Ok(_)) => {}
            },
        }
    }
}

/// An error that concerns one client only, closed with `done` so the composer is released.
async fn reject(socket: &mut WebSocket, code: &str, message: &str) -> bool {
    send(socket, json!({ "type": "error", "code": code, "message": message }).to_string()).await
        && send(socket, json!({ "type": "done", "stop": "error" }).to_string()).await
}

/// Handle one frame of the client. Returns false when the socket is gone.
async fn client_frame(
    socket: &mut WebSocket,
    state: &BotsState,
    channel: &Arc<Channel>,
    account: &str,
    space: &str,
    raw: &str,
) -> bool {
    let Ok(frame) = serde_json::from_str::<Value>(raw) else {
        return reject(socket, "invalid", "The frame is not JSON.").await;
    };
    match frame.get("type").and_then(Value::as_str) {
        Some("cancel") => {
            channel.cancel();
            true
        }
        Some("message") => {
            let text = frame.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
            let length = text.chars().count();
            if length == 0 || length > MAX_TEXT_CHARS {
                return reject(socket, "invalid", &format!("A message has 1 to {MAX_TEXT_CHARS} characters.")).await;
            }
            let Some(cancel) = channel.begin_turn() else {
                return reject(socket, "busy", "A reply is still in progress.").await;
            };
            spawn_turn(state, channel, account, space, cancel, Job::Message(text));
            true
        }
        Some("widget_action") => {
            let widget = frame.get("widget").and_then(Value::as_str).unwrap_or("");
            let action = frame.get("action").and_then(Value::as_str).unwrap_or("");
            if widget.is_empty() || widget.len() > 200 || action.is_empty() || action.len() > 40 {
                return reject(socket, "invalid", "A widget action names a widget and an action.").await;
            }
            let values = frame.get("values").cloned().unwrap_or(Value::Null);
            let Some(cancel) = channel.begin_turn() else {
                let echo = json!({ "type": "widget_action", "widget": widget, "action": action, "ok": false,
                                   "error": "A reply is still in progress." });
                return send(socket, echo.to_string()).await
                    && send(socket, json!({ "type": "done", "stop": "error" }).to_string()).await;
            };
            spawn_turn(state, channel, account, space, cancel, Job::Action { widget: widget.into(), action: action.into(), values });
            true
        }
        // Unknown types are ignored, as the contract says for both directions.
        _ => true,
    }
}

enum Job {
    Message(String),
    Action { widget: String, action: String, values: Value },
}

fn spawn_turn(state: &BotsState, channel: &Arc<Channel>, account: &str, space: &str, cancel: CancelToken, job: Job) {
    let slot = TurnSlotGuard(channel.clone());
    let hub = state.chat.clone();
    let app = state.app.clone();
    let providers = state.providers.clone();
    let channel = channel.clone();
    let account = account.to_string();
    let space = space.to_string();
    tokio::spawn(async move {
        let _slot = slot;
        let engine = Engine::new(hub, app, channel.clone(), &account, cancel);
        let mut engine = match engine {
            Ok(engine) => engine.with_providers(providers),
            Err(unavailable) => {
                channel.publish(json!({ "type": "error", "code": "unavailable", "message": unavailable.0 }));
                channel.publish(json!({ "type": "done", "stop": "error" }));
                return;
            }
        };
        if !engine.tree().contains(&space) {
            channel.publish(json!({ "type": "error", "code": "not_found", "message": "Unknown space." }));
            channel.publish(json!({ "type": "done", "stop": "error" }));
            return;
        }
        match job {
            Job::Message(text) => engine.message(&space, &text).await,
            Job::Action { widget, action, values } => engine.action(&space, &widget, &action, &values).await,
        }
    });
}
