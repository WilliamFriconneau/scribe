// SPDX-License-Identifier: AGPL-3.0-only
//! Provider interface of the bots module (#209).
//!
//! A provider is whatever produces the assistant side of a conversation: a
//! model runtime, a command line agent, or a scripted test double. The server
//! talks to all of them through the same two traits, [`Provider`] and
//! [`Session`], and receives the same normalized [`Event`] stream.
//!
//! - [`event`]: the event model, its version and the size bounds.
//! - [`guard`]: redaction, usage accounting and the per-turn guard that
//!   enforces bounds and ordering on every stream.
//! - [`plugin`]: providers that run as supervised child processes, speaking
//!   the line-delimited JSON protocol documented in
//!   `docs/bots-provider-protocol.md`.
//! - [`supervisor`]: process identity (pid plus start time) and orphan reaping.
//! - [`contract`]: a test helper that any provider can run.
//!
//! Limits on delegation and budgets (#251) and the retention of the persisted
//! journal (#250) are not handled here; this layer only bounds what a single
//! event and a single turn may carry.

pub mod cli;
pub mod contract;
pub mod demo;
pub mod event;
pub mod guard;
pub mod plugin;
pub mod supervisor;

pub use event::{
    Envelope, ErrorCode, Event, Limits, StopReason, Usage, UsageReport, EVENT_VERSION,
};
pub use guard::{NoRedaction, Redactor, SecretRedactor, TurnGuard, UsageMeter, Violation};

use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, Notify};

/// Boxed future, so that the traits stay usable as trait objects.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Capacity of the channel that carries the events of one turn.
pub const TURN_CHANNEL_CAPACITY: usize = 64;

/// Failure of a provider call (not of a turn: a turn reports failures as an
/// [`Event::Error`] in its stream).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProviderError {
    /// A turn is already running on this session.
    #[error("a turn is already running on this session")]
    Busy,
    /// The session was closed.
    #[error("the session is closed")]
    Closed,
    /// The provider could not be reached or started.
    #[error("provider unavailable: {0}")]
    Unavailable(String),
    /// The provider broke the protocol.
    #[error("provider protocol error: {0}")]
    Protocol(String),
    /// The request itself was refused (bad input, unsafe configuration).
    #[error("request refused: {0}")]
    Refused(String),
    /// No provider has this name.
    #[error("unknown provider: {0}")]
    Unknown(String),
}

/// What a new session needs. It never carries secrets: they are injected into
/// tools by the key vault (a later ticket), not passed to providers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionRequest {
    /// System instructions for the session.
    pub system: String,
    /// Model name, when the provider offers a choice.
    pub model: Option<String>,
    /// Provider specific options (opaque to the server).
    pub options: Value,
}

/// One user message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserMessage {
    pub text: String,
}

impl UserMessage {
    pub fn new(text: impl Into<String>) -> Self {
        UserMessage { text: text.into() }
    }
}

/// A cancellation flag that can be awaited. Cloning shares the flag.
#[derive(Clone, Debug, Default)]
pub struct CancelToken {
    inner: Arc<CancelInner>,
}

#[derive(Debug, Default)]
struct CancelInner {
    flag: AtomicBool,
    notify: Notify,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.inner.flag.store(true, Ordering::SeqCst);
        self.inner.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.flag.load(Ordering::SeqCst)
    }

    /// Resolves once the token is cancelled.
    pub async fn cancelled(&self) {
        loop {
            let notified = self.inner.notify.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

/// The running turn of a session: its events and a way to cancel it.
pub struct Turn {
    events: mpsc::Receiver<Event>,
    cancel: CancelToken,
}

impl Turn {
    pub fn new(events: mpsc::Receiver<Event>, cancel: CancelToken) -> Self {
        Turn { events, cancel }
    }

    /// Next event, or `None` once the stream is over (after the terminal event).
    pub async fn next(&mut self) -> Option<Event> {
        self.events.recv().await
    }

    /// Ask the provider to stop. The stream then ends with
    /// `done` / `cancelled` (or with the terminal event that was already due).
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }
}

/// A conversation with a provider. Turns are sequential: one at a time.
pub trait Session: Send + Sync {
    /// Send a message and start streaming the answer.
    fn send(&self, message: UserMessage) -> BoxFuture<'_, Result<Turn, ProviderError>>;

    /// Cancel the running turn, if any. Cancelling an idle session is a no-op.
    fn cancel(&self) -> BoxFuture<'_, Result<(), ProviderError>>;

    /// Running usage total of the session.
    fn usage(&self) -> UsageReport;

    /// End the session and release what it holds (for a plugin, the process).
    fn close(self: Box<Self>) -> BoxFuture<'static, ()>;
}

/// A source of sessions.
pub trait Provider: Send + Sync {
    /// Stable name used in settings (`demo`, `claude-code`, ...).
    fn name(&self) -> &str;

    /// The redaction hook. Everything a provider emits goes through it, so no
    /// secret reaches an event. Return [`NoRedaction`] only when no secret can
    /// ever be in reach of the provider.
    fn redactor(&self) -> Arc<dyn Redactor>;

    /// Start a session.
    fn start_session(
        &self,
        request: SessionRequest,
    ) -> BoxFuture<'_, Result<Box<dyn Session>, ProviderError>>;
}

/// Tracks the single running turn of a session and its cancellation.
#[derive(Clone, Debug, Default)]
pub struct TurnSlot {
    current: Arc<Mutex<Option<CancelToken>>>,
}

/// Held by whoever produces the turn; releases the slot when dropped.
pub struct TurnPermit {
    slot: TurnSlot,
}

impl TurnSlot {
    pub fn new() -> Self {
        Self::default()
    }

    /// Claim the slot for a new turn.
    pub fn begin(&self) -> Result<(TurnPermit, CancelToken), ProviderError> {
        let mut current = self.current.lock().unwrap_or_else(|e| e.into_inner());
        if current.is_some() {
            return Err(ProviderError::Busy);
        }
        let token = CancelToken::new();
        *current = Some(token.clone());
        Ok((TurnPermit { slot: self.clone() }, token))
    }

    /// Cancel the running turn, if any.
    pub fn cancel(&self) {
        let current = self.current.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(token) = current.as_ref() {
            token.cancel();
        }
    }
}

impl Drop for TurnPermit {
    fn drop(&mut self) {
        *self.slot.current.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Whether the producer of a turn should keep going.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Stop,
}

/// Producer side of a turn: pushes events through the guard to the consumer
/// and keeps the usage meter. Shared by every provider implementation.
pub struct Emitter {
    tx: mpsc::Sender<Event>,
    guard: TurnGuard,
    meter: UsageMeter,
    violation: Option<Violation>,
}

impl Emitter {
    pub fn new(
        tx: mpsc::Sender<Event>,
        limits: Limits,
        redactor: Arc<dyn Redactor>,
        meter: UsageMeter,
    ) -> Self {
        Emitter {
            tx,
            guard: TurnGuard::new(limits, redactor),
            meter,
            violation: None,
        }
    }

    async fn deliver(&mut self, events: Vec<Event>) -> Flow {
        for event in events {
            self.meter.observe(&event);
            if self.tx.send(event).await.is_err() {
                // The consumer is gone: nobody listens any more.
                return Flow::Stop;
            }
        }
        if self.guard.is_finished() {
            Flow::Stop
        } else {
            Flow::Continue
        }
    }

    /// Check and deliver one event. A rule violation ends the turn with an
    /// error event and returns [`Flow::Stop`].
    pub async fn emit(&mut self, event: Event) -> Flow {
        match self.guard.admit(event) {
            Ok(events) => self.deliver(events).await,
            Err(violation) => {
                let events = self.guard.violation_events(&violation);
                self.violation = Some(violation);
                self.deliver(events).await;
                Flow::Stop
            }
        }
    }

    /// End the turn with a terminal event (open nested agents are closed).
    pub async fn terminate(&mut self, terminal: Event) {
        let events = self.guard.terminate(terminal);
        self.deliver(events).await;
    }

    /// End a turn whose producer stopped without a terminal event.
    pub async fn close(&mut self) {
        let events = self.guard.close();
        self.deliver(events).await;
    }

    pub fn is_finished(&self) -> bool {
        self.guard.is_finished()
    }

    /// The rule the provider broke, when the turn ended because of one.
    pub fn violation(&self) -> Option<&Violation> {
        self.violation.as_ref()
    }
}

/// Named providers, a default, and per-branch override resolution.
#[derive(Default)]
pub struct ProviderRegistry {
    providers: HashMap<String, Arc<dyn Provider>>,
    default: Option<String>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a provider. A name can be registered once.
    pub fn register(&mut self, provider: Arc<dyn Provider>) -> Result<(), ProviderError> {
        let name = provider.name().to_string();
        if self.providers.contains_key(&name) {
            return Err(ProviderError::Refused(format!(
                "provider {name} is already registered"
            )));
        }
        self.providers.insert(name, provider);
        Ok(())
    }

    /// Choose the provider used when a branch does not override it.
    pub fn set_default(&mut self, name: &str) -> Result<(), ProviderError> {
        if !self.providers.contains_key(name) {
            return Err(ProviderError::Unknown(name.to_string()));
        }
        self.default = Some(name.to_string());
        Ok(())
    }

    /// The provider for a branch: its override when set, else the default.
    /// An override naming an unknown provider is an error, never a silent
    /// fallback.
    pub fn resolve(
        &self,
        branch_override: Option<&str>,
    ) -> Result<Arc<dyn Provider>, ProviderError> {
        let name = match branch_override {
            Some(name) => name,
            None => self
                .default
                .as_deref()
                .ok_or_else(|| ProviderError::Unknown("(no default)".into()))?,
        };
        self.providers
            .get(name)
            .cloned()
            .ok_or_else(|| ProviderError::Unknown(name.to_string()))
    }

    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.providers.keys().cloned().collect();
        names.sort();
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_slot_allows_one_turn_and_releases_on_drop() {
        let slot = TurnSlot::new();
        let (permit, token) = slot.begin().unwrap();
        assert_eq!(slot.begin().err(), Some(ProviderError::Busy));
        slot.cancel();
        assert!(token.is_cancelled());
        drop(permit);
        assert!(slot.begin().is_ok());
    }

    #[tokio::test]
    async fn cancel_token_wakes_waiters() {
        let token = CancelToken::new();
        let waiter = {
            let token = token.clone();
            tokio::spawn(async move { token.cancelled().await })
        };
        tokio::task::yield_now().await;
        token.cancel();
        tokio::time::timeout(std::time::Duration::from_secs(2), waiter)
            .await
            .unwrap()
            .unwrap();
    }

    struct Named(&'static str);
    impl Provider for Named {
        fn name(&self) -> &str {
            self.0
        }
        fn redactor(&self) -> Arc<dyn Redactor> {
            Arc::new(NoRedaction)
        }
        fn start_session(
            &self,
            _: SessionRequest,
        ) -> BoxFuture<'_, Result<Box<dyn Session>, ProviderError>> {
            Box::pin(async { Err(ProviderError::Unavailable("test".into())) })
        }
    }

    #[test]
    fn registry_resolves_default_and_override() {
        let mut reg = ProviderRegistry::new();
        assert!(reg.resolve(None).is_err());
        reg.register(Arc::new(Named("a"))).unwrap();
        reg.register(Arc::new(Named("b"))).unwrap();
        assert!(reg.register(Arc::new(Named("a"))).is_err());
        assert!(reg.set_default("zzz").is_err());
        reg.set_default("a").unwrap();
        assert_eq!(reg.resolve(None).unwrap().name(), "a");
        assert_eq!(reg.resolve(Some("b")).unwrap().name(), "b");
        assert_eq!(
            reg.resolve(Some("nope")).err(),
            Some(ProviderError::Unknown("nope".into()))
        );
        assert_eq!(reg.names(), vec!["a", "b"]);
    }
}
