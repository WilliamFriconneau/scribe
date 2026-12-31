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

use super::attachments::{resolve as resolve_attachments, Attachment, MAX_ATTACHMENTS};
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

struct Running {
    id: u64,
    cancel: CancelToken,
}

#[derive(Clone)]
struct QueuedMessage {
    id: String,
    client_id: Option<String>,
    text: String,
    attachments: Vec<Attachment>,
}

struct ChannelState {
    seq: u64,
    buffer: VecDeque<Frame>,
    running: Option<Running>,
    next_run: u64,
    queue: VecDeque<QueuedMessage>,
}

enum Submit {
    Start { id: u64, cancel: CancelToken, item: QueuedMessage },
    Queued,
}

enum QueueEdit {
    Updated,
    NotFound,
    Invalid(&'static str),
}

fn queued_json(item: &QueuedMessage) -> Value {
    let mut value = json!({
        "id": item.id,
        "text": item.text,
        "attachments": item.attachments.iter().map(Attachment::meta).collect::<Vec<_>>(),
    });
    if let Some(client_id) = &item.client_id {
        value["client_id"] = json!(client_id);
    }
    value
}

fn queue_frame(items: &[QueuedMessage], started: Option<&QueuedMessage>) -> Value {
    let mut value = json!({
        "type": "queue",
        "running": true,
        "items": items.iter().map(queued_json).collect::<Vec<_>>(),
    });
    if let Some(started) = started {
        value["started"] = queued_json(started);
    }
    value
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
    /// The last number published before `rx` was subscribed: all it yields is later.
    pub from: u64,
}

impl Channel {
    pub(crate) fn new() -> Self {
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        Channel { state: Mutex::new(ChannelState { seq: 0, buffer: VecDeque::new(), running: None, next_run: 0, queue: VecDeque::new() }), tx }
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
        let from = state.seq;
        let Some(after) = after else {
            return Attach { rx, backlog: Vec::new(), resync: false, from };
        };
        let first = state.buffer.front().map(|f| f.seq).unwrap_or(state.seq + 1);
        // The client is ahead of this server (it restarted), or the buffer lost frames it needs.
        let resync = after > state.seq || (after < state.seq && after + 1 < first);
        let backlog = if resync { Vec::new() } else { state.buffer.iter().filter(|f| f.seq > after).cloned().collect() };
        Attach { rx, backlog, resync, from }
    }

    /// Claim the single turn slot. The token cancels that turn.
    pub fn begin_turn(&self) -> Option<CancelToken> {
        let mut state = self.lock();
        if state.running.is_some() {
            return None;
        }
        let token = CancelToken::new();
        state.running = Some(Running { id: 0, cancel: token.clone() });
        Some(token)
    }

    pub fn end_turn(&self) {
        self.lock().running = None;
    }

    fn launch(&self, state: &mut ChannelState, item: QueuedMessage) -> Submit {
        state.next_run += 1;
        let id = state.next_run;
        let cancel = CancelToken::new();
        state.running = Some(Running { id, cancel: cancel.clone() });
        Submit::Start { id, cancel, item }
    }

    /// Accept a message: start it if nothing runs and nothing waits, else append it to the queue.
    fn submit_message(&self, item: QueuedMessage) -> Submit {
        let mut state = self.lock();
        if state.running.is_none() && state.queue.is_empty() {
            self.launch(&mut state, item)
        } else {
            state.queue.push_back(item);
            Submit::Queued
        }
    }

    fn queue_items(&self) -> Vec<QueuedMessage> {
        self.lock().queue.iter().cloned().collect()
    }

    fn remove_queued(&self, id: &str) -> Option<Vec<QueuedMessage>> {
        let mut state = self.lock();
        let at = state.queue.iter().position(|item| item.id == id)?;
        state.queue.remove(at);
        Some(state.queue.iter().cloned().collect())
    }

    fn edit_queued(&self, id: &str, text: String) -> QueueEdit {
        let mut state = self.lock();
        let Some(item) = state.queue.iter_mut().find(|item| item.id == id) else {
            return QueueEdit::NotFound;
        };
        if text.chars().count() > MAX_TEXT_CHARS {
            return QueueEdit::Invalid("A message has 1 to 4000 characters.");
        }
        if text.is_empty() && item.attachments.is_empty() {
            return QueueEdit::Invalid("A message has 1 to 4000 characters.");
        }
        item.text = text;
        QueueEdit::Updated
    }

    /// Claim the turn slot for a widget action.
    fn begin_chat_action(&self) -> Option<(u64, CancelToken)> {
        let mut state = self.lock();
        if state.running.is_some() {
            return None;
        }
        let item = QueuedMessage { id: String::new(), client_id: None, text: String::new(), attachments: Vec::new() };
        match self.launch(&mut state, item) {
            Submit::Start { id, cancel, .. } => Some((id, cancel)),
            Submit::Queued => None,
        }
    }

    /// Release the slot of a chat turn if it is still the one with this id.
    fn end_chat_turn_if(&self, id: u64) {
        let mut state = self.lock();
        if state.running.as_ref().is_some_and(|running| running.id == id) {
            state.running = None;
        }
    }

    /// End a chat turn and start the first queued message, if any.
    fn finish_chat_turn(&self, id: u64) -> Option<(u64, CancelToken, QueuedMessage, Vec<QueuedMessage>)> {
        let mut state = self.lock();
        if state.running.as_ref().is_some_and(|running| running.id != id) {
            return None;
        }
        state.running = None;
        let item = state.queue.pop_front()?;
        let remaining: Vec<QueuedMessage> = state.queue.iter().cloned().collect();
        match self.launch(&mut state, item) {
            Submit::Start { id, cancel, item } => Some((id, cancel, item, remaining)),
            Submit::Queued => None,
        }
    }

    fn snapshot(&self) -> (bool, Vec<QueuedMessage>) {
        let state = self.lock();
        (state.running.is_some(), state.queue.iter().cloned().collect())
    }

    pub fn cancel(&self) {
        if let Some(running) = self.lock().running.as_ref() {
            running.cancel.cancel();
        }
    }

    pub fn last_seq(&self) -> u64 {
        self.lock().seq
    }
}

/// Releases the turn slot when the task of a chat turn ends, however it ends.
struct ChatSlotGuard {
    channel: Arc<Channel>,
    id: u64,
}

impl Drop for ChatSlotGuard {
    fn drop(&mut self) {
        self.channel.end_chat_turn_if(self.id);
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
pub(crate) struct ChatQuery {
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
    let Attach { mut rx, backlog, resync, from } = channel.attach(after);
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
                    if !client_frame(&mut socket, &state, &channel, &account, &space, from, text.as_str()).await {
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
    from: u64,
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
        Some("state") => {
            let (running, items) = channel.snapshot();
            let value = json!({
                "type": "state",
                "resume_from": from,
                "running": running,
                "queue": items.iter().map(queued_json).collect::<Vec<_>>(),
            });
            send(socket, value.to_string()).await
        }
        Some("message") => {
            let text = frame.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
            let length = text.chars().count();
            let attachment_ids = match frame.get("attachments") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(ids)) => ids.clone(),
                Some(_) => return reject(socket, "invalid", "Attachments must be a list of file identifiers.").await,
            };
            if attachment_ids.len() > MAX_ATTACHMENTS {
                return reject(socket, "invalid", "A message can carry up to 5 attachments.").await;
            }
            if (length == 0 && attachment_ids.is_empty()) || length > MAX_TEXT_CHARS {
                return reject(socket, "invalid", &format!("A message has 1 to {MAX_TEXT_CHARS} characters.")).await;
            }
            let attachments = match resolve_attachments(state, account, space, &attachment_ids) {
                Ok(attachments) => attachments,
                Err(refusal) => return reject(socket, refusal.code, &refusal.message).await,
            };
            let client_id = frame
                .get("client_id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty() && id.len() <= 128)
                .map(str::to_string);
            let item = QueuedMessage {
                id: uuid::Uuid::new_v4().simple().to_string(),
                client_id,
                text,
                attachments,
            };
            match channel.submit_message(item) {
                Submit::Start { id, cancel, item } => {
                    spawn_turn(state, channel, account, space, id, cancel, Job::Message { text: item.text, attachments: item.attachments });
                }
                Submit::Queued => {
                    let items = channel.queue_items();
                    channel.publish(queue_frame(&items, None));
                }
            }
            true
        }
        Some("queue_remove") => {
            let id = frame.get("id").and_then(Value::as_str).unwrap_or("");
            if let Some(items) = channel.remove_queued(id) {
                channel.publish(queue_frame(&items, None));
            }
            true
        }
        Some("queue_edit") => {
            let id = frame.get("id").and_then(Value::as_str).unwrap_or("");
            let text = frame.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
            match channel.edit_queued(id, text) {
                QueueEdit::Updated => {
                    let items = channel.queue_items();
                    channel.publish(queue_frame(&items, None));
                }
                QueueEdit::NotFound => {}
                QueueEdit::Invalid(message) => return reject(socket, "invalid", message).await,
            }
            true
        }
        Some("widget_action") => {
            let widget = frame.get("widget").and_then(Value::as_str).unwrap_or("");
            let action = frame.get("action").and_then(Value::as_str).unwrap_or("");
            if widget.is_empty() || widget.len() > 200 || action.is_empty() || action.len() > 40 {
                return reject(socket, "invalid", "A widget action names a widget and an action.").await;
            }
            let values = frame.get("values").cloned().unwrap_or(Value::Null);
            let Some((id, cancel)) = channel.begin_chat_action() else {
                let echo = json!({ "type": "widget_action", "widget": widget, "action": action, "ok": false,
                                   "error": "A reply is still in progress." });
                return send(socket, echo.to_string()).await
                    && send(socket, json!({ "type": "done", "stop": "error" }).to_string()).await;
            };
            spawn_turn(state, channel, account, space, id, cancel, Job::Action { widget: widget.into(), action: action.into(), values });
            true
        }
        // Unknown types are ignored, as the contract says for both directions.
        _ => true,
    }
}

enum Job {
    Message { text: String, attachments: Vec<Attachment> },
    Action { widget: String, action: String, values: Value },
}

fn spawn_turn(state: &BotsState, channel: &Arc<Channel>, account: &str, space: &str, run_id: u64, cancel: CancelToken, job: Job) {
    let slot = ChatSlotGuard { channel: channel.clone(), id: run_id };
    let next_state = state.clone();
    let hub = state.chat.clone();
    let app = state.app.clone();
    let providers = state.providers.clone();
    let channel = channel.clone();
    let account = account.to_string();
    let space = space.to_string();
    tokio::spawn(async move {
        let _slot = slot;
        let engine = Engine::new(hub, app, channel.clone(), &account, cancel);
        match engine {
            Ok(engine) => {
                let mut engine = engine.with_providers(providers);
                if !engine.tree().contains(&space) {
                    channel.publish(json!({ "type": "error", "code": "not_found", "message": "Unknown space." }));
                    channel.publish(json!({ "type": "done", "stop": "error" }));
                } else {
                    match job {
                        Job::Message { text, attachments } => engine.message(&space, &text, &attachments).await,
                        Job::Action { widget, action, values } => engine.action(&space, &widget, &action, &values).await,
                    }
                }
            }
            Err(unavailable) => {
                channel.publish(json!({ "type": "error", "code": "unavailable", "message": unavailable.0 }));
                channel.publish(json!({ "type": "done", "stop": "error" }));
            }
        }
        if let Some((next_id, next_cancel, item, remaining)) = channel.finish_chat_turn(run_id) {
            channel.publish(queue_frame(&remaining, Some(&item)));
            let job = Job::Message { text: item.text, attachments: item.attachments };
            spawn_turn(&next_state, &channel, &account, &space, next_id, next_cancel, job);
        }
    });
}
