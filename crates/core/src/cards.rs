// SPDX-License-Identifier: AGPL-3.0-only
//! Task cards: tables of the account database, which every page reads. Once the tasks of an account
//! are kept in the journal too (see [`crate::tasks`]), each write below also appends its events.
//!
//! The tables live in the same file
//! as the journal, so backup, encryption and export carry them; only
//! replacement by a fresh import has to copy them ([`Store::copy_cards_from`]).
//!
//! A card has only one claim at a time. An expired claim no longer counts. History and
//! comments are neither modified nor erased.

use std::collections::BTreeSet;
use std::ops::Deref;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde::Serialize;
use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::store::{hash_key, Store};
use crate::tasks;

/// Duration of a claim, in seconds.
pub const CLAIM_SECONDS: i64 = 30 * 60;

pub(crate) const TITLE_MAX: usize = 300;
pub(crate) const BODY_MAX: usize = 64 * 1024;
const COMMENT_MAX: usize = 16 * 1024;

pub(crate) const CARD_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS cards (
    id TEXT PRIMARY KEY,
    account TEXT NOT NULL,
    space TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL DEFAULT 'a_faire'
        CHECK (state IN ('a_faire', 'en_cours', 'a_controler', 'fait')),
    rank INTEGER NOT NULL,
    priority INTEGER NOT NULL DEFAULT 0,
    assignee TEXT,
    due TEXT,
    repeats TEXT,
    version TEXT,
    blocked_reason TEXT,
    waits TEXT CHECK (waits IN ('personne', 'controle')),
    note_id TEXT,
    result TEXT,
    delivered_version TEXT,
    delivered_proof TEXT,
    retired_reason TEXT,
    import_hash TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS cards_by_space ON cards (account, space, state, rank);
CREATE UNIQUE INDEX IF NOT EXISTS cards_by_import ON cards (account, import_hash)
    WHERE import_hash IS NOT NULL;
CREATE TABLE IF NOT EXISTS card_boards (
    account TEXT NOT NULL,
    space TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    mode TEXT NOT NULL DEFAULT 'simple' CHECK (mode IN ('simple', 'developpement')),
    taken_over_at INTEGER,
    PRIMARY KEY (account, space)
);
CREATE TABLE IF NOT EXISTS card_deps (
    account TEXT NOT NULL,
    card_id TEXT NOT NULL,
    depends_on TEXT NOT NULL,
    PRIMARY KEY (card_id, depends_on)
);
CREATE TABLE IF NOT EXISTS card_claims (
    card_id TEXT PRIMARY KEY,
    account TEXT NOT NULL,
    agent TEXT NOT NULL,
    token_hash TEXT NOT NULL,
    claimed_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS card_claims_by_agent ON card_claims (account, agent);
CREATE TABLE IF NOT EXISTS card_comments (
    id INTEGER PRIMARY KEY,
    account TEXT NOT NULL,
    card_id TEXT NOT NULL,
    at INTEGER NOT NULL,
    author TEXT NOT NULL,
    body TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS card_comments_by_card ON card_comments (account, card_id, id);
CREATE TABLE IF NOT EXISTS card_history (
    id INTEGER PRIMARY KEY,
    account TEXT NOT NULL,
    card_id TEXT NOT NULL,
    at INTEGER NOT NULL,
    actor TEXT NOT NULL,
    action TEXT NOT NULL,
    detail TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS card_history_by_card ON card_history (account, card_id, id);
CREATE TRIGGER IF NOT EXISTS card_history_no_update BEFORE UPDATE ON card_history
    BEGIN SELECT RAISE(ABORT, 'card history is append only'); END;
CREATE TRIGGER IF NOT EXISTS card_history_no_delete BEFORE DELETE ON card_history
    BEGIN SELECT RAISE(ABORT, 'card history is append only'); END;
CREATE TRIGGER IF NOT EXISTS card_comments_no_update BEFORE UPDATE ON card_comments
    BEGIN SELECT RAISE(ABORT, 'card comments are append only'); END;
CREATE TRIGGER IF NOT EXISTS card_comments_no_delete BEFORE DELETE ON card_comments
    BEGIN SELECT RAISE(ABORT, 'card comments are append only'); END;
"#;

/// The card tables, in the order they are copied.
const CARD_TABLES: [&str; 6] = [
    "cards",
    "card_boards",
    "card_deps",
    "card_claims",
    "card_comments",
    "card_history",
];

/// Tables of the bots module that belong to a card and travel with it.
#[cfg(feature = "bots")]
const TICKET_TABLES: [&str; 1] = ["ticket_meta"];
#[cfg(not(feature = "bots"))]
const TICKET_TABLES: [&str; 0] = [];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum CardState {
    #[serde(rename = "a_faire")]
    Todo,
    #[serde(rename = "en_cours")]
    InProgress,
    #[serde(rename = "a_controler")]
    ToCheck,
    #[serde(rename = "fait")]
    Done,
}

impl CardState {
    pub fn as_str(self) -> &'static str {
        match self {
            CardState::Todo => "a_faire",
            CardState::InProgress => "en_cours",
            CardState::ToCheck => "a_controler",
            CardState::Done => "fait",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "a_faire" => Some(CardState::Todo),
            "en_cours" => Some(CardState::InProgress),
            "a_controler" => Some(CardState::ToCheck),
            "fait" => Some(CardState::Done),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct NewCard<'a> {
    pub space: &'a str,
    /// The only required field besides the space.
    pub title: &'a str,
    pub body: &'a str,
    pub priority: i64,
    pub due: Option<&'a str>,
    pub repeats: Option<&'a str>,
}

/// Who holds the card, and until when. The token is never read back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CardHolder {
    pub agent: String,
    pub expires_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Card {
    pub id: String,
    pub space: String,
    pub title: String,
    pub body: String,
    pub state: CardState,
    pub rank: i64,
    pub priority: i64,
    pub assignee: Option<String>,
    pub due: Option<String>,
    /// "day", "week" or "month": the task comes back when it is done.
    pub repeats: Option<String>,
    pub blocked_reason: Option<String>,
    pub result: Option<String>,
    pub delivered_version: Option<String>,
    pub delivered_proof: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// Claim still valid at the requested time.
    pub holder: Option<CardHolder>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CardEntry {
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub detail: Value,
}

#[derive(Clone, Debug, Serialize)]
pub struct CardComment {
    pub at: i64,
    pub author: String,
    pub body: String,
}

#[derive(Clone, Debug)]
pub enum Claim {
    Won {
        token: String,
        expires_at: i64,
        /// Previous holder whose claim had expired: the relay is to be shown.
        after: Option<String>,
    },
    /// Someone else holds the card (or the same name, without its token: renewal is used).
    Held(CardHolder),
    Done,
    Blocked(String),
    /// Cards it depends on are not done.
    Waiting(Vec<String>),
}

/// Who writes on a card.
#[derive(Clone, Copy, Debug)]
pub enum Writer<'a> {
    /// The account person: always passes, the claim drops if they change the state.
    Person(&'a str),
    /// An agent, with the token of its claim if it has one.
    Agent { name: &'a str, token: Option<&'a str> },
}

impl<'a> Writer<'a> {
    fn name(self) -> &'a str {
        match self {
            Writer::Person(name) | Writer::Agent { name, .. } => name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Moved {
    Done,
    /// Another holder holds the card.
    Held(CardHolder),
    /// The token presented is no longer the card token: the agent must stop.
    Lost,
}

const CARD_COLUMNS: &str = "c.id, c.space, c.title, c.body, c.state, c.rank, c.priority, c.assignee,
     c.due, c.repeats, c.blocked_reason, c.result, c.created_at, c.updated_at, k.agent, k.expires_at,
     c.delivered_version, c.delivered_proof";

fn card_row(row: &Row<'_>) -> rusqlite::Result<Card> {
    let state: String = row.get(4)?;
    let holder = match (row.get::<_, Option<String>>(14)?, row.get::<_, Option<i64>>(15)?) {
        (Some(agent), Some(expires_at)) => Some(CardHolder { agent, expires_at }),
        _ => None,
    };
    Ok(Card {
        id: row.get(0)?,
        space: row.get(1)?,
        title: row.get(2)?,
        body: row.get(3)?,
        // The table CHECK constraint guarantees one of the four values.
        state: CardState::parse(&state).unwrap_or(CardState::Todo),
        rank: row.get(5)?,
        priority: row.get(6)?,
        assignee: row.get(7)?,
        due: row.get(8)?,
        repeats: row.get(9)?,
        blocked_reason: row.get(10)?,
        result: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
        holder,
        delivered_version: row.get(16)?,
        delivered_proof: row.get(17)?,
    })
}

pub(crate) fn required<'a>(value: &'a str, what: &str, max: usize) -> Result<&'a str> {
    let value = value.trim();
    if value.is_empty() {
        return Err(Error::Invalid(format!("{what} is required")));
    }
    if value.len() > max {
        return Err(Error::Invalid(format!("{what} is too long (max {max} bytes)")));
    }
    Ok(value)
}

pub(crate) fn record(
    tx: &Connection,
    account: &str,
    card_id: &str,
    at: i64,
    actor: &str,
    action: &str,
    detail: Value,
) -> Result<()> {
    tx.execute(
        "INSERT INTO card_history (account, card_id, at, actor, action, detail)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![account, card_id, at, actor, action, detail.to_string()],
    )?;
    Ok(())
}

const WAITING_ON: &str = "SELECT o.id FROM card_deps d JOIN cards o ON o.id = d.depends_on
     WHERE d.account = ?1 AND d.card_id = ?2 AND o.state <> 'fait' AND o.retired_reason IS NULL
     ORDER BY o.created_at, o.id";

/// Why this agent cannot write on the card, or `None`. The account person always passes.
fn refusal(tx: &Connection, id: &str, writer: Writer<'_>, now: i64) -> Result<Option<Moved>> {
    let Writer::Agent { token, .. } = writer else {
        return Ok(None);
    };
    let claim: Option<(CardHolder, String)> = tx
        .query_row(
            "SELECT agent, expires_at, token_hash FROM card_claims
             WHERE card_id = ?1 AND expires_at > ?2",
            params![id, now],
            |row| Ok((CardHolder { agent: row.get(0)?, expires_at: row.get(1)? }, row.get(2)?)),
        )
        .optional()?;
    Ok(match (claim, token) {
        (Some((_, hash)), Some(token)) if hash == hash_key(token) => None,
        (_, Some(_)) => Some(Moved::Lost),
        (Some((holder, _)), None) => Some(Moved::Held(holder)),
        (None, None) => None,
    })
}

/// Inserts a card at the end of its space and returns its id. Fields are already checked.
pub(crate) fn insert_card(
    tx: &Connection,
    account: &str,
    space: &str,
    title: &str,
    new: &NewCard<'_>,
    now: i64,
) -> Result<String> {
    let id = uuid::Uuid::new_v4().simple().to_string();
    tx.execute(
        "INSERT INTO cards
         (id, account, space, title, body, rank, priority, due, repeats, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5,
             (SELECT COALESCE(MAX(rank), 0) + 1 FROM cards WHERE account = ?2 AND space = ?3),
             ?6, ?7, ?9, ?8, ?8)",
        params![id, account, space, title, new.body, new.priority, new.due, now, new.repeats],
    )?;
    Ok(id)
}

/// A dependency given at creation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dependency {
    /// A card already there.
    Card(String),
    /// A card from the same creation, placed before.
    Earlier(usize),
}

/// State and block reason of a card of the account, not removed.
fn live_card(tx: &Connection, account: &str, id: &str) -> Result<(String, Option<String>)> {
    tx.query_row(
        "SELECT state, blocked_reason FROM cards
         WHERE account = ?1 AND id = ?2 AND retired_reason IS NULL",
        params![account, id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()?
    .ok_or_else(|| Error::NotFound(format!("card {id}")))
}

/// A write on the card tables. Committing it also appends the events of what it wrote.
pub(crate) struct CardTx<'c> {
    tx: Transaction<'c>,
    mark: tasks::Mark,
    /// Cards changed without a history line, as (account, card).
    touched: BTreeSet<(String, String)>,
}

impl<'c> Deref for CardTx<'c> {
    type Target = Transaction<'c>;

    fn deref(&self) -> &Transaction<'c> {
        &self.tx
    }
}

impl CardTx<'_> {
    #[cfg(feature = "bots")]
    pub(crate) fn touch(&mut self, account: &str, id: &str) {
        self.touched.insert((account.to_string(), id.to_string()));
    }

    pub(crate) fn commit(self) -> Result<()> {
        tasks::write_through(&self.tx, self.mark, &self.touched)?;
        self.tx.commit()?;
        Ok(())
    }
}

/// Cards of a folder that are neither done nor retired.
pub(crate) fn open_count(conn: &rusqlite::Connection, account: &str, space: &str) -> Result<usize> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM cards
         WHERE account = ?1 AND space = ?2 AND retired_reason IS NULL AND state <> 'fait'",
        params![account, space],
        |row| row.get(0),
    )?;
    Ok(count as usize)
}

/// The body of [`Store::card_add_many`], inside an open write.
pub(crate) fn add_in(
    conn: &Connection,
    account: &str,
    cards: &[(NewCard<'_>, Vec<Dependency>)],
    actor: &str,
    now: i64,
) -> Result<Vec<String>> {
    let mut ids: Vec<String> = Vec::with_capacity(cards.len());
    for (new, deps) in cards {
        let space = required(new.space, "space", TITLE_MAX)?;
        let title = required(new.title, "title", TITLE_MAX)?;
        if new.body.len() > BODY_MAX {
            return Err(Error::Invalid(format!("body is too long (max {BODY_MAX} bytes)")));
        }
        let id = insert_card(conn, account, space, title, new, now)?;
        for dep in deps {
            let on = match dep {
                Dependency::Earlier(index) => ids
                    .get(*index)
                    .cloned()
                    .ok_or_else(|| Error::Invalid("a card depends on an earlier one only".into()))?,
                Dependency::Card(other) => {
                    live_card(conn, account, other)?;
                    other.clone()
                }
            };
            conn.execute(
                "INSERT OR IGNORE INTO card_deps (account, card_id, depends_on) VALUES (?1, ?2, ?3)",
                params![account, id, on],
            )?;
        }
        record(conn, account, &id, now, actor, "created", json!({ "space": space, "title": title }))?;
        ids.push(id);
    }
    Ok(ids)
}

/// The body of [`Store::card_move`], inside an open write.
pub(crate) fn move_in(
    conn: &Connection,
    account: &str,
    id: &str,
    to: CardState,
    writer: Writer<'_>,
    now: i64,
) -> Result<Moved> {
    let actor = required(writer.name(), "actor", TITLE_MAX)?;
    let (from, _) = live_card(conn, account, id)?;
    if let Some(refused) = refusal(conn, id, writer, now)? {
        return Ok(refused);
    }
    if from == to.as_str() {
        return Ok(Moved::Done);
    }
    conn.execute(
        "UPDATE cards SET state = ?3, updated_at = ?4 WHERE account = ?1 AND id = ?2",
        params![account, id, to.as_str(), now],
    )?;
    if to != CardState::InProgress {
        conn.execute("DELETE FROM card_claims WHERE card_id = ?1", params![id])?;
    }
    record(conn, account, id, now, actor, "moved", json!({ "from": from, "to": to.as_str() }))?;
    Ok(Moved::Done)
}

pub(crate) fn block_in(
    conn: &Connection,
    account: &str,
    id: &str,
    reason: Option<&str>,
    writer: Writer<'_>,
    now: i64,
) -> Result<Moved> {
    let reason = reason.map(|text| required(text, "reason", COMMENT_MAX)).transpose()?;
    let action = if reason.is_some() { "blocked" } else { "unblocked" };
    change_in(conn, account, id, writer, now, action, json!({ "reason": reason }), |conn| {
        conn.execute("UPDATE cards SET blocked_reason = ?2 WHERE id = ?1", params![id, reason])
    })
}

pub(crate) fn assign_in(
    conn: &Connection,
    account: &str,
    id: &str,
    assignee: Option<&str>,
    writer: Writer<'_>,
    now: i64,
) -> Result<Moved> {
    let assignee = assignee.map(|text| required(text, "assignee", TITLE_MAX)).transpose()?;
    change_in(conn, account, id, writer, now, "assigned", json!({ "to": assignee }), |conn| {
        conn.execute("UPDATE cards SET assignee = ?2 WHERE id = ?1", params![id, assignee])
    })
}

pub(crate) fn retire_in(
    conn: &Connection,
    account: &str,
    id: &str,
    reason: &str,
    writer: Writer<'_>,
    now: i64,
) -> Result<Moved> {
    let reason = required(reason, "reason", COMMENT_MAX)?;
    change_in(conn, account, id, writer, now, "retired", json!({ "reason": reason }), |conn| {
        conn.execute("DELETE FROM card_claims WHERE card_id = ?1", params![id])?;
        conn.execute("UPDATE cards SET retired_reason = ?2 WHERE id = ?1", params![id, reason])
    })
}

pub(crate) fn comment_in(conn: &Connection, account: &str, id: &str, author: &str, body: &str, now: i64) -> Result<()> {
    let author = required(author, "author", TITLE_MAX)?;
    let body = required(body, "comment", COMMENT_MAX)?;
    live_card(conn, account, id)?;
    conn.execute(
        "INSERT INTO card_comments (account, card_id, at, author, body)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![account, id, now, author, body],
    )?;
    conn.execute("UPDATE cards SET updated_at = ?2 WHERE id = ?1", params![id, now])?;
    record(conn, account, id, now, author, "commented", json!({}))
}

#[allow(clippy::too_many_arguments)]
fn change_in(
    conn: &Connection,
    account: &str,
    id: &str,
    writer: Writer<'_>,
    now: i64,
    action: &str,
    detail: Value,
    change: impl FnOnce(&Connection) -> rusqlite::Result<usize>,
) -> Result<Moved> {
    let actor = required(writer.name(), "actor", TITLE_MAX)?;
    live_card(conn, account, id)?;
    if let Some(refused) = refusal(conn, id, writer, now)? {
        return Ok(refused);
    }
    change(conn)?;
    conn.execute("UPDATE cards SET updated_at = ?2 WHERE id = ?1", params![id, now])?;
    record(conn, account, id, now, actor, action, detail)?;
    Ok(Moved::Done)
}

impl Store {
    /// A transaction that immediately takes the write lock: what it reads can no longer
    /// change before it writes, even from another connection.
    pub(crate) fn card_tx(&self) -> Result<CardTx<'_>> {
        let tx = Transaction::new_unchecked(self.conn(), TransactionBehavior::Immediate)?;
        let mark = tasks::mark(&tx)?;
        Ok(CardTx { tx, mark, touched: BTreeSet::new() })
    }

    /// Sets the priority of a card without a history line.
    #[cfg(feature = "bots")]
    pub(crate) fn card_set_priority(&self, account: &str, id: &str, priority: i64) -> Result<()> {
        let mut tx = self.card_tx()?;
        tx.execute("UPDATE cards SET priority = ?3 WHERE account = ?1 AND id = ?2", params![account, id, priority])?;
        tx.touch(account, id);
        tx.commit()
    }

    pub fn card_add(&self, account: &str, new: &NewCard<'_>, actor: &str, now: i64) -> Result<String> {
        let mut ids = self.card_add_many(account, &[(new.clone(), Vec::new())], actor, now)?;
        Ok(ids.remove(0))
    }

    /// Creates several cards at once, all or none. A card only depends on cards already
    /// there or placed before it in the list: no cycle possible.
    pub fn card_add_many(
        &self,
        account: &str,
        cards: &[(NewCard<'_>, Vec<Dependency>)],
        actor: &str,
        now: i64,
    ) -> Result<Vec<String>> {
        let tx = self.card_tx()?;
        let ids = add_in(&tx, account, cards, actor, now)?;
        tx.commit()?;
        Ok(ids)
    }

    /// The cards this one depends on that are not done. A removed card holds nothing back.
    pub fn card_waiting_on(&self, account: &str, id: &str) -> Result<Vec<String>> {
        let mut statement = self.conn().prepare(WAITING_ON)?;
        let rows = statement
            .query_map(params![account, id], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(rows)
    }

    /// Cards ready to be claimed by this agent: to do or abandoned in progress, free,
    /// unblocked, dependencies done. First those it held before, then by priority.
    pub fn card_ready(&self, account: &str, agent: &str, now: i64) -> Result<Vec<Card>> {
        let mut statement = self.conn().prepare(&format!(
            "SELECT {CARD_COLUMNS} FROM cards c
             LEFT JOIN card_claims k ON k.card_id = c.id AND k.expires_at > ?2
             WHERE c.account = ?1 AND c.retired_reason IS NULL AND k.card_id IS NULL
               AND c.state IN ('a_faire', 'en_cours') AND c.blocked_reason IS NULL
               AND NOT EXISTS (SELECT 1 FROM card_deps d JOIN cards o ON o.id = d.depends_on
                   WHERE d.card_id = c.id AND o.state <> 'fait' AND o.retired_reason IS NULL)
             ORDER BY EXISTS (SELECT 1 FROM card_claims p WHERE p.card_id = c.id AND p.agent = ?3) DESC,
                 c.priority DESC, c.created_at, c.rank, c.id"
        ))?;
        let rows = statement
            .query_map(params![account, now, agent], card_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The number of unfinished cards in a space: they prevent removing it.
    pub fn card_open_count(&self, account: &str, space: &str) -> Result<usize> {
        open_count(self.conn(), account, space)
    }

    pub fn card(&self, account: &str, id: &str, now: i64) -> Result<Option<Card>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {CARD_COLUMNS} FROM cards c
                     LEFT JOIN card_claims k ON k.card_id = c.id AND k.expires_at > ?3
                     WHERE c.account = ?1 AND c.id = ?2 AND c.retired_reason IS NULL"
                ),
                params![account, id, now],
                card_row,
            )
            .optional()?)
    }

    /// The cards of a space, or of the whole account, in column order. Rights on
    /// spaces are to be checked by the caller.
    pub fn cards(&self, account: &str, space: Option<&str>, now: i64) -> Result<Vec<Card>> {
        let mut statement = self.conn().prepare(&format!(
            "SELECT {CARD_COLUMNS} FROM cards c
             LEFT JOIN card_claims k ON k.card_id = c.id AND k.expires_at > ?3
             WHERE c.account = ?1 AND (?2 IS NULL OR c.space = ?2) AND c.retired_reason IS NULL
             ORDER BY c.space, c.rank, c.id"
        ))?;
        let rows = statement
            .query_map(params![account, space, now], card_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Claims a card. The write is conditional: among simultaneous requests, only one
    /// wins. A card to do moves to in progress.
    pub fn card_claim(&self, account: &str, id: &str, agent: &str, now: i64) -> Result<Claim> {
        let agent = required(agent, "agent", TITLE_MAX)?;
        let tx = self.card_tx()?;
        let (state, blocked) = live_card(&tx, account, id)?;
        if state == CardState::Done.as_str() {
            return Ok(Claim::Done);
        }
        if let Some(reason) = blocked {
            return Ok(Claim::Blocked(reason));
        }
        let waiting = tx
            .prepare(WAITING_ON)?
            .query_map(params![account, id], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        if !waiting.is_empty() {
            return Ok(Claim::Waiting(waiting));
        }
        let previous: Option<CardHolder> = tx
            .query_row(
                "SELECT agent, expires_at FROM card_claims WHERE card_id = ?1",
                params![id],
                |row| Ok(CardHolder { agent: row.get(0)?, expires_at: row.get(1)? }),
            )
            .optional()?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let expires_at = now + CLAIM_SECONDS;
        let won = tx.execute(
            "INSERT INTO card_claims (card_id, account, agent, token_hash, claimed_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(card_id) DO UPDATE SET
                agent = excluded.agent, token_hash = excluded.token_hash,
                claimed_at = excluded.claimed_at, expires_at = excluded.expires_at
             WHERE card_claims.expires_at <= excluded.claimed_at",
            params![id, account, agent, hash_key(&token), now, expires_at],
        )?;
        if won == 0 {
            return match previous {
                Some(holder) => Ok(Claim::Held(holder)),
                None => Err(Error::Invalid("claim refused".into())),
            };
        }
        tx.execute(
            "UPDATE cards SET state = CASE state WHEN 'a_faire' THEN 'en_cours' ELSE state END,
                updated_at = ?3
             WHERE account = ?1 AND id = ?2",
            params![account, id, now],
        )?;
        let after = previous.map(|holder| holder.agent);
        record(&tx, account, id, now, agent, "claimed", json!({ "after": after }))?;
        tx.commit()?;
        Ok(Claim::Won { token, expires_at, after })
    }

    /// Extends a claim still valid. `None`: the claim is lost (expired or taken back).
    pub fn card_renew(&self, account: &str, id: &str, token: &str, now: i64) -> Result<Option<i64>> {
        let expires_at = now + CLAIM_SECONDS;
        let renewed = self.conn().execute(
            "UPDATE card_claims SET expires_at = ?4
             WHERE account = ?1 AND card_id = ?2 AND token_hash = ?3 AND expires_at > ?5",
            params![account, id, hash_key(token), expires_at, now],
        )?;
        Ok((renewed == 1).then_some(expires_at))
    }

    /// An agent activity extends its valid claims whose first third has passed.
    /// Returns the number of extended claims.
    pub fn card_touch(&self, account: &str, agent: &str, now: i64) -> Result<usize> {
        Ok(self.conn().execute(
            "UPDATE card_claims SET expires_at = ?3
             WHERE account = ?1 AND agent = ?2 AND expires_at > ?4 AND expires_at <= ?5",
            params![
                account,
                agent,
                now + CLAIM_SECONDS,
                now,
                now + CLAIM_SECONDS * 2 / 3
            ],
        )?)
    }

    /// Returns a card. `false`: this token no longer holds it. A card in progress goes back to to do.
    pub fn card_release(&self, account: &str, id: &str, token: &str, now: i64) -> Result<bool> {
        let tx = self.card_tx()?;
        let agent: Option<String> = tx
            .query_row(
                "SELECT agent FROM card_claims
                 WHERE account = ?1 AND card_id = ?2 AND token_hash = ?3 AND expires_at > ?4",
                params![account, id, hash_key(token), now],
                |row| row.get(0),
            )
            .optional()?;
        let Some(agent) = agent else {
            return Ok(false);
        };
        tx.execute("DELETE FROM card_claims WHERE card_id = ?1", params![id])?;
        tx.execute(
            "UPDATE cards SET state = CASE state WHEN 'en_cours' THEN 'a_faire' ELSE state END,
                updated_at = ?3
             WHERE account = ?1 AND id = ?2",
            params![account, id, now],
        )?;
        record(&tx, account, id, now, &agent, "released", json!({}))?;
        tx.commit()?;
        Ok(true)
    }

    /// Changes a card state. An agent does not touch a card held by another. Outside
    /// "in progress", the claim drops.
    pub fn card_move(
        &self,
        account: &str,
        id: &str,
        to: CardState,
        writer: Writer<'_>,
        now: i64,
    ) -> Result<Moved> {
        let tx = self.card_tx()?;
        let moved = move_in(&tx, account, id, to, writer, now)?;
        tx.commit()?;
        Ok(moved)
    }

    /// Blocks with a reason, or unblocks with `None`.
    pub fn card_block(
        &self,
        account: &str,
        id: &str,
        reason: Option<&str>,
        writer: Writer<'_>,
        now: i64,
    ) -> Result<Moved> {
        let tx = self.card_tx()?;
        let moved = block_in(&tx, account, id, reason, writer, now)?;
        tx.commit()?;
        Ok(moved)
    }

    pub fn card_assign(
        &self,
        account: &str,
        id: &str,
        assignee: Option<&str>,
        writer: Writer<'_>,
        now: i64,
    ) -> Result<Moved> {
        let tx = self.card_tx()?;
        let moved = assign_in(&tx, account, id, assignee, writer, now)?;
        tx.commit()?;
        Ok(moved)
    }

    /// Records a card result, and for a delivery its version and proof.
    #[allow(clippy::too_many_arguments)]
    pub fn card_result(
        &self,
        account: &str,
        id: &str,
        result: Option<&str>,
        version: Option<&str>,
        proof: Option<&str>,
        writer: Writer<'_>,
        now: i64,
    ) -> Result<Moved> {
        for text in [result, version, proof].into_iter().flatten() {
            required(text, "result", COMMENT_MAX)?;
        }
        let detail = json!({ "result": result, "version": version, "proof": proof });
        let tx = self.card_tx()?;
        let moved = change_in(&tx, account, id, writer, now, "result", detail, |conn| {
            conn.execute(
                "UPDATE cards SET result = COALESCE(?2, result),
                    delivered_version = COALESCE(?3, delivered_version),
                    delivered_proof = COALESCE(?4, delivered_proof)
                 WHERE id = ?1",
                params![id, result, version, proof],
            )
        })?;
        tx.commit()?;
        Ok(moved)
    }

    /// Removes a card with its reason: it disappears from lists, its history stays.
    pub fn card_retire(
        &self,
        account: &str,
        id: &str,
        reason: &str,
        writer: Writer<'_>,
        now: i64,
    ) -> Result<Moved> {
        let tx = self.card_tx()?;
        let moved = retire_in(&tx, account, id, reason, writer, now)?;
        tx.commit()?;
        Ok(moved)
    }

    pub fn card_comment(
        &self,
        account: &str,
        id: &str,
        author: &str,
        body: &str,
        now: i64,
    ) -> Result<()> {
        let tx = self.card_tx()?;
        comment_in(&tx, account, id, author, body, now)?;
        tx.commit()?;
        Ok(())
    }

    pub fn card_comments(&self, account: &str, id: &str) -> Result<Vec<CardComment>> {
        let mut statement = self.conn().prepare(
            "SELECT at, author, body FROM card_comments
             WHERE account = ?1 AND card_id = ?2 ORDER BY id",
        )?;
        let rows = statement
            .query_map(params![account, id], |row| {
                Ok(CardComment { at: row.get(0)?, author: row.get(1)?, body: row.get(2)? })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn card_history(&self, account: &str, id: &str) -> Result<Vec<CardEntry>> {
        let mut statement = self.conn().prepare(
            "SELECT at, actor, action, detail FROM card_history
             WHERE account = ?1 AND card_id = ?2 ORDER BY id",
        )?;
        let rows = statement
            .query_map(params![account, id], |row| {
                let detail: String = row.get(3)?;
                Ok(CardEntry {
                    at: row.get(0)?,
                    actor: row.get(1)?,
                    action: row.get(2)?,
                    detail: serde_json::from_str(&detail).unwrap_or(Value::Null),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Copies the cards of a plaintext database into this one, which has none yet: the
    /// replacement by a fresh import rebuilds the journal, not the cards.
    pub fn copy_cards_from(&self, source: impl AsRef<Path>) -> Result<()> {
        let source = source.as_ref().display().to_string();
        self.conn()
            .execute("ATTACH DATABASE ?1 AS previous KEY ''", params![source])?;
        let copied = self.copy_attached_cards();
        let detached = self.conn().execute_batch("DETACH DATABASE previous");
        copied?;
        Ok(detached?)
    }

    fn copy_attached_cards(&self) -> Result<()> {
        let tx = self.card_tx()?;
        for table in CARD_TABLES.into_iter().chain(TICKET_TABLES) {
            // Column names come from the old database: a newer version may have
            // added some at the end. A database from before the cards has no table.
            let columns: Vec<String> = tx
                .prepare("SELECT name FROM pragma_table_info(?1, 'previous')")?
                .query_map(params![table], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            if columns.is_empty() {
                continue;
            }
            let columns = columns
                .iter()
                .map(|name| format!("\"{}\"", name.replace('"', "\"\"")))
                .collect::<Vec<_>>()
                .join(", ");
            tx.execute(
                &format!(
                    "INSERT INTO main.{table} ({columns}) SELECT {columns} FROM previous.{table}"
                ),
                [],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blocked_card_is_not_claimed_and_history_cannot_be_rewritten() {
        let store = Store::in_memory().unwrap();
        let new = NewCard { space: "jardin", title: "Tailler la haie", ..Default::default() };
        let id = store.card_add("alice", &new, "alice", 100).unwrap();
        store
            .conn()
            .execute("UPDATE cards SET blocked_reason = 'outil prêté' WHERE id = ?1", [&id])
            .unwrap();
        match store.card_claim("alice", &id, "agent-a", 101).unwrap() {
            Claim::Blocked(reason) => assert_eq!(reason, "outil prêté"),
            other => panic!("{other:?}"),
        }
        assert!(store.conn().execute("DELETE FROM card_history", []).is_err());
        assert!(store.conn().execute("UPDATE card_history SET actor = 'x'", []).is_err());
        assert_eq!(store.card_history("alice", &id).unwrap().len(), 1);
    }
}
