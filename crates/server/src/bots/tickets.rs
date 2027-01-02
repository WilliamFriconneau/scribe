// SPDX-License-Identifier: AGPL-3.0-only
//! Tickets seen through the bots module (#216): the one service behind the routes, the ticket
//! widget actions of the chat (#241) and the `ticket_*` tools of the providers.
//!
//! The storage and the rules (states, lease, versions, close guard, journal) are in
//! `arcula_core::tickets`; the tickets are the existing cards. This layer adds the perimeter:
//! the scope handed to the store is the list of spaces that the *same check as the chat*
//! ([`Tree::authorize`], #207) accepts for the space the caller acts from, and the store
//! re-checks it inside the transaction that changes a ticket. A ticket outside the scope
//! and a ticket that does not exist look the same to the caller; the first is journaled.

use arcula_core::tickets::{Actor, Blocker, Dates, Extras, Ticket, TicketError, TicketState};
use arcula_core::Store;
use serde::Deserialize;
use serde_json::{json, Value};

use super::perimeter::Tree;

/// Tickets returned by a list.
pub const LIST_LIMIT: usize = arcula_core::tickets::LIST_MAX;

/// Why a ticket operation failed, in the shape of the API errors.
#[derive(Clone, Debug)]
pub struct Failure {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    pub field: Option<&'static str>,
    /// More members of the `error` object (`current_version`, `holder`, `blockers`...).
    pub extra: Value,
}

impl Failure {
    fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Failure { status, code, message: message.into(), field: None, extra: json!({}) }
    }

    pub fn invalid(field: &'static str, message: impl Into<String>) -> Self {
        Failure { field: Some(field), ..Failure::new(400, "invalid", message) }
    }

    pub fn unavailable() -> Self {
        Failure::new(503, "unavailable", "The memory is busy or locked.")
    }

    pub fn not_found() -> Self {
        Failure::new(404, "not_found", "Unknown ticket.")
    }

    /// The `error` object of the answer.
    pub fn body(&self) -> Value {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let Some(field) = self.field {
            error["field"] = json!(field);
        }
        if let Some(extra) = self.extra.as_object() {
            for (key, value) in extra {
                error[key] = value.clone();
            }
        }
        json!({ "error": error })
    }
}

fn state_list(from: TicketState, to: TicketState) -> String {
    format!("{} to {}", from.as_str(), to.as_str())
}

impl From<TicketError> for Failure {
    fn from(error: TicketError) -> Self {
        match error {
            TicketError::NotFound | TicketError::OutsidePerimeter => Failure::not_found(),
            TicketError::Stale { current } => Failure {
                extra: json!({ "current_version": current }),
                ..Failure::new(409, "stale_version", "The ticket changed since you read it. Reload it and try again.")
            },
            TicketError::Held { holder, expires_at } => Failure {
                extra: json!({ "holder": holder, "lease_expires": expires_at }),
                ..Failure::new(409, "held", format!("The ticket is held by {holder}."))
            },
            TicketError::NotHolder => Failure::new(409, "not_holder", "The ticket is not claimed."),
            TicketError::BadTransition { from, to } => Failure {
                field: Some("state"),
                ..Failure::new(409, "invalid_transition", format!("A ticket cannot go from {}.", state_list(from, to)))
            },
            TicketError::CloseGuard(blockers) => Failure {
                extra: json!({ "blockers": blockers }),
                ..Failure::new(409, "close_guard", close_message(&blockers))
            },
            TicketError::Invalid { field, message } => Failure::invalid(field, message),
            TicketError::Store(error) => {
                tracing::warn!(%error, "bots: ticket store error");
                Failure::unavailable()
            }
        }
    }
}

fn close_message(blockers: &[Blocker]) -> String {
    let children = blockers.iter().filter(|b| matches!(b, Blocker::OpenChild { .. })).count();
    let question = blockers.iter().any(|b| matches!(b, Blocker::UnansweredQuestion));
    match (children, question) {
        (0, _) => "The ticket has an unanswered question.".into(),
        (n, true) => format!("The ticket has {n} open child ticket(s) and an unanswered question."),
        (n, false) => format!("The ticket has {n} open child ticket(s)."),
    }
}

/// The ticket as the API shows it.
pub fn ticket_json(ticket: &Ticket) -> Value {
    json!({
        "id": ticket.id,
        "space": ticket.space,
        "title": ticket.title,
        "body": ticket.body,
        "state": ticket.state.as_str(),
        "version": ticket.version,
        "claimed_by": ticket.holder.as_ref().map(|h| h.actor.clone()),
        "lease_expires": ticket.holder.as_ref().map(|h| h.expires_at),
        "parent": ticket.parent,
        "waiting_on": ticket.waiting_on.iter()
            .map(|w| json!({ "id": w.id, "title": w.title, "state": w.state.as_str() })).collect::<Vec<_>>(),
        "question": ticket.question,
        "open_children": ticket.open_children,
        "comments_count": ticket.comments_count,
        "comments": ticket.comments.iter()
            .map(|c| json!({ "author": c.author, "text": c.text, "at": c.at })).collect::<Vec<_>>(),
        "result": ticket.result,
        "author": ticket.author,
        "priority": ticket.priority,
        "start_date": ticket.start_date,
        "due_date": ticket.due_date,
        "created_at": ticket.created_at,
        "updated_at": ticket.updated_at,
    })
}

/// The props of a ticket widget, from the ticket itself: a provider never decides them.
pub fn widget_props(ticket: &Ticket) -> Value {
    json!({
        "ticket_id": ticket.id,
        "title": ticket.title,
        "state": ticket.state.as_str(),
        "space": ticket.space,
        "claimed": ticket.holder.is_some(),
        "claimed_by": ticket.holder.as_ref().map(|h| h.actor.clone()),
        "version": ticket.version,
        "comments": ticket.comments.iter()
            .map(|c| json!({ "author": c.author, "text": c.text })).collect::<Vec<_>>(),
    })
}

/// The part of the widget props that an action changes, to merge into the widget.
pub fn widget_patch(ticket: &Ticket) -> Value {
    let mut patch = widget_props(ticket);
    if let Some(map) = patch.as_object_mut() {
        for fixed in ["ticket_id", "title", "space"] {
            map.remove(fixed);
        }
    }
    patch
}

/// Date fields of a ticket call, as the person sends them: absent leaves the date as it is,
/// `null` or an empty string clears it, a string is checked by the core.
#[derive(Clone, Debug, Default)]
pub struct DateArgs {
    pub start: Option<Option<String>>,
    pub due: Option<Option<String>>,
}

fn one_date(field: &'static str, value: &Option<Value>) -> Result<Option<Option<String>>, Failure> {
    match value {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(text)) => Ok(Some(Some(text.clone()))),
        Some(_) => Err(Failure::invalid(field, format!("{field} must be a date written YYYY-MM-DD or null."))),
    }
}

impl DateArgs {
    pub fn from_values(start: &Option<Value>, due: &Option<Value>) -> Result<Self, Failure> {
        Ok(DateArgs { start: one_date("start_date", start)?, due: one_date("due_date", due)? })
    }

    pub fn dates(&self) -> Dates<'_> {
        Dates {
            start: self.start.as_ref().map(|value| value.as_deref()),
            due: self.due.as_ref().map(|value| value.as_deref()),
        }
    }
}

/// Who acts, from which space, on which memory.
pub struct Ctx<'a> {
    pub store: &'a Store,
    pub tree: &'a Tree,
    pub account: &'a str,
    /// The space whose perimeter applies: the space of the bot, or the space shown to the person.
    pub root: &'a str,
    pub actor: Actor,
    /// Run of the turn, for the audit row of a refusal.
    pub run: Option<i64>,
    /// Direct parent of a folder bot, inside its perimeter for reads and writes.
    pub parent: Option<&'a str>,
}

impl Ctx<'_> {
    /// The spaces this caller may touch: its subtree, plus the direct parent for a folder bot.
    fn scope(&self) -> Result<Vec<String>, Failure> {
        self.tree.authorize(self.root, self.root).map_err(|_| Failure::not_found())?;
        let mut scope: Vec<String> = self.tree.spaces().filter(|space| self.tree.authorize(self.root, space).is_ok()).cloned().collect();
        if let Some(parent) = self.parent {
            if self.tree.contains(parent) && !scope.iter().any(|space| space == parent) {
                scope.push(parent.to_string());
            }
        }
        Ok(scope)
    }

    fn now(&self) -> i64 {
        arcula_core::now()
    }

    /// Journals a refusal made by the perimeter, then answers like a missing ticket.
    fn checked<T>(&self, subject: &str, result: Result<T, TicketError>) -> Result<T, Failure> {
        if let Err(TicketError::OutsidePerimeter) = &result {
            if self.store.bot_ensure(self.account, self.root, self.now()).unwrap_or(false) {
                let detail = json!({ "code": "outside_perimeter", "actor": self.actor.identity() });
                let _ = self.store.bot_audit(self.account, self.root, self.run, "ticket_denied", subject, &detail, self.now());
            }
        }
        result.map_err(Failure::from)
    }

    pub fn list(&self, space: Option<&str>, include_done: bool) -> Result<Vec<Ticket>, Failure> {
        let scope = self.scope()?;
        let result = self.store.tickets_in(self.account, &scope, space, include_done, LIST_LIMIT, self.now());
        self.checked(space.unwrap_or(self.root), result)
    }

    /// Creates a ticket with a priority; above 0 it is on the shared todo of the domain. The
    /// folder must be in the perimeter of the caller (its own folder, one below it or the direct
    /// parent folder), and the creator is recorded as the author.
    pub fn create_with(&self, space: Option<&str>, title: &str, body: &str, parent: Option<&str>, priority: i64) -> Result<Ticket, Failure> {
        self.create_dated(space, title, body, parent, priority, Dates::default())
    }

    pub fn create_dated(
        &self,
        space: Option<&str>,
        title: &str,
        body: &str,
        parent: Option<&str>,
        priority: i64,
        dates: Dates<'_>,
    ) -> Result<Ticket, Failure> {
        let scope = self.scope()?;
        let space = space.unwrap_or(self.root);
        let result = self.store.ticket_create_dated(self.account, &scope, space, title, body, parent, priority, dates, &self.actor, self.now());
        self.checked(space, result)
    }

    pub fn update(&self, id: &str, title: Option<&str>, body: Option<&str>, priority: Option<i64>, dates: Dates<'_>, expected: Option<i64>) -> Result<Ticket, Failure> {
        let scope = self.scope()?;
        let result = self.store.ticket_update(self.account, &scope, id, title, body, priority, dates, expected, &self.actor, self.now());
        self.checked(id, result)
    }

    pub fn get(&self, id: &str) -> Result<arcula_core::tickets::TicketDetail, Failure> {
        let scope = self.scope()?;
        let result = self.store.ticket_get(self.account, &scope, id, self.now());
        self.checked(id, result)
    }

    pub fn comment(&self, id: &str, text: &str, expected: Option<i64>) -> Result<Ticket, Failure> {
        let scope = self.scope()?;
        let result = self.store.ticket_comment(self.account, &scope, id, &self.actor, text, expected, self.now());
        self.checked(id, result)
    }

    pub fn claim(&self, id: &str, expected: Option<i64>) -> Result<Ticket, Failure> {
        let scope = self.scope()?;
        let result = self.store.ticket_claim(self.account, &scope, id, &self.actor, expected, self.now());
        self.checked(id, result)
    }

    pub fn release(&self, id: &str, expected: Option<i64>) -> Result<Ticket, Failure> {
        let scope = self.scope()?;
        let result = self.store.ticket_release(self.account, &scope, id, &self.actor, expected, self.now());
        self.checked(id, result)
    }

    pub fn transition(&self, id: &str, to: &str, expected: i64, extras: &Extras<'_>) -> Result<Ticket, Failure> {
        let to = TicketState::parse(to).ok_or_else(|| Failure::invalid("state", "Unknown ticket state."))?;
        let scope = self.scope()?;
        let result = self.store.ticket_transition(self.account, &scope, id, to, expected, &self.actor, extras, self.now());
        self.checked(id, result)
    }
}

// ---- widget actions -------------------------------------------------------------------

/// A ticket widget action, done by the person, through the same service as the routes.
/// Returns the resolved ticket and the sentence shown under the widget.
pub fn widget_action(ctx: &Ctx<'_>, ticket: &str, action: &str, values: &Value) -> Result<(Ticket, String), Failure> {
    let version = values.get("version").and_then(Value::as_i64);
    match action {
        "claim" => ctx.claim(ticket, version).map(|t| {
            let text = format!("Claimed: the ticket is now {}.", t.state.as_str());
            (t, text)
        }),
        "comment" => {
            let text = values.get("text").and_then(Value::as_str).unwrap_or("");
            ctx.comment(ticket, text, None).map(|t| (t, "Comment added.".to_string()))
        }
        "state" => {
            let to = values.get("state").and_then(Value::as_str).unwrap_or("");
            // The widget carries the version it showed; without one the current version applies.
            let expected = match version {
                Some(version) => version,
                None => ctx.get(ticket)?.ticket.version,
            };
            let waiting: Vec<String> = values
                .get("waiting_on")
                .and_then(Value::as_array)
                .map(|ids| ids.iter().filter_map(|id| id.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let extras = Extras {
                question: values.get("question").and_then(Value::as_str),
                waiting_on: &waiting,
                result: values.get("result").and_then(Value::as_str),
            };
            ctx.transition(ticket, to, expected, &extras).map(|t| {
                let text = format!("State: {}.", t.state.as_str());
                (t, text)
            })
        }
        _ => Err(Failure::invalid("action", "That action does not exist for a ticket.")),
    }
}

// ---- typed tools ----------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListArgs {
    space: Option<String>,
    include_done: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateArgs {
    space: Option<String>,
    title: String,
    body: Option<String>,
    parent: Option<String>,
    /// 0 to 9; above 0 the ticket is on the shared todo of the domain.
    priority: Option<i64>,
    /// Optional period: `YYYY-MM-DD`, or null.
    start_date: Option<Value>,
    due_date: Option<Value>,
    /// Tickets this one waits on: it is created `waiting` on them.
    depends_on: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateArgs {
    ticket: String,
    title: Option<String>,
    body: Option<String>,
    priority: Option<i64>,
    start_date: Option<Value>,
    due_date: Option<Value>,
    expected_version: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdArgs {
    ticket: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommentArgs {
    ticket: String,
    text: String,
    expected_version: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransitionArgs {
    ticket: String,
    state: String,
    expected_version: i64,
    question: Option<String>,
    waiting_on: Option<Vec<String>>,
    result: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimArgs {
    ticket: String,
    expected_version: Option<i64>,
}

/// A `ticket_*` tool call of a provider, typed. A provider only emits the event; the server
/// runs it for the bot of the space, inside its perimeter, and reports the outcome.
pub enum Tool {
    List(ListArgs),
    Create(CreateArgs),
    Update(UpdateArgs),
    Get(IdArgs),
    Comment(CommentArgs),
    Transition(TransitionArgs),
    Claim(ClaimArgs),
    Release(ClaimArgs),
}

/// Names of the tools, as providers emit them.
pub const TOOL_NAMES: [&str; 8] = [
    "ticket_list",
    "ticket_create",
    "ticket_update",
    "ticket_get",
    "ticket_comment",
    "ticket_transition",
    "ticket_claim",
    "ticket_release",
];

/// One line per tool, for the tool list of the memory process.
pub const TOOL_HELP: &[(&str, &str)] = &[
    ("ticket_list", "List the tickets of your folder and the folders below it. Arguments: space?, include_done?."),
    ("ticket_create", "Create a ticket in your folder or one below it. Arguments: title, body?, space?, parent?, priority? (0-9; above 0 it is on the shared todo of the domain), start_date?, due_date? (YYYY-MM-DD), depends_on? (ticket ids). You are recorded as its author. For another folder, file the request with handoff."),
    ("ticket_update", "Change the title, body, priority or period of a ticket. Arguments: ticket, title?, body?, priority?, start_date?, due_date? (YYYY-MM-DD or null to clear), expected_version?."),
    ("ticket_get", "Read one ticket with its comments. Arguments: ticket."),
    ("ticket_comment", "Comment on a ticket. Arguments: ticket, text, expected_version?."),
    ("ticket_transition", "Move a ticket to another state (open, in_progress, waiting, needs_you, needs_review, done; close as a duplicate with done and a result). Arguments: ticket, state, expected_version, question?, waiting_on?, result?."),
    ("ticket_claim", "Claim a ticket for your folder (a lease). Arguments: ticket, expected_version?."),
    ("ticket_release", "Release a ticket you claimed. Arguments: ticket, expected_version?."),
];

/// Whether a tool name belongs to the ticket tools (known or not).
pub fn is_ticket_tool(name: &str) -> bool {
    name.starts_with("ticket_")
}

impl Tool {
    /// Types the call. `Err` is a message for the transcript: unknown tool, unknown or missing field.
    pub fn parse(name: &str, input: &Value) -> Result<Tool, String> {
        fn args<T: serde::de::DeserializeOwned>(input: &Value) -> Result<T, String> {
            let input = if input.is_null() { json!({}) } else { input.clone() };
            serde_json::from_value(input).map_err(|error| error.to_string())
        }
        Ok(match name {
            "ticket_list" => Tool::List(args(input)?),
            "ticket_create" => Tool::Create(args(input)?),
            "ticket_update" => Tool::Update(args(input)?),
            "ticket_get" => Tool::Get(args(input)?),
            "ticket_comment" => Tool::Comment(args(input)?),
            "ticket_transition" => Tool::Transition(args(input)?),
            "ticket_claim" => Tool::Claim(args(input)?),
            "ticket_release" => Tool::Release(args(input)?),
            other => return Err(format!("unknown ticket tool `{other}` (known: {})", TOOL_NAMES.join(", "))),
        })
    }

    /// Runs the tool. The answer is bounded: a list holds a line per ticket.
    pub fn run(self, ctx: &Ctx<'_>) -> Result<(Value, Option<String>), Failure> {
        let short = |t: &Ticket| {
            json!({ "id": t.id, "space": t.space, "title": t.title, "state": t.state.as_str(), "version": t.version, "priority": t.priority, "start_date": t.start_date, "due_date": t.due_date, "author": t.author })
        };
        match self {
            Tool::List(a) => {
                let tickets = ctx.list(a.space.as_deref(), a.include_done.unwrap_or(false))?;
                Ok((json!({ "tickets": tickets.iter().map(short).collect::<Vec<_>>() }), None))
            }
            Tool::Create(a) => {
                let dates = DateArgs::from_values(&a.start_date, &a.due_date)?;
                let mut t = ctx.create_dated(a.space.as_deref(), &a.title, a.body.as_deref().unwrap_or(""), a.parent.as_deref(), a.priority.unwrap_or(0), dates.dates())?;
                if let Some(deps) = a.depends_on.filter(|deps| !deps.is_empty()) {
                    t = ctx.transition(&t.id, "waiting", t.version, &Extras { waiting_on: &deps, ..Extras::default() })?;
                }
                Ok((json!({ "ticket": short(&t) }), Some(t.id)))
            }
            Tool::Update(a) => {
                let dates = DateArgs::from_values(&a.start_date, &a.due_date)?;
                let t = ctx.update(&a.ticket, a.title.as_deref(), a.body.as_deref(), a.priority, dates.dates(), a.expected_version)?;
                Ok((json!({ "ticket": short(&t) }), Some(t.id)))
            }
            Tool::Get(a) => {
                let d = ctx.get(&a.ticket)?;
                let mut value = short(&d.ticket);
                value["comments"] = json!(d.ticket.comments.iter().map(|c| json!({ "author": c.author, "text": c.text })).collect::<Vec<_>>());
                value["question"] = json!(d.ticket.question);
                value["claimed_by"] = json!(d.ticket.holder.as_ref().map(|h| h.actor.clone()));
                Ok((json!({ "ticket": value }), Some(d.ticket.id)))
            }
            Tool::Comment(a) => {
                let t = ctx.comment(&a.ticket, &a.text, a.expected_version)?;
                Ok((json!({ "ticket": short(&t) }), Some(t.id)))
            }
            Tool::Transition(a) => {
                let waiting = a.waiting_on.unwrap_or_default();
                let extras = Extras { question: a.question.as_deref(), waiting_on: &waiting, result: a.result.as_deref() };
                let t = ctx.transition(&a.ticket, &a.state, a.expected_version, &extras)?;
                Ok((json!({ "ticket": short(&t) }), Some(t.id)))
            }
            Tool::Claim(a) => {
                let t = ctx.claim(&a.ticket, a.expected_version)?;
                Ok((json!({ "ticket": short(&t), "lease_expires": t.holder.as_ref().map(|h| h.expires_at) }), Some(t.id)))
            }
            Tool::Release(a) => {
                let t = ctx.release(&a.ticket, a.expected_version)?;
                Ok((json!({ "ticket": short(&t) }), Some(t.id)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_calls_are_typed_and_unknown_fields_are_refused() {
        assert!(Tool::parse("ticket_create", &json!({ "title": "x", "start_date": "2027-01-04", "due_date": null })).is_ok());
        assert!(Tool::parse("ticket_list", &Value::Null).is_ok());
        assert!(Tool::parse("ticket_create", &json!({ "title": "x", "state": "done" })).is_err());
        assert!(Tool::parse("ticket_create", &json!({})).is_err());
        assert!(Tool::parse("ticket_update", &json!({ "ticket": "a", "due_date": "2027-01-20" })).is_ok());
        assert!(Tool::parse("ticket_transition", &json!({ "ticket": "a", "state": "done" })).is_err());
        assert!(Tool::parse("ticket_delete", &json!({})).is_err());
        for name in TOOL_NAMES {
            assert!(is_ticket_tool(name));
        }
        assert!(!is_ticket_tool("read_notes"));
    }

    #[test]
    fn failures_have_stable_codes() {
        let stale = Failure::from(TicketError::Stale { current: 4 });
        assert_eq!((stale.status, stale.code), (409, "stale_version"));
        assert_eq!(stale.body()["error"]["current_version"], 4);
        let guard = Failure::from(TicketError::CloseGuard(vec![Blocker::UnansweredQuestion]));
        assert_eq!(guard.body()["error"]["blockers"][0]["kind"], "unanswered_question");
        // Outside the perimeter reads as missing.
        assert_eq!(Failure::from(TicketError::OutsidePerimeter).status, 404);
    }
}
