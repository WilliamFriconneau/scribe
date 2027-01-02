// SPDX-License-Identifier: AGPL-3.0-only
//! Tasks in the log (ADR 0002 §2, #386). A `task_saved` event carries a whole task as the card
//! tables hold it, with the history lines the log does not have yet; a `task_commented` event
//! carries one comment.
//!
//! The card tables stay what the current pages and the release to go back to read: a change
//! writes the tables and appends its events in one transaction. An account keeps its tasks in the
//! log once they are imported ([`Store::reconcile_tasks`], or its first task command): before
//! that, no event of a new kind is written. Claims, leases and their tokens are never logged.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, types::ValueRef, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::error::Result;
use crate::event::{Event, EventKind};
use crate::state::{SharedMap, State};
use crate::store::{insert_event, now, Draft, Store};

/// Author of the events a reconciliation appends.
const RECONCILER: &str = "reconcile";

/// A task as the log describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Task {
    pub account: String,
    pub folder: String,
    pub id: String,
    /// The columns of the card, by name (`title`, `body`, `state`, `priority`...).
    pub card: Map<String, Value>,
    /// What the folder bots add to a card.
    pub ticket: Option<Map<String, Value>>,
    pub depends_on: Vec<String>,
    /// Oldest first.
    pub comments: Vec<TaskComment>,
    /// Oldest first.
    pub history: Vec<TaskChange>,
}

impl Task {
    /// A text column of the card.
    pub fn text(&self, column: &str) -> Option<&str> {
        self.card.get(column).and_then(Value::as_str)
    }
}

/// One comment; `row` is its place in the comment table.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskComment {
    pub row: i64,
    pub at: i64,
    pub author: String,
    pub body: String,
}

/// One history line; `detail` is the text stored with it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskChange {
    pub row: i64,
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub detail: String,
}

/// Where an imported event comes from.
#[derive(Serialize, Deserialize)]
struct Import {
    table: String,
    id: String,
    author: String,
    at: i64,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    id: String,
    card: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ticket: Option<Map<String, Value>>,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    history: Vec<TaskChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    import: Option<Import>,
}

#[derive(Serialize, Deserialize)]
struct Commented {
    task: String,
    #[serde(flatten)]
    comment: TaskComment,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    import: Option<Import>,
}

/// An event still to be appended.
pub(crate) struct Pending {
    pub account: String,
    pub folder: String,
    pub kind: EventKind,
    pub actor: String,
    pub payload: Value,
}

/// Replay one task event. A payload that cannot be read is left out, so that one bad task never
/// makes the rest of the memory unreadable: a reconciliation then finds it missing.
pub(crate) fn apply(tasks: &mut SharedMap<(String, String), Task>, event: &Event) {
    let entry = |tasks: &mut SharedMap<(String, String), Task>, id: &str| {
        let task = Task { account: event.account.clone(), folder: event.space.clone(), id: id.to_string(), ..Default::default() };
        tasks.entry((event.account.clone(), id.to_string())).or_insert_with(|| task);
    };
    match event.kind {
        EventKind::TaskSaved => {
            let Ok(saved) = serde_json::from_value::<Saved>(event.payload.clone()) else { return };
            entry(tasks, &saved.id);
            let Some(task) = tasks.get_mut(&(event.account.clone(), saved.id)) else { return };
            task.folder = event.space.clone();
            task.card = saved.card;
            task.ticket = saved.ticket;
            task.depends_on = saved.depends_on;
            for change in saved.history {
                match task.history.binary_search_by_key(&change.row, |held| held.row) {
                    Ok(index) => task.history[index] = change,
                    Err(index) => task.history.insert(index, change),
                }
            }
        }
        EventKind::TaskCommented => {
            let Ok(commented) = serde_json::from_value::<Commented>(event.payload.clone()) else { return };
            entry(tasks, &commented.task);
            let Some(task) = tasks.get_mut(&(event.account.clone(), commented.task)) else { return };
            let comment = commented.comment;
            match task.comments.binary_search_by_key(&comment.row, |held| held.row) {
                Ok(index) => task.comments[index] = comment,
                Err(index) => task.comments.insert(index, comment),
            }
        }
        _ => {}
    }
}

fn flag(account: &str) -> String {
    format!("tasks_in_log:{account}")
}

/// Whether the tasks of the account are kept in the log.
pub(crate) fn logged(conn: &Connection, account: &str) -> Result<bool> {
    let held: Option<i64> = conn
        .query_row("SELECT 1 FROM settings WHERE key = ?1", params![flag(account)], |row| row.get(0))
        .optional()?;
    Ok(held.is_some())
}

fn start_logging(conn: &Connection, account: &str) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
        params![flag(account), now().to_string()],
    )?;
    Ok(())
}

/// The named columns of the one row `sql` selects for `id`.
fn row_of(conn: &Connection, sql: &str, id: &str, without: &[&str]) -> Result<Option<Map<String, Value>>> {
    let mut statement = conn.prepare(sql)?;
    let names: Vec<String> = statement.column_names().map(str::to_string).collect();
    let row = statement
        .query_row(params![id], |row| {
            let mut map = Map::new();
            for (index, name) in names.iter().enumerate() {
                if without.contains(&name.as_str()) {
                    continue;
                }
                let value = match row.get_ref(index)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(number) => json!(number),
                    ValueRef::Real(number) => json!(number),
                    ValueRef::Text(text) | ValueRef::Blob(text) => json!(String::from_utf8_lossy(text)),
                };
                map.insert(name.clone(), value);
            }
            Ok(map)
        })
        .optional()?;
    Ok(row)
}

/// A card as the tables hold it, without its history and comments.
struct Row {
    folder: String,
    card: Map<String, Value>,
    ticket: Option<Map<String, Value>>,
    depends_on: Vec<String>,
}

fn read_card(conn: &Connection, account: &str, id: &str) -> Result<Option<Row>> {
    let folder: Option<String> = conn
        .query_row("SELECT space FROM cards WHERE account = ?1 AND id = ?2", params![account, id], |row| row.get(0))
        .optional()?;
    let Some(folder) = folder else { return Ok(None) };
    let Some(card) = row_of(conn, "SELECT * FROM cards WHERE id = ?1", id, &["id", "account", "space"])? else {
        return Ok(None);
    };
    // The table of the bots module is absent from a database no such build has opened.
    let tickets: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'ticket_meta')",
        [],
        |row| row.get(0),
    )?;
    let ticket = if tickets {
        row_of(conn, "SELECT * FROM ticket_meta WHERE card_id = ?1", id, &["card_id", "account"])?
    } else {
        None
    };
    let depends_on = conn
        .prepare("SELECT depends_on FROM card_deps WHERE card_id = ?1 ORDER BY depends_on")?
        .query_map(params![id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some(Row { folder, card, ticket, depends_on }))
}

const HISTORY: &str = "SELECT id, at, actor, action, detail FROM card_history";

fn change_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskChange> {
    Ok(TaskChange { row: row.get(0)?, at: row.get(1)?, actor: row.get(2)?, action: row.get(3)?, detail: row.get(4)? })
}

const COMMENTS: &str = "SELECT id, at, author, body FROM card_comments";

fn comment_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskComment> {
    Ok(TaskComment { row: row.get(0)?, at: row.get(1)?, author: row.get(2)?, body: row.get(3)? })
}

fn saved(account: &str, id: &str, row: Row, actor: String, history: Vec<TaskChange>, import: Option<Import>) -> Result<Pending> {
    let payload = Saved {
        id: id.to_string(),
        card: row.card,
        ticket: row.ticket,
        depends_on: row.depends_on,
        history,
        import,
    };
    Ok(Pending {
        account: account.to_string(),
        folder: row.folder,
        kind: EventKind::TaskSaved,
        actor,
        payload: serde_json::to_value(payload)?,
    })
}

fn commented(account: &str, folder: String, task: &str, comment: TaskComment, actor: String, import: Option<Import>) -> Result<Pending> {
    let payload = Commented { task: task.to_string(), comment, import };
    Ok(Pending {
        account: account.to_string(),
        folder,
        kind: EventKind::TaskCommented,
        actor,
        payload: serde_json::to_value(payload)?,
    })
}

/// Where the history and the comments stood when a write began. Both tables are append only.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mark {
    history: i64,
    comments: i64,
}

pub(crate) fn mark(conn: &Connection) -> Result<Mark> {
    Ok(conn.query_row(
        "SELECT (SELECT COALESCE(MAX(id), 0) FROM card_history), (SELECT COALESCE(MAX(id), 0) FROM card_comments)",
        [],
        |row| Ok(Mark { history: row.get(0)?, comments: row.get(1)? }),
    )?)
}

/// The events of what was written since `mark`: every card with a new history line or named in
/// `touched` (account, card), then every new comment.
pub(crate) fn changes(conn: &Connection, mark: Mark, touched: &BTreeSet<(String, String)>) -> Result<Vec<Pending>> {
    let mut order: Vec<(String, String)> = Vec::new();
    let mut lines: BTreeMap<(String, String), Vec<TaskChange>> = BTreeMap::new();
    let mut statement = conn.prepare(
        "SELECT id, at, actor, action, detail, account, card_id FROM card_history WHERE id > ?1 ORDER BY id",
    )?;
    let mut rows = statement.query(params![mark.history])?;
    while let Some(row) = rows.next()? {
        let key: (String, String) = (row.get(5)?, row.get(6)?);
        if !lines.contains_key(&key) {
            order.push(key.clone());
        }
        lines.entry(key).or_default().push(change_row(row)?);
    }
    order.extend(touched.iter().filter(|key| !lines.contains_key(*key)).cloned());

    let mut pending = Vec::new();
    for key in order {
        let Some(row) = read_card(conn, &key.0, &key.1)? else { continue };
        let history = lines.remove(&key).unwrap_or_default();
        let actor = history.last().map_or_else(|| key.0.clone(), |change| change.actor.clone());
        pending.push(saved(&key.0, &key.1, row, actor, history, None)?);
    }
    let mut statement = conn.prepare(
        "SELECT m.id, m.at, m.author, m.body, m.account, m.card_id, c.space
         FROM card_comments m JOIN cards c ON c.id = m.card_id AND c.account = m.account
         WHERE m.id > ?1 ORDER BY m.id",
    )?;
    let mut rows = statement.query(params![mark.comments])?;
    while let Some(row) = rows.next()? {
        let comment = comment_row(row)?;
        let (account, task, folder): (String, String, String) = (row.get(4)?, row.get(5)?, row.get(6)?);
        let actor = comment.author.clone();
        pending.push(commented(&account, folder, &task, comment, actor, None)?);
    }
    Ok(pending)
}

/// Append the events of what a card transaction wrote, for the accounts that keep their tasks in
/// the log.
pub(crate) fn write_through(conn: &Connection, mark: Mark, touched: &BTreeSet<(String, String)>) -> Result<()> {
    for event in changes(conn, mark, touched)? {
        if logged(conn, &event.account)? {
            insert_event(conn, &event.account, &event.folder, event.kind, &event.actor, now(), event.payload)?;
        }
    }
    Ok(())
}

/// A task on which the log and the tables differ.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskDifference {
    pub task: String,
    /// Names only, never content: `missing`, `folder`, `card.title`, `history`, `comment 12`...
    pub what: Vec<String>,
    /// Found in the log only: reported, never removed.
    pub log_only: bool,
}

/// What a reconciliation found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskReport {
    /// Cards and comments of the tables.
    pub tasks: usize,
    pub comments: usize,
    /// As found, before anything was appended.
    pub differences: Vec<TaskDifference>,
    pub appended: usize,
}

/// Names of the columns that differ; an absent column reads as null.
pub(crate) fn differing(prefix: &str, first: &Map<String, Value>, second: &Map<String, Value>) -> Vec<String> {
    let names: BTreeSet<&String> = first.keys().chain(second.keys()).collect();
    names
        .into_iter()
        .filter(|name| first.get(*name).unwrap_or(&Value::Null) != second.get(*name).unwrap_or(&Value::Null))
        .map(|name| format!("{prefix}.{name}"))
        .collect()
}

/// Compare the replayed log with the tables, and the events that would add what the log lacks.
fn compare(state: &State, conn: &Connection, account: &str) -> Result<(TaskReport, Vec<Pending>)> {
    let mut report = TaskReport::default();
    let mut pending = Vec::new();
    let mut comments = Vec::new();
    let ids: Vec<String> = conn
        .prepare("SELECT id FROM cards WHERE account = ?1 ORDER BY created_at, rank, id")?
        .query_map(params![account], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in &ids {
        let Some(row) = read_card(conn, account, id)? else { continue };
        let history = conn
            .prepare(&format!("{HISTORY} WHERE account = ?1 AND card_id = ?2 ORDER BY id"))?
            .query_map(params![account, id], change_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let written = conn
            .prepare(&format!("{COMMENTS} WHERE account = ?1 AND card_id = ?2 ORDER BY id"))?
            .query_map(params![account, id], comment_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        report.tasks += 1;
        report.comments += written.len();

        let held = state.tasks.get(&(account.to_string(), id.clone()));
        let mut what = Vec::new();
        let mut only_in_log = Vec::new();
        let missing: Vec<TaskChange> = match held {
            // A task known only by a comment has no card yet.
            Some(task) if !task.card.is_empty() => {
                if task.folder != row.folder {
                    what.push("folder".to_string());
                }
                what.extend(differing("card", &task.card, &row.card));
                let none = Map::new();
                what.extend(differing("ticket", task.ticket.as_ref().unwrap_or(&none), row.ticket.as_ref().unwrap_or(&none)));
                if task.depends_on != row.depends_on {
                    what.push("depends_on".to_string());
                }
                if task.history.iter().any(|line| !history.iter().any(|other| other.row == line.row)) {
                    only_in_log.push("history".to_string());
                }
                let missing: Vec<TaskChange> =
                    history.iter().filter(|line| !task.history.contains(line)).cloned().collect();
                if !missing.is_empty() {
                    what.push("history".to_string());
                }
                missing
            }
            _ => {
                what.push("missing".to_string());
                history.clone()
            }
        };
        let created_at = row.card.get("created_at").and_then(Value::as_i64).unwrap_or_default();
        let author = row
            .ticket
            .as_ref()
            .and_then(|ticket| ticket.get("created_by"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| history.first().map(|line| line.actor.clone()))
            .unwrap_or_else(|| account.to_string());
        let folder = row.folder.clone();
        if !what.is_empty() {
            let import = Import { table: "cards".into(), id: id.clone(), author, at: created_at };
            pending.push(saved(account, id, row, RECONCILER.into(), missing, Some(import))?);
        }
        let held = held.map(|task| task.comments.as_slice()).unwrap_or_default();
        if held.iter().any(|comment| !written.iter().any(|other| other.row == comment.row)) {
            only_in_log.push("comment".to_string());
        }
        for comment in written.into_iter().filter(|comment| !held.contains(comment)) {
            what.push(format!("comment {}", comment.row));
            let import = Import {
                table: "card_comments".into(),
                id: comment.row.to_string(),
                author: comment.author.clone(),
                at: comment.at,
            };
            comments.push(commented(account, folder.clone(), id, comment, RECONCILER.into(), Some(import))?);
        }
        if !what.is_empty() {
            report.differences.push(TaskDifference { task: id.clone(), what, log_only: false });
        }
        if !only_in_log.is_empty() {
            report.differences.push(TaskDifference { task: id.clone(), what: only_in_log, log_only: true });
        }
    }
    let known: BTreeSet<&String> = ids.iter().collect();
    for ((owner, id), _) in state.tasks.iter() {
        if owner == account && !known.contains(id) {
            report.differences.push(TaskDifference { task: id.clone(), what: vec!["task".into()], log_only: true });
        }
    }
    pending.extend(comments);
    Ok((report, pending))
}

/// Inside an open write: append what the log lacks and keep the tasks of the account in it from
/// now on.
fn import(draft: &mut Draft<'_>, account: &str, pending: Vec<Pending>) -> Result<()> {
    for event in pending {
        draft.append(account, &event.folder, event.kind, &event.actor, now(), event.payload)?;
    }
    start_logging(draft.conn(), account)
}

/// Before a task command: a log that keeps tasks holds all of them.
pub(crate) fn ensure_logged(draft: &mut Draft<'_>, account: &str) -> Result<()> {
    if logged(draft.conn(), account)? {
        return Ok(());
    }
    let (_, pending) = compare(draft.state(), draft.conn(), account)?;
    import(draft, account, pending)
}

impl Store {
    /// Compare the tasks of the log with the card tables of the account, every field. With
    /// `append`, add to the log what it lacks (the import, the first time) and keep it up to date
    /// from then on; without, write nothing.
    pub fn reconcile_tasks(&mut self, account: &str, append: bool) -> Result<TaskReport> {
        self.draft(|draft| {
            let (mut report, pending) = compare(draft.state(), draft.conn(), account)?;
            if append {
                report.appended = pending.len();
                import(draft, account, pending)?;
            }
            Ok(report)
        })
    }
}
