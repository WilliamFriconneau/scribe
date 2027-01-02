// SPDX-License-Identifier: AGPL-3.0-only
//! Native tickets of the bots module (#216): the existing cards, seen through a space subtree.
//!
//! A ticket is a card. The card tables keep the title, the body, the lease
//! (`card_claims`), the comments (`card_comments`) and the append-only journal
//! (`card_history`); `ticket_meta` adds the little a card has no column for. So the
//! card board, the card tools and the previous version of the server see the same rows.
//!
//! ## States
//!
//! The six ticket states map onto the four card states plus the `hold` of the
//! metadata, which the `cards` table cannot hold (its CHECK constraint is fixed):
//!
//! | Ticket        | `cards.state`  | `hold`      | `cards.blocked_reason`      |
//! |---------------|----------------|-------------|-----------------------------|
//! | `open`        | `a_faire`      |             |                             |
//! | `in_progress` | `en_cours`     |             |                             |
//! | `waiting`     | `a_faire`      | `waiting`   | "Waiting on: ..." (so the card views show it blocked) |
//! | `needs_you`   | `a_faire`      | `needs_you` | the question                |
//! | `needs_review`| `a_controler`  |             |                             |
//! | `done`        | `fait`         |             |                             |
//!
//! A card that has no metadata row is a ticket at version 0; a card blocked by the card
//! tools reads as `waiting`.
//!
//! ## Rules
//!
//! - Every operation receives the `scope`: the names of the spaces the caller may touch
//!   (the server computes it with the same perimeter check as the chat). It is checked
//!   inside the transaction that reads the ticket, so a ticket outside is never changed.
//! - Every change of state carries the version the caller saw; a stale one is refused
//!   with [`TicketError::Stale`]. Claim and release take it as an option because the lease
//!   is already the arbiter; comments do not move the version.
//! - A claim is a lease ([`LEASE_SECONDS`]). One holder at a time, the same holder renews,
//!   an expired lease is released by [`Store::ticket_reap`], which every operation runs first.
//! - A ticket cannot be closed with an open child or an unanswered question.
//! - Every change is a row of `card_history`, which cannot be rewritten.
//!
//! Payloads are bounded (title, body, comments, question, number of comments) so the
//! tables stay small (#250).

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::Serialize;
use serde_json::{json, Value};

use crate::cards::{insert_card, record, NewCard, CLAIM_SECONDS};
use crate::error::Error;
use crate::store::{hash_key, Store};

/// Length of a lease, in seconds.
pub const LEASE_SECONDS: i64 = CLAIM_SECONDS;
pub const TITLE_MAX: usize = 240;
pub const BODY_MAX: usize = 4000;
pub const COMMENT_MAX: usize = 600;
pub const QUESTION_MAX: usize = 600;
/// Comments kept on one ticket: a bot in a loop cannot grow the table without end.
pub const COMMENTS_PER_TICKET: i64 = 500;
/// Tickets waited on by one ticket.
pub const WAITING_ON_MAX: usize = 5;
/// Comments returned with a ticket in a list, and in a detail.
pub const LIST_COMMENTS: usize = 5;
pub const DETAIL_COMMENTS: usize = 50;
pub const DETAIL_JOURNAL: usize = 100;
pub const LIST_MAX: usize = 200;

/// The state of a ticket.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TicketState {
    Open,
    InProgress,
    Waiting,
    NeedsYou,
    NeedsReview,
    Done,
}

impl TicketState {
    pub const ALL: [TicketState; 6] = [
        TicketState::Open,
        TicketState::InProgress,
        TicketState::Waiting,
        TicketState::NeedsYou,
        TicketState::NeedsReview,
        TicketState::Done,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            TicketState::Open => "open",
            TicketState::InProgress => "in_progress",
            TicketState::Waiting => "waiting",
            TicketState::NeedsYou => "needs_you",
            TicketState::NeedsReview => "needs_review",
            TicketState::Done => "done",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == value)
    }

    /// The card state this ticket state is stored as.
    pub fn card_state(self) -> &'static str {
        match self {
            TicketState::Open | TicketState::Waiting | TicketState::NeedsYou => "a_faire",
            TicketState::InProgress => "en_cours",
            TicketState::NeedsReview => "a_controler",
            TicketState::Done => "fait",
        }
    }

    fn hold(self) -> Option<&'static str> {
        match self {
            TicketState::Waiting => Some("waiting"),
            TicketState::NeedsYou => Some("needs_you"),
            _ => None,
        }
    }

    /// The ticket state of a card.
    pub fn of_card(card_state: &str, hold: Option<&str>, blocked: bool) -> Self {
        match (card_state, hold) {
            ("fait", _) => TicketState::Done,
            ("a_controler", _) => TicketState::NeedsReview,
            (_, Some("needs_you")) => TicketState::NeedsYou,
            (_, Some("waiting")) => TicketState::Waiting,
            // A card blocked by the card tools has no hold: it waits.
            (_, _) if blocked => TicketState::Waiting,
            ("en_cours", _) => TicketState::InProgress,
            _ => TicketState::Open,
        }
    }
}

/// Whether a ticket may move from one state to another. Pure: the guards that need the
/// database (open child, unanswered question, lease, version) are checked by the operations.
///
/// Any state reaches any other, except that a done ticket can only be reopened.
pub fn transition_allowed(from: TicketState, to: TicketState) -> bool {
    match (from, to) {
        (a, b) if a == b => false,
        (TicketState::Done, to) => to == TicketState::Open,
        _ => true,
    }
}

/// What stops a ticket from being closed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Blocker {
    OpenChild { id: String, title: String },
    UnansweredQuestion,
}

/// The close guard, pure: the open children and whether a question is unanswered.
pub fn close_guard(open_children: &[(String, String)], unanswered_question: bool) -> Result<(), Vec<Blocker>> {
    let mut blockers: Vec<Blocker> = open_children
        .iter()
        .map(|(id, title)| Blocker::OpenChild { id: id.clone(), title: title.clone() })
        .collect();
    if unanswered_question {
        blockers.push(Blocker::UnansweredQuestion);
    }
    if blockers.is_empty() {
        Ok(())
    } else {
        Err(blockers)
    }
}

/// Who acts. The identity is what the lease and the journal record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Actor {
    /// The person of the account.
    Person(String),
    /// The bot of a space.
    Bot(String),
}

impl Actor {
    pub fn identity(&self) -> String {
        match self {
            Actor::Person(name) => name.clone(),
            Actor::Bot(space) => format!("bot:{space}"),
        }
    }

    pub fn is_person(&self) -> bool {
        matches!(self, Actor::Person(_))
    }
}

/// Why an operation was refused.
#[derive(Debug)]
pub enum TicketError {
    /// No such ticket (or removed).
    NotFound,
    /// The ticket or the space is outside the scope of the caller.
    OutsidePerimeter,
    /// The caller saw another version.
    Stale { current: i64 },
    /// Another holder has the lease.
    Held { holder: String, expires_at: i64 },
    /// The caller does not hold the ticket.
    NotHolder,
    BadTransition { from: TicketState, to: TicketState },
    CloseGuard(Vec<Blocker>),
    Invalid { field: &'static str, message: String },
    Store(Error),
}

impl From<rusqlite::Error> for TicketError {
    fn from(error: rusqlite::Error) -> Self {
        TicketError::Store(error.into())
    }
}

impl From<Error> for TicketError {
    fn from(error: Error) -> Self {
        TicketError::Store(error)
    }
}

fn invalid(field: &'static str, message: impl Into<String>) -> TicketError {
    TicketError::Invalid { field, message: message.into() }
}

type Outcome<T> = std::result::Result<T, TicketError>;

#[derive(Clone, Debug, Serialize)]
pub struct Holder {
    pub actor: String,
    pub expires_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Waited {
    pub id: String,
    pub title: String,
    pub state: TicketState,
}

#[derive(Clone, Debug, Serialize)]
pub struct Comment {
    pub author: String,
    pub text: String,
    pub at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Ticket {
    pub id: String,
    pub space: String,
    pub title: String,
    pub body: String,
    pub state: TicketState,
    pub version: i64,
    pub holder: Option<Holder>,
    pub parent: Option<String>,
    pub waiting_on: Vec<Waited>,
    pub question: Option<String>,
    pub open_children: usize,
    pub comments_count: usize,
    /// The last comments, oldest first.
    pub comments: Vec<Comment>,
    pub result: Option<String>,
    /// Who created it (`person:<account>` or `bot:<space>`), when known.
    pub author: Option<String>,
    /// 0 is an ordinary ticket; above 0 it is on the shared todo of its domain (see `org`).
    pub priority: i64,
    /// Optional period of the ticket, as `YYYY-MM-DD` dates (UTC days).
    pub start_date: Option<String>,
    pub due_date: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The few fields of a ticket that the shared todo of a domain shows: no body, no comments.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Flagged {
    pub id: String,
    pub space: String,
    pub title: String,
    pub state: TicketState,
    pub priority: i64,
    /// The holder of the live lease, if any.
    pub claimed_by: Option<String>,
    /// Who created it, when known.
    pub author: Option<String>,
    pub created_at: i64,
}

/// Highest priority a ticket can carry.
pub const PRIORITY_MAX: i64 = 9;

#[derive(Clone, Debug, Serialize)]
pub struct JournalEntry {
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub detail: Value,
}

#[derive(Clone, Debug, Serialize)]
pub struct TicketDetail {
    pub ticket: Ticket,
    pub journal: Vec<JournalEntry>,
}

/// What a transition may carry besides the target state.
#[derive(Clone, Debug, Default)]
pub struct Extras<'a> {
    /// `needs_you`: the question for the person.
    pub question: Option<&'a str>,
    /// `waiting`: the tickets waited on.
    pub waiting_on: &'a [String],
    /// `done`: a short note of what was done.
    pub result: Option<&'a str>,
}

/// Changes to the optional period of a ticket. `None` leaves the field as it is; `Some(None)`
/// clears it; `Some(Some(date))` sets it to a `YYYY-MM-DD` date.
#[derive(Clone, Copy, Debug, Default)]
pub struct Dates<'a> {
    pub start: Option<Option<&'a str>>,
    pub due: Option<Option<&'a str>>,
}

struct Raw {
    id: String,
    space: String,
    title: String,
    body: String,
    card_state: String,
    blocked: Option<String>,
    result: Option<String>,
    created_at: i64,
    updated_at: i64,
    version: i64,
    hold: Option<String>,
    question: Option<String>,
    parent: Option<String>,
    waits_on: String,
    holder: Option<Holder>,
    created_by: Option<String>,
    priority: i64,
    start_date: Option<String>,
    due_date: Option<String>,
}

impl Raw {
    fn state(&self) -> TicketState {
        TicketState::of_card(&self.card_state, self.hold.as_deref(), self.blocked.is_some())
    }
}

const SELECT: &str = "SELECT c.id, c.space, c.title, c.body, c.state, c.blocked_reason, c.result,
        c.created_at, c.updated_at, COALESCE(m.version, 0), m.hold, m.question, m.parent_id,
        COALESCE(m.waits_on, '[]'), k.agent, k.expires_at, m.created_by, c.priority,
        m.start_date, m.due_date
    FROM cards c
    LEFT JOIN ticket_meta m ON m.card_id = c.id
    LEFT JOIN card_claims k ON k.card_id = c.id AND k.expires_at > ?3 ";

fn raw_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Raw> {
    let holder = match (row.get::<_, Option<String>>(14)?, row.get::<_, Option<i64>>(15)?) {
        (Some(actor), Some(expires_at)) => Some(Holder { actor, expires_at }),
        _ => None,
    };
    Ok(Raw {
        id: row.get(0)?,
        space: row.get(1)?,
        title: row.get(2)?,
        body: row.get(3)?,
        card_state: row.get(4)?,
        blocked: row.get(5)?,
        result: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
        version: row.get(9)?,
        hold: row.get(10)?,
        question: row.get(11)?,
        parent: row.get(12)?,
        waits_on: row.get(13)?,
        holder,
        created_by: row.get(16)?,
        priority: row.get(17)?,
        start_date: row.get(18)?,
        due_date: row.get(19)?,
    })
}

fn in_scope(scope: &[String], space: &str) -> bool {
    scope.iter().any(|name| name == space)
}

fn scope_json(scope: &[String]) -> String {
    serde_json::to_string(scope).unwrap_or_else(|_| "[]".into())
}

/// Reads a ticket inside the scope. A missing one and one outside are told apart so the
/// caller can journal the second, and answer the same thing to both.
fn load(conn: &Connection, account: &str, scope: &[String], id: &str, now: i64) -> Outcome<Raw> {
    let raw = conn
        .query_row(
            &format!("{SELECT} WHERE c.account = ?1 AND c.id = ?2 AND c.retired_reason IS NULL"),
            params![account, id, now],
            raw_row,
        )
        .optional()?
        .ok_or(TicketError::NotFound)?;
    if !in_scope(scope, &raw.space) {
        return Err(TicketError::OutsidePerimeter);
    }
    Ok(raw)
}

fn comments_of(conn: &Connection, account: &str, id: &str, limit: usize) -> Outcome<Vec<Comment>> {
    let mut statement = conn.prepare(
        "SELECT author, body, at FROM (
            SELECT id, author, body, at FROM card_comments
            WHERE account = ?1 AND card_id = ?2 ORDER BY id DESC LIMIT ?3
         ) ORDER BY id",
    )?;
    let rows = statement
        .query_map(params![account, id, limit as i64], |row| {
            Ok(Comment { author: row.get(0)?, text: row.get(1)?, at: row.get(2)? })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn open_children_of(conn: &Connection, account: &str, id: &str) -> Outcome<Vec<(String, String)>> {
    let mut statement = conn.prepare(
        "SELECT c.id, c.title FROM ticket_meta m JOIN cards c ON c.id = m.card_id
         WHERE m.account = ?1 AND m.parent_id = ?2 AND c.state <> 'fait' AND c.retired_reason IS NULL
         ORDER BY c.created_at, c.id",
    )?;
    let rows = statement
        .query_map(params![account, id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn waited_of(conn: &Connection, account: &str, id: &str) -> Outcome<Vec<Waited>> {
    let mut statement = conn.prepare(
        "SELECT o.id, o.title, o.state, m.hold, o.blocked_reason FROM card_deps d
         JOIN cards o ON o.id = d.depends_on LEFT JOIN ticket_meta m ON m.card_id = o.id
         WHERE d.account = ?1 AND d.card_id = ?2 AND o.retired_reason IS NULL
         ORDER BY o.created_at, o.id",
    )?;
    let rows = statement
        .query_map(params![account, id], |row| {
            let state: String = row.get(2)?;
            let hold: Option<String> = row.get(3)?;
            let blocked: Option<String> = row.get(4)?;
            Ok(Waited {
                id: row.get(0)?,
                title: row.get(1)?,
                state: TicketState::of_card(&state, hold.as_deref(), blocked.is_some()),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn build(conn: &Connection, account: &str, raw: Raw, comments: usize) -> Outcome<Ticket> {
    let state = raw.state();
    let comments_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM card_comments WHERE account = ?1 AND card_id = ?2",
        params![account, raw.id],
        |row| row.get(0),
    )?;
    let waiting_on = if state == TicketState::Waiting { waited_of(conn, account, &raw.id)? } else { Vec::new() };
    Ok(Ticket {
        open_children: open_children_of(conn, account, &raw.id)?.len(),
        comments: comments_of(conn, account, &raw.id, comments)?,
        comments_count: comments_count as usize,
        waiting_on,
        question: if state == TicketState::NeedsYou { raw.question.clone().or(raw.blocked.clone()) } else { None },
        state,
        id: raw.id,
        space: raw.space,
        title: raw.title,
        body: raw.body,
        version: raw.version,
        holder: raw.holder,
        parent: raw.parent,
        result: raw.result,
        author: raw.created_by,
        priority: raw.priority,
        start_date: raw.start_date,
        due_date: raw.due_date,
        created_at: raw.created_at,
        updated_at: raw.updated_at,
    })
}

fn expect_version(raw: &Raw, expected: Option<i64>) -> Outcome<()> {
    match expected {
        Some(version) if version != raw.version => Err(TicketError::Stale { current: raw.version }),
        _ => Ok(()),
    }
}

/// Writes the metadata of a card at a new version, creating the row for a card that has none.
fn save_meta(
    tx: &Transaction<'_>,
    account: &str,
    id: &str,
    version: i64,
    hold: Option<&str>,
    question: Option<&str>,
    waits_on: &[String],
) -> Outcome<()> {
    tx.execute(
        "INSERT INTO ticket_meta (card_id, account, version, hold, question, waits_on)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(card_id) DO UPDATE SET version = excluded.version, hold = excluded.hold,
            question = excluded.question, waits_on = excluded.waits_on",
        params![id, account, version, hold, question, serde_json::to_string(waits_on).unwrap_or_else(|_| "[]".into())],
    )?;
    Ok(())
}

fn waits_of(raw: &Raw) -> Vec<String> {
    serde_json::from_str(&raw.waits_on).unwrap_or_default()
}

/// Takes the lease for `holder`, or renews it. Refuses when another holder has it.
fn take_lease(tx: &Transaction<'_>, account: &str, id: &str, holder: &str, now: i64) -> Outcome<()> {
    let token = uuid::Uuid::new_v4().simple().to_string();
    let won = tx.execute(
        "INSERT INTO card_claims (card_id, account, agent, token_hash, claimed_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(card_id) DO UPDATE SET
            agent = excluded.agent, token_hash = excluded.token_hash,
            claimed_at = excluded.claimed_at, expires_at = excluded.expires_at
         WHERE card_claims.expires_at <= excluded.claimed_at OR card_claims.agent = excluded.agent",
        params![id, account, holder, hash_key(&token), now, now + LEASE_SECONDS],
    )?;
    if won == 0 {
        let held = tx
            .query_row("SELECT agent, expires_at FROM card_claims WHERE card_id = ?1", params![id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .optional()?;
        return Err(match held {
            Some((holder, expires_at)) => TicketError::Held { holder, expires_at },
            None => invalid("claim", "the claim was refused"),
        });
    }
    Ok(())
}

fn set_card(
    tx: &Transaction<'_>,
    id: &str,
    state: TicketState,
    blocked: Option<&str>,
    result: Option<&str>,
    now: i64,
) -> Outcome<()> {
    tx.execute(
        "UPDATE cards SET state = ?2, blocked_reason = ?3, result = COALESCE(?4, result), updated_at = ?5
         WHERE id = ?1",
        params![id, state.card_state(), blocked, result, now],
    )?;
    Ok(())
}

fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn text_of(value: &str, field: &'static str, max: usize) -> Outcome<String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(invalid(field, format!("{field} is required")));
    }
    if value.chars().count() > max {
        return Err(invalid(field, format!("{field} is too long (max {max} characters)")));
    }
    Ok(value.to_string())
}

/// Whether `value` is a real calendar date written `YYYY-MM-DD`.
fn is_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let digits = |range: std::ops::Range<usize>| -> Option<u32> {
        let part = value.get(range)?;
        if part.bytes().any(|b| !b.is_ascii_digit()) {
            return None;
        }
        part.parse::<u32>().ok()
    };
    let (Some(year), Some(month), Some(day)) = (digits(0..4), digits(5..7), digits(8..10)) else {
        return false;
    };
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return false,
    };
    year >= 1 && (1..=days).contains(&day)
}

/// Reads an optional date argument: absent leaves it, null or an empty string clears it.
fn date_of<'a>(field: &'static str, value: Option<Option<&'a str>>) -> Outcome<Option<Option<&'a str>>> {
    match value {
        None => Ok(None),
        Some(None) => Ok(Some(None)),
        Some(Some(text)) if text.trim().is_empty() => Ok(Some(None)),
        Some(Some(text)) if is_date(text.trim()) => Ok(Some(Some(text.trim()))),
        Some(Some(_)) => Err(invalid(field, format!("{field} must be a date written YYYY-MM-DD"))),
    }
}

impl Store {
    /// Releases the leases that ran out: the ticket goes back to `open`, at a new version,
    /// and the journal says so. Cards that are not tickets (no metadata) keep their own rules.
    pub fn ticket_reap(&self, account: &str, now: i64) -> Outcome<usize> {
        let expired: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM card_claims k JOIN ticket_meta m ON m.card_id = k.card_id
             WHERE k.account = ?1 AND k.expires_at <= ?2",
            params![account, now],
            |row| row.get(0),
        )?;
        if expired == 0 {
            return Ok(0);
        }
        let tx = self.card_tx()?;
        let rows: Vec<(String, String, i64)> = tx
            .prepare(
                "SELECT k.card_id, k.agent, m.version FROM card_claims k
                 JOIN ticket_meta m ON m.card_id = k.card_id
                 WHERE k.account = ?1 AND k.expires_at <= ?2",
            )?
            .query_map(params![account, now], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, holder, version) in &rows {
            tx.execute("DELETE FROM card_claims WHERE card_id = ?1", params![id])?;
            let moved = tx.execute(
                "UPDATE cards SET state = 'a_faire', updated_at = ?2 WHERE id = ?1 AND state = 'en_cours'",
                params![id, now],
            )?;
            if moved == 1 {
                tx.execute("UPDATE ticket_meta SET version = version + 1 WHERE card_id = ?1", params![id])?;
                record(
                    &tx,
                    account,
                    id,
                    now,
                    "system",
                    "ticket_moved",
                    json!({ "from": "in_progress", "to": "open", "version": version + 1, "reason": "lease_expired", "holder": holder }),
                )?;
            } else {
                record(&tx, account, id, now, "system", "released", json!({ "reason": "lease_expired", "holder": holder }))?;
            }
        }
        tx.commit()?;
        Ok(rows.len())
    }

    /// Creates a ticket in `space` (which must be in the scope).
    #[allow(clippy::too_many_arguments)]
    pub fn ticket_create(
        &self,
        account: &str,
        scope: &[String],
        space: &str,
        title: &str,
        body: &str,
        parent: Option<&str>,
        actor: &Actor,
        now: i64,
    ) -> Outcome<Ticket> {
        self.ticket_create_with(account, scope, space, title, body, parent, 0, actor, now)
    }

    /// Same as [`Store::ticket_create`] with a priority (0 to [`PRIORITY_MAX`]). The creator is
    /// recorded as the author of the ticket.
    #[allow(clippy::too_many_arguments)]
    pub fn ticket_create_with(
        &self,
        account: &str,
        scope: &[String],
        space: &str,
        title: &str,
        body: &str,
        parent: Option<&str>,
        priority: i64,
        actor: &Actor,
        now: i64,
    ) -> Outcome<Ticket> {
        self.ticket_create_dated(account, scope, space, title, body, parent, priority, Dates::default(), actor, now)
    }

    /// Same as [`Store::ticket_create_with`] with an optional period (start and due dates).
    #[allow(clippy::too_many_arguments)]
    pub fn ticket_create_dated(
        &self,
        account: &str,
        scope: &[String],
        space: &str,
        title: &str,
        body: &str,
        parent: Option<&str>,
        priority: i64,
        dates: Dates<'_>,
        actor: &Actor,
        now: i64,
    ) -> Outcome<Ticket> {
        if !(0..=PRIORITY_MAX).contains(&priority) {
            return Err(invalid("priority", format!("priority is between 0 and {PRIORITY_MAX}")));
        }
        if !in_scope(scope, space) {
            return Err(TicketError::OutsidePerimeter);
        }
        let title = text_of(title, "title", TITLE_MAX)?;
        if body.len() > BODY_MAX {
            return Err(invalid("body", format!("body is too long (max {BODY_MAX} bytes)")));
        }
        let start = date_of("start_date", dates.start)?.flatten();
        let due = date_of("due_date", dates.due)?.flatten();
        if let (Some(start), Some(due)) = (start, due) {
            if due < start {
                return Err(invalid("due_date", "due_date must be on or after start_date"));
            }
        }
        let identity = actor.identity();
        let tx = self.card_tx()?;
        if let Some(parent) = parent {
            let parent = load(&tx, account, scope, parent, now).map_err(|error| match error {
                TicketError::NotFound => invalid("parent", "unknown parent ticket"),
                other => other,
            })?;
            if parent.state() == TicketState::Done {
                return Err(invalid("parent", "the parent ticket is done: reopen it first"));
            }
        }
        let new = NewCard { space, title: &title, body, priority, ..Default::default() };
        let id = insert_card(&tx, account, space, &title, &new, now)?;
        tx.execute(
            "INSERT INTO ticket_meta (card_id, account, version, parent_id, created_by, start_date, due_date) VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6)",
            params![id, account, parent, identity, start, due],
        )?;
        record(&tx, account, &id, now, &identity, "created", json!({ "space": space, "title": clip(&title, 80), "parent": parent, "start_date": start, "due_date": due }))?;
        let raw = load(&tx, account, scope, &id, now)?;
        let ticket = build(&tx, account, raw, LIST_COMMENTS)?;
        tx.commit()?;
        Ok(ticket)
    }

    /// The tickets of the scope (or of one space of it), open first. Comments are the last few.
    pub fn tickets_in(
        &self,
        account: &str,
        scope: &[String],
        space: Option<&str>,
        include_done: bool,
        limit: usize,
        now: i64,
    ) -> Outcome<Vec<Ticket>> {
        if let Some(space) = space {
            if !in_scope(scope, space) {
                return Err(TicketError::OutsidePerimeter);
            }
        }
        self.ticket_reap(account, now)?;
        let limit = limit.clamp(1, LIST_MAX) as i64;
        let conn = self.conn();
        let mut statement = conn.prepare(&format!(
            "{SELECT} WHERE c.account = ?1 AND c.retired_reason IS NULL
               AND c.space IN (SELECT value FROM json_each(?2))
               AND (?4 = 1 OR c.state <> 'fait') AND (?5 IS NULL OR c.space = ?5)
             ORDER BY (c.state = 'fait'), c.space, c.rank, c.id LIMIT ?6"
        ))?;
        let raws = statement
            .query_map(params![account, scope_json(scope), now, include_done as i64, space, limit], raw_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        raws.into_iter().map(|raw| build(conn, account, raw, LIST_COMMENTS)).collect()
    }

    /// Changes the title, the body or the priority of a ticket of the scope (the version moves,
    /// the journal says what changed). Nothing else changes: the state has its own operation.
    #[allow(clippy::too_many_arguments)]
    pub fn ticket_update(
        &self,
        account: &str,
        scope: &[String],
        id: &str,
        title: Option<&str>,
        body: Option<&str>,
        priority: Option<i64>,
        dates: Dates<'_>,
        expected: Option<i64>,
        actor: &Actor,
        now: i64,
    ) -> Outcome<Ticket> {
        if title.is_none() && body.is_none() && priority.is_none() && dates.start.is_none() && dates.due.is_none() {
            return Err(invalid("title", "nothing to change"));
        }
        let title = title.map(|t| text_of(t, "title", TITLE_MAX)).transpose()?;
        if body.is_some_and(|b| b.len() > BODY_MAX) {
            return Err(invalid("body", format!("body is too long (max {BODY_MAX} bytes)")));
        }
        if priority.is_some_and(|p| !(0..=PRIORITY_MAX).contains(&p)) {
            return Err(invalid("priority", format!("priority is between 0 and {PRIORITY_MAX}")));
        }
        let start = date_of("start_date", dates.start)?;
        let due = date_of("due_date", dates.due)?;
        let identity = actor.identity();
        let tx = self.card_tx()?;
        let raw = load(&tx, account, scope, id, now)?;
        expect_version(&raw, expected)?;
        let final_start = start.unwrap_or(raw.start_date.as_deref());
        let final_due = due.unwrap_or(raw.due_date.as_deref());
        if let (Some(start), Some(due)) = (final_start, final_due) {
            if due < start {
                return Err(invalid("due_date", "due_date must be on or after start_date"));
            }
        }
        let version = raw.version + 1;
        tx.execute(
            "UPDATE cards SET title = COALESCE(?2, title), body = COALESCE(?3, body),
                priority = COALESCE(?4, priority), updated_at = ?5 WHERE id = ?1",
            params![id, title, body, priority, now],
        )?;
        save_meta(&tx, account, id, version, raw.hold.as_deref(), raw.question.as_deref(), &waits_of(&raw))?;
        if start.is_some() || due.is_some() {
            tx.execute(
                "UPDATE ticket_meta SET start_date = ?2, due_date = ?3 WHERE card_id = ?1",
                params![id, final_start, final_due],
            )?;
        }
        record(
            &tx,
            account,
            id,
            now,
            &identity,
            "ticket_updated",
            json!({
                "version": version,
                "title": title.is_some(),
                "body": body.is_some(),
                "priority": priority,
                "start_date": start.map(|value| value),
                "due_date": due.map(|value| value),
            }),
        )?;
        let raw = load(&tx, account, scope, id, now)?;
        let ticket = build(&tx, account, raw, LIST_COMMENTS)?;
        tx.commit()?;
        Ok(ticket)
    }

    /// The unfinished tickets of the scope that carry a priority above 0, most important first
    /// (priority, then age). Only the fields of [`Flagged`]: this is what the shared todo of a
    /// domain shows, never a body or a comment.
    pub fn tickets_flagged(&self, account: &str, scope: &[String], limit: usize, now: i64) -> Outcome<Vec<Flagged>> {
        let limit = limit.clamp(1, LIST_MAX) as i64;
        let conn = self.conn();
        let mut statement = conn.prepare(&format!(
            "{SELECT} WHERE c.account = ?1 AND c.retired_reason IS NULL AND c.state <> 'fait' AND c.priority > 0
               AND c.space IN (SELECT value FROM json_each(?2))
             ORDER BY c.priority DESC, c.created_at, c.id LIMIT ?4"
        ))?;
        let raws = statement
            .query_map(params![account, scope_json(scope), now, limit], raw_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(raws
            .into_iter()
            .map(|raw| Flagged {
                state: raw.state(),
                claimed_by: raw.holder.as_ref().map(|h| h.actor.clone()),
                author: raw.created_by,
                id: raw.id,
                space: raw.space,
                title: raw.title,
                priority: raw.priority,
                created_at: raw.created_at,
            })
            .collect())
    }

    /// One ticket with its comments and its journal.
    pub fn ticket_get(&self, account: &str, scope: &[String], id: &str, now: i64) -> Outcome<TicketDetail> {
        self.ticket_reap(account, now)?;
        let conn = self.conn();
        let raw = load(conn, account, scope, id, now)?;
        let ticket = build(conn, account, raw, DETAIL_COMMENTS)?;
        let mut statement = conn.prepare(
            "SELECT at, actor, action, detail FROM (
                SELECT id, at, actor, action, detail FROM card_history
                WHERE account = ?1 AND card_id = ?2 ORDER BY id DESC LIMIT ?3
             ) ORDER BY id",
        )?;
        let journal = statement
            .query_map(params![account, id, DETAIL_JOURNAL as i64], |row| {
                let detail: String = row.get(3)?;
                Ok(JournalEntry {
                    at: row.get(0)?,
                    actor: row.get(1)?,
                    action: row.get(2)?,
                    detail: serde_json::from_str(&detail).unwrap_or(Value::Null),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(TicketDetail { ticket, journal })
    }

    /// The number of unfinished tickets per space, for the whole account.
    pub fn ticket_open_counts(&self, account: &str) -> Outcome<std::collections::BTreeMap<String, usize>> {
        let mut statement = self.conn().prepare(
            "SELECT space, COUNT(*) FROM cards
             WHERE account = ?1 AND retired_reason IS NULL AND state <> 'fait' GROUP BY space",
        )?;
        let rows = statement
            .query_map(params![account], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as usize)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Adds a comment. A comment of the person on a ticket that needs them answers the
    /// question: the ticket is open again.
    #[allow(clippy::too_many_arguments)]
    pub fn ticket_comment(
        &self,
        account: &str,
        scope: &[String],
        id: &str,
        actor: &Actor,
        text: &str,
        expected: Option<i64>,
        now: i64,
    ) -> Outcome<Ticket> {
        let text = text_of(text, "text", COMMENT_MAX)?;
        self.ticket_reap(account, now)?;
        let identity = actor.identity();
        let tx = self.card_tx()?;
        let raw = load(&tx, account, scope, id, now)?;
        expect_version(&raw, expected)?;
        let count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM card_comments WHERE account = ?1 AND card_id = ?2",
            params![account, id],
            |row| row.get(0),
        )?;
        if count >= COMMENTS_PER_TICKET {
            return Err(invalid("text", "this ticket has too many comments"));
        }
        tx.execute(
            "INSERT INTO card_comments (account, card_id, at, author, body) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![account, id, now, identity, text],
        )?;
        tx.execute("UPDATE cards SET updated_at = ?2 WHERE id = ?1", params![id, now])?;
        record(&tx, account, id, now, &identity, "commented", json!({}))?;
        if actor.is_person() && raw.state() == TicketState::NeedsYou {
            let version = raw.version + 1;
            set_card(&tx, id, TicketState::Open, None, None, now)?;
            save_meta(&tx, account, id, version, None, None, &[])?;
            record(
                &tx,
                account,
                id,
                now,
                &identity,
                "ticket_moved",
                json!({ "from": "needs_you", "to": "open", "version": version, "reason": "answered" }),
            )?;
        }
        let raw = load(&tx, account, scope, id, now)?;
        let ticket = build(&tx, account, raw, LIST_COMMENTS)?;
        tx.commit()?;
        Ok(ticket)
    }

    /// Claims a ticket for `actor`, or renews the lease the actor already holds.
    pub fn ticket_claim(
        &self,
        account: &str,
        scope: &[String],
        id: &str,
        actor: &Actor,
        expected: Option<i64>,
        now: i64,
    ) -> Outcome<Ticket> {
        self.ticket_reap(account, now)?;
        let identity = actor.identity();
        let tx = self.card_tx()?;
        let raw = load(&tx, account, scope, id, now)?;
        expect_version(&raw, expected)?;
        let state = raw.state();
        let renewing = raw.holder.as_ref().is_some_and(|holder| holder.actor == identity);
        if let Some(holder) = raw.holder.as_ref().filter(|_| !renewing) {
            return Err(TicketError::Held { holder: holder.actor.clone(), expires_at: holder.expires_at });
        }
        if !matches!(state, TicketState::Open | TicketState::InProgress) {
            return Err(TicketError::BadTransition { from: state, to: TicketState::InProgress });
        }
        take_lease(&tx, account, id, &identity, now)?;
        if renewing {
            // A renewal changes neither the state nor the version.
            tx.commit()?;
            return self.ticket_read(account, scope, id, now);
        }
        let version = raw.version + 1;
        set_card(&tx, id, TicketState::InProgress, None, None, now)?;
        save_meta(&tx, account, id, version, None, None, &[])?;
        record(&tx, account, id, now, &identity, "claimed", json!({ "lease_seconds": LEASE_SECONDS }))?;
        record(
            &tx,
            account,
            id,
            now,
            &identity,
            "ticket_moved",
            json!({ "from": state.as_str(), "to": "in_progress", "version": version }),
        )?;
        tx.commit()?;
        self.ticket_read(account, scope, id, now)
    }

    /// Gives the ticket back. The holder releases its own; the person can take any back.
    pub fn ticket_release(
        &self,
        account: &str,
        scope: &[String],
        id: &str,
        actor: &Actor,
        expected: Option<i64>,
        now: i64,
    ) -> Outcome<Ticket> {
        self.ticket_reap(account, now)?;
        let identity = actor.identity();
        let tx = self.card_tx()?;
        let raw = load(&tx, account, scope, id, now)?;
        expect_version(&raw, expected)?;
        let Some(holder) = raw.holder.clone() else {
            return Err(TicketError::NotHolder);
        };
        if holder.actor != identity && !actor.is_person() {
            return Err(TicketError::Held { holder: holder.actor, expires_at: holder.expires_at });
        }
        tx.execute("DELETE FROM card_claims WHERE card_id = ?1", params![id])?;
        let version = raw.version + 1;
        let state = raw.state();
        if state == TicketState::InProgress {
            set_card(&tx, id, TicketState::Open, None, None, now)?;
        }
        save_meta(&tx, account, id, version, raw.hold.as_deref(), raw.question.as_deref(), &waits_of(&raw))?;
        record(&tx, account, id, now, &identity, "released", json!({ "holder": holder.actor }))?;
        if state == TicketState::InProgress {
            record(
                &tx,
                account,
                id,
                now,
                &identity,
                "ticket_moved",
                json!({ "from": "in_progress", "to": "open", "version": version }),
            )?;
        }
        tx.commit()?;
        self.ticket_read(account, scope, id, now)
    }

    /// Changes the state. `expected` is the version the caller saw.
    #[allow(clippy::too_many_arguments)]
    pub fn ticket_transition(
        &self,
        account: &str,
        scope: &[String],
        id: &str,
        to: TicketState,
        expected: i64,
        actor: &Actor,
        extras: &Extras<'_>,
        now: i64,
    ) -> Outcome<Ticket> {
        self.ticket_reap(account, now)?;
        let identity = actor.identity();
        let tx = self.card_tx()?;
        let raw = load(&tx, account, scope, id, now)?;
        expect_version(&raw, Some(expected))?;
        let from = raw.state();
        if !transition_allowed(from, to) {
            return Err(TicketError::BadTransition { from, to });
        }
        // A bot does not touch a ticket another holder has. The person always may: the lease drops.
        if let Some(holder) = raw.holder.as_ref().filter(|holder| holder.actor != identity && !actor.is_person()) {
            return Err(TicketError::Held { holder: holder.actor.clone(), expires_at: holder.expires_at });
        }
        let version = raw.version + 1;
        let previous_waits = waits_of(&raw);
        let mut waits: Vec<String> = Vec::new();
        let mut question: Option<String> = None;
        let mut blocked: Option<String> = None;
        let mut result: Option<String> = None;
        match to {
            TicketState::Open | TicketState::NeedsReview => {}
            TicketState::InProgress => {
                // Moving to in progress takes the lease, with the same rules as a claim.
                take_lease(&tx, account, id, &identity, now)?;
            }
            TicketState::Waiting => {
                waits = self.check_waiting_on(&tx, account, scope, id, extras.waiting_on, now)?;
                let titles: Vec<String> = waits
                    .iter()
                    .filter_map(|other| {
                        tx.query_row("SELECT title FROM cards WHERE id = ?1", params![other], |row| row.get::<_, String>(0)).ok()
                    })
                    .collect();
                blocked = Some(clip(&format!("Waiting on: {}", titles.join("; ")), QUESTION_MAX));
            }
            TicketState::NeedsYou => {
                let text = text_of(extras.question.unwrap_or(""), "question", QUESTION_MAX)?;
                blocked = Some(text.clone());
                question = Some(text);
            }
            TicketState::Done => {
                let children = open_children_of(&tx, account, id)?;
                close_guard(&children, from == TicketState::NeedsYou).map_err(TicketError::CloseGuard)?;
                if let Some(note) = extras.result {
                    result = Some(text_of(note, "result", COMMENT_MAX)?);
                }
            }
        }
        if to != TicketState::InProgress {
            tx.execute("DELETE FROM card_claims WHERE card_id = ?1", params![id])?;
        }
        for other in &previous_waits {
            tx.execute("DELETE FROM card_deps WHERE card_id = ?1 AND depends_on = ?2", params![id, other])?;
        }
        for other in &waits {
            tx.execute(
                "INSERT OR IGNORE INTO card_deps (account, card_id, depends_on) VALUES (?1, ?2, ?3)",
                params![account, id, other],
            )?;
        }
        set_card(&tx, id, to, blocked.as_deref(), result.as_deref(), now)?;
        save_meta(&tx, account, id, version, to.hold(), question.as_deref(), &waits)?;
        if let Some(text) = &question {
            tx.execute(
                "INSERT INTO card_comments (account, card_id, at, author, body) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![account, id, now, identity, format!("Question: {text}")],
            )?;
        }
        record(
            &tx,
            account,
            id,
            now,
            &identity,
            "ticket_moved",
            json!({ "from": from.as_str(), "to": to.as_str(), "version": version }),
        )?;
        if to == TicketState::Done {
            release_waiting(&tx, account, id, now)?;
        }
        tx.commit()?;
        self.ticket_read(account, scope, id, now)
    }

    fn check_waiting_on(
        &self,
        tx: &Transaction<'_>,
        account: &str,
        scope: &[String],
        id: &str,
        asked: &[String],
        now: i64,
    ) -> Outcome<Vec<String>> {
        let mut ids: Vec<String> = Vec::new();
        for other in asked {
            if !ids.contains(other) {
                ids.push(other.clone());
            }
        }
        if ids.is_empty() {
            return Err(invalid("waiting_on", "name the ticket this one waits on"));
        }
        if ids.len() > WAITING_ON_MAX {
            return Err(invalid("waiting_on", format!("at most {WAITING_ON_MAX} tickets")));
        }
        for other in &ids {
            if other == id {
                return Err(invalid("waiting_on", "a ticket cannot wait on itself"));
            }
            let found = load(tx, account, scope, other, now).map_err(|error| match error {
                TicketError::NotFound => invalid("waiting_on", "unknown ticket"),
                other => other,
            })?;
            if found.state() == TicketState::Done {
                return Err(invalid("waiting_on", "that ticket is already done"));
            }
            if waits_reach(tx, other, id)? {
                return Err(invalid("waiting_on", "that ticket already waits on this one"));
            }
        }
        Ok(ids)
    }

    /// The ticket as it is now.
    fn ticket_read(&self, account: &str, scope: &[String], id: &str, now: i64) -> Outcome<Ticket> {
        let raw = load(self.conn(), account, scope, id, now)?;
        build(self.conn(), account, raw, LIST_COMMENTS)
    }
}

/// Whether `from` waits, directly or not, on `target`: a wait that would close a loop.
fn waits_reach(conn: &Connection, from: &str, target: &str) -> Outcome<bool> {
    let reached: i64 = conn.query_row(
        "WITH RECURSIVE chain(id) AS (
            SELECT depends_on FROM card_deps WHERE card_id = ?1
            UNION
            SELECT d.depends_on FROM card_deps d JOIN chain c ON d.card_id = c.id
         ) SELECT COUNT(*) FROM chain WHERE id = ?2",
        params![from, target],
        |row| row.get(0),
    )?;
    Ok(reached > 0)
}

/// A ticket that was done frees the tickets that only waited for it and for nothing else open.
fn release_waiting(tx: &Transaction<'_>, account: &str, done: &str, now: i64) -> Outcome<()> {
    let freed: Vec<(String, i64)> = tx
        .prepare(
            "SELECT m.card_id, m.version FROM ticket_meta m
             WHERE m.account = ?1 AND m.hold = 'waiting'
               AND EXISTS (SELECT 1 FROM card_deps d WHERE d.card_id = m.card_id AND d.depends_on = ?2)
               AND NOT EXISTS (SELECT 1 FROM card_deps d JOIN cards o ON o.id = d.depends_on
                   WHERE d.card_id = m.card_id AND o.state <> 'fait' AND o.retired_reason IS NULL)",
        )?
        .query_map(params![account, done], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, version) in freed {
        set_card(tx, &id, TicketState::Open, None, None, now)?;
        save_meta(tx, account, &id, version + 1, None, None, &[])?;
        record(
            tx,
            account,
            &id,
            now,
            "system",
            "ticket_moved",
            json!({ "from": "waiting", "to": "open", "version": version + 1, "reason": "dependencies_done" }),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALICE: &str = "alice";

    fn scope(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn person() -> Actor {
        Actor::Person(ALICE.into())
    }

    fn bot(space: &str) -> Actor {
        Actor::Bot(space.into())
    }

    fn store() -> Store {
        Store::in_memory().unwrap()
    }

    fn make(store: &Store, space: &str, title: &str, now: i64) -> Ticket {
        store.ticket_create(ALICE, &scope(&[space]), space, title, "", None, &person(), now).unwrap()
    }

    #[test]
    fn the_state_machine_only_blocks_the_same_state_and_a_done_ticket() {
        for from in TicketState::ALL {
            for to in TicketState::ALL {
                let allowed = transition_allowed(from, to);
                match (from, to) {
                    (a, b) if a == b => assert!(!allowed, "{from:?} to itself"),
                    (TicketState::Done, TicketState::Open) => assert!(allowed),
                    (TicketState::Done, _) => assert!(!allowed, "done to {to:?}"),
                    _ => assert!(allowed, "{from:?} to {to:?}"),
                }
            }
        }
    }

    #[test]
    fn ticket_states_map_onto_card_states() {
        let cases = [
            (TicketState::Open, "a_faire"),
            (TicketState::InProgress, "en_cours"),
            (TicketState::Waiting, "a_faire"),
            (TicketState::NeedsYou, "a_faire"),
            (TicketState::NeedsReview, "a_controler"),
            (TicketState::Done, "fait"),
        ];
        for (state, card) in cases {
            assert_eq!(state.card_state(), card);
            assert_eq!(TicketState::parse(state.as_str()), Some(state));
            assert_eq!(TicketState::of_card(card, state.hold(), state == TicketState::Waiting), state, "{state:?}");
        }
        assert_eq!(TicketState::parse("blocked"), None);
        // A card blocked by the card tools reads as waiting.
        assert_eq!(TicketState::of_card("en_cours", None, true), TicketState::Waiting);
    }

    #[test]
    fn the_close_guard_names_what_blocks() {
        assert!(close_guard(&[], false).is_ok());
        let blockers = close_guard(&[("c1".into(), "Child".into())], true).unwrap_err();
        assert_eq!(
            blockers,
            vec![Blocker::OpenChild { id: "c1".into(), title: "Child".into() }, Blocker::UnansweredQuestion]
        );
    }

    #[test]
    fn a_stale_write_is_refused_and_a_good_one_moves_the_version() {
        let store = store();
        let s = scope(&["home"]);
        let ticket = make(&store, "home", "Fix the gate", 100);
        assert_eq!((ticket.state, ticket.version), (TicketState::Open, 1));
        let stale = store.ticket_transition(ALICE, &s, &ticket.id, TicketState::NeedsReview, 7, &person(), &Extras::default(), 101);
        assert!(matches!(stale, Err(TicketError::Stale { current: 1 })));
        let moved = store
            .ticket_transition(ALICE, &s, &ticket.id, TicketState::NeedsReview, 1, &person(), &Extras::default(), 102)
            .unwrap();
        assert_eq!((moved.state, moved.version), (TicketState::NeedsReview, 2));
        let again = store.ticket_transition(ALICE, &s, &ticket.id, TicketState::Done, 1, &person(), &Extras::default(), 103);
        assert!(matches!(again, Err(TicketError::Stale { current: 2 })));
        let same = store.ticket_transition(ALICE, &s, &ticket.id, TicketState::NeedsReview, 2, &person(), &Extras::default(), 104);
        assert!(matches!(same, Err(TicketError::BadTransition { .. })));
        // The legacy card view sees the same card in its own state.
        let card = store.card(ALICE, &ticket.id, 105).unwrap().unwrap();
        assert_eq!(card.state, crate::cards::CardState::ToCheck);
    }

    #[test]
    fn a_lease_is_held_renewed_released_and_expires() {
        let store = store();
        let s = scope(&["home"]);
        let ticket = make(&store, "home", "Mow", 100);
        let claimed = store.ticket_claim(ALICE, &s, &ticket.id, &bot("home"), Some(1), 100).unwrap();
        assert_eq!(claimed.state, TicketState::InProgress);
        let lease = claimed.holder.clone().unwrap();
        assert_eq!((lease.actor.as_str(), lease.expires_at), ("bot:home", 100 + LEASE_SECONDS));
        // Another bot cannot take it, nor change it, nor release it.
        let other = bot("other");
        assert!(matches!(store.ticket_claim(ALICE, &s, &ticket.id, &other, None, 150), Err(TicketError::Held { .. })));
        let moved = store.ticket_transition(ALICE, &s, &ticket.id, TicketState::Done, 2, &other, &Extras::default(), 150);
        assert!(matches!(moved, Err(TicketError::Held { .. })));
        assert!(matches!(store.ticket_release(ALICE, &s, &ticket.id, &other, None, 150), Err(TicketError::Held { .. })));
        // The holder renews: the lease moves, the version does not.
        let renewed = store.ticket_claim(ALICE, &s, &ticket.id, &bot("home"), None, 1000).unwrap();
        assert_eq!(renewed.holder.unwrap().expires_at, 1000 + LEASE_SECONDS);
        assert_eq!(renewed.version, 2);
        // It runs out: the next operation frees it and the journal says why.
        let after = 1000 + LEASE_SECONDS;
        let list = store.tickets_in(ALICE, &s, None, true, 10, after).unwrap();
        assert_eq!((list[0].state, list[0].holder.is_none()), (TicketState::Open, true));
        assert_eq!(list[0].version, 3);
        let detail = store.ticket_get(ALICE, &s, &ticket.id, after).unwrap();
        let last = detail.journal.last().unwrap();
        assert_eq!((last.actor.as_str(), last.action.as_str()), ("system", "ticket_moved"));
        assert_eq!(last.detail["reason"], "lease_expired");
        // Then another bot can have it.
        assert!(store.ticket_claim(ALICE, &s, &ticket.id, &other, Some(3), after + 1).is_ok());
        // The holder gives it back.
        let released = store.ticket_release(ALICE, &s, &ticket.id, &other, None, after + 2).unwrap();
        assert_eq!(released.state, TicketState::Open);
        assert!(matches!(store.ticket_release(ALICE, &s, &ticket.id, &other, None, after + 3), Err(TicketError::NotHolder)));
    }

    #[test]
    fn the_person_can_take_a_ticket_back() {
        let store = store();
        let s = scope(&["home"]);
        let ticket = make(&store, "home", "Mow", 100);
        store.ticket_claim(ALICE, &s, &ticket.id, &bot("home"), None, 100).unwrap();
        let back = store.ticket_release(ALICE, &s, &ticket.id, &person(), None, 101).unwrap();
        assert_eq!((back.state, back.holder.is_none()), (TicketState::Open, true));
        let detail = store.ticket_get(ALICE, &s, &ticket.id, 102).unwrap();
        assert!(detail.journal.iter().any(|entry| entry.action == "released" && entry.detail["holder"] == "bot:home"));
    }

    #[test]
    fn only_one_of_two_claims_made_at_the_same_second_wins() {
        let store = store();
        let s = scope(&["home"]);
        let ticket = make(&store, "home", "Race", 100);
        let first = store.ticket_claim(ALICE, &s, &ticket.id, &bot("a"), Some(1), 200);
        let second = store.ticket_claim(ALICE, &s, &ticket.id, &bot("b"), Some(1), 200);
        assert!(first.is_ok());
        // The second sees a new version or a held lease: never a second holder.
        assert!(matches!(second, Err(TicketError::Stale { .. })));
        let third = store.ticket_claim(ALICE, &s, &ticket.id, &bot("b"), None, 200);
        assert!(matches!(third, Err(TicketError::Held { .. })));
    }

    #[test]
    fn a_ticket_with_an_open_child_or_an_unanswered_question_cannot_close() {
        let store = store();
        let s = scope(&["home"]);
        let parent = make(&store, "home", "Parent", 100);
        let child = store
            .ticket_create(ALICE, &s, "home", "Child", "", Some(&parent.id), &person(), 101)
            .unwrap();
        let refused = store.ticket_transition(ALICE, &s, &parent.id, TicketState::Done, 1, &person(), &Extras::default(), 102);
        match refused {
            Err(TicketError::CloseGuard(blockers)) => {
                assert_eq!(blockers, vec![Blocker::OpenChild { id: child.id.clone(), title: "Child".into() }])
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(store.ticket_get(ALICE, &s, &parent.id, 102).unwrap().ticket.open_children, 1);
        store.ticket_transition(ALICE, &s, &child.id, TicketState::Done, 1, &person(), &Extras::default(), 103).unwrap();
        // A question that nobody answered keeps the ticket open.
        let asked = store
            .ticket_transition(
                ALICE,
                &s,
                &parent.id,
                TicketState::NeedsYou,
                1,
                &bot("home"),
                &Extras { question: Some("Which colour?"), ..Default::default() },
                104,
            )
            .unwrap();
        assert_eq!(asked.question.as_deref(), Some("Which colour?"));
        let refused = store.ticket_transition(ALICE, &s, &parent.id, TicketState::Done, asked.version, &person(), &Extras::default(), 105);
        assert!(matches!(&refused, Err(TicketError::CloseGuard(blockers)) if blockers == &vec![Blocker::UnansweredQuestion]));
        // A bot cannot answer for the person; the person's comment does.
        let still = store.ticket_comment(ALICE, &s, &parent.id, &bot("home"), "Blue maybe", None, 106).unwrap();
        assert_eq!(still.state, TicketState::NeedsYou);
        let answered = store.ticket_comment(ALICE, &s, &parent.id, &person(), "Blue", None, 107).unwrap();
        assert_eq!((answered.state, answered.question), (TicketState::Open, None));
        let closed = store
            .ticket_transition(ALICE, &s, &parent.id, TicketState::Done, answered.version, &person(), &Extras::default(), 108)
            .unwrap();
        assert_eq!(closed.state, TicketState::Done);
        // A done ticket can only be reopened.
        let bad = store.ticket_transition(ALICE, &s, &parent.id, TicketState::InProgress, closed.version, &person(), &Extras::default(), 109);
        assert!(matches!(bad, Err(TicketError::BadTransition { .. })));
    }

    #[test]
    fn waiting_needs_a_ticket_to_wait_on_and_is_freed_when_it_is_done() {
        let store = store();
        let s = scope(&["home"]);
        let a = make(&store, "home", "A", 100);
        let b = make(&store, "home", "B", 100);
        let none = store.ticket_transition(ALICE, &s, &b.id, TicketState::Waiting, 1, &person(), &Extras::default(), 101);
        assert!(matches!(none, Err(TicketError::Invalid { field: "waiting_on", .. })));
        let itself = store.ticket_transition(ALICE, &s, &b.id, TicketState::Waiting, 1, &person(), &Extras { waiting_on: std::slice::from_ref(&b.id), ..Default::default() }, 101);
        assert!(matches!(itself, Err(TicketError::Invalid { field: "waiting_on", .. })));
        let waiting = store
            .ticket_transition(ALICE, &s, &b.id, TicketState::Waiting, 1, &person(), &Extras { waiting_on: std::slice::from_ref(&a.id), ..Default::default() }, 102)
            .unwrap();
        assert_eq!(waiting.state, TicketState::Waiting);
        assert_eq!(waiting.waiting_on[0].id, a.id);
        // The card tools see it blocked, and a loop is refused.
        assert!(store.card(ALICE, &b.id, 103).unwrap().unwrap().blocked_reason.unwrap().starts_with("Waiting on"));
        let looped = store.ticket_transition(ALICE, &s, &a.id, TicketState::Waiting, 1, &person(), &Extras { waiting_on: std::slice::from_ref(&b.id), ..Default::default() }, 103);
        assert!(matches!(looped, Err(TicketError::Invalid { field: "waiting_on", .. })));
        store.ticket_transition(ALICE, &s, &a.id, TicketState::Done, 1, &person(), &Extras::default(), 104).unwrap();
        let freed = store.ticket_get(ALICE, &s, &b.id, 105).unwrap();
        assert_eq!((freed.ticket.state, freed.ticket.version), (TicketState::Open, 3));
        assert!(store.card(ALICE, &b.id, 105).unwrap().unwrap().blocked_reason.is_none());
        assert_eq!(freed.journal.last().unwrap().detail["reason"], "dependencies_done");
    }

    #[test]
    fn the_scope_is_checked_for_every_operation() {
        let store = store();
        let inside = scope(&["home"]);
        let outside = scope(&["garden"]);
        let ticket = make(&store, "home", "Mine", 100);
        let denied = |result: Outcome<Ticket>| matches!(result, Err(TicketError::OutsidePerimeter));
        assert!(denied(store.ticket_create(ALICE, &outside, "home", "x", "", None, &person(), 101)));
        assert!(denied(store.ticket_comment(ALICE, &outside, &ticket.id, &person(), "hi", None, 101)));
        assert!(denied(store.ticket_claim(ALICE, &outside, &ticket.id, &bot("garden"), None, 101)));
        assert!(denied(store.ticket_release(ALICE, &outside, &ticket.id, &person(), None, 101)));
        assert!(denied(store.ticket_transition(ALICE, &outside, &ticket.id, TicketState::Done, 1, &person(), &Extras::default(), 101)));
        assert!(matches!(store.ticket_get(ALICE, &outside, &ticket.id, 101), Err(TicketError::OutsidePerimeter)));
        assert!(matches!(store.tickets_in(ALICE, &outside, Some("home"), true, 10, 101), Err(TicketError::OutsidePerimeter)));
        assert!(store.tickets_in(ALICE, &outside, None, true, 10, 101).unwrap().is_empty());
        // Another account sees nothing at all.
        assert!(matches!(store.ticket_get("bob", &inside, &ticket.id, 101), Err(TicketError::NotFound)));
        // Nothing changed.
        let detail = store.ticket_get(ALICE, &inside, &ticket.id, 102).unwrap();
        assert_eq!((detail.ticket.version, detail.ticket.comments_count), (1, 0));
    }

    #[test]
    fn payloads_are_bounded() {
        let store = store();
        let s = scope(&["home"]);
        let long = "x".repeat(TITLE_MAX + 1);
        assert!(matches!(store.ticket_create(ALICE, &s, "home", &long, "", None, &person(), 1), Err(TicketError::Invalid { field: "title", .. })));
        assert!(matches!(store.ticket_create(ALICE, &s, "home", "  ", "", None, &person(), 1), Err(TicketError::Invalid { .. })));
        let ticket = make(&store, "home", "Bounded", 2);
        let big = "y".repeat(COMMENT_MAX + 1);
        assert!(matches!(store.ticket_comment(ALICE, &s, &ticket.id, &person(), &big, None, 3), Err(TicketError::Invalid { field: "text", .. })));
        for n in 0..COMMENTS_PER_TICKET {
            store.ticket_comment(ALICE, &s, &ticket.id, &bot("home"), "note", None, 10 + n).unwrap();
        }
        assert!(store.ticket_comment(ALICE, &s, &ticket.id, &bot("home"), "one more", None, 9999).is_err());
        let detail = store.ticket_get(ALICE, &s, &ticket.id, 10_000).unwrap();
        assert_eq!(detail.ticket.comments.len(), DETAIL_COMMENTS);
        assert_eq!(detail.ticket.comments_count as i64, COMMENTS_PER_TICKET);
        assert!(detail.journal.len() <= DETAIL_JOURNAL);
    }

    #[test]
    fn a_card_that_was_not_made_a_ticket_reads_as_one_at_version_zero() {
        let store = store();
        let s = scope(&["home"]);
        let new = NewCard { space: "home", title: "Old card", ..Default::default() };
        let id = store.card_add(ALICE, &new, ALICE, 10).unwrap();
        let ticket = store.ticket_get(ALICE, &s, &id, 11).unwrap().ticket;
        assert_eq!((ticket.state, ticket.version), (TicketState::Open, 0));
        // The first ticket write takes it to version 1.
        let claimed = store.ticket_claim(ALICE, &s, &id, &bot("home"), Some(0), 12).unwrap();
        assert_eq!((claimed.state, claimed.version), (TicketState::InProgress, 1));
        // The card tools still see it, with the lease.
        assert_eq!(store.card(ALICE, &id, 13).unwrap().unwrap().holder.unwrap().agent, "bot:home");
    }

    #[test]
    fn the_journal_cannot_be_rewritten() {
        let store = store();
        let ticket = make(&store, "home", "Journal", 1);
        assert!(store.conn().execute("DELETE FROM card_history", []).is_err());
        assert!(store.conn().execute("UPDATE card_history SET actor = 'x'", []).is_err());
        let detail = store.ticket_get(ALICE, &scope(&["home"]), &ticket.id, 2).unwrap();
        assert_eq!(detail.journal.len(), 1);
    }

    #[test]
    fn open_counts_follow_the_state() {
        let store = store();
        let s = scope(&["home"]);
        let a = make(&store, "home", "A", 1);
        make(&store, "home", "B", 1);
        assert_eq!(store.ticket_open_counts(ALICE).unwrap().get("home"), Some(&2));
        store.ticket_transition(ALICE, &s, &a.id, TicketState::Done, 1, &person(), &Extras::default(), 2).unwrap();
        assert_eq!(store.ticket_open_counts(ALICE).unwrap().get("home"), Some(&1));
    }
}
