// SPDX-License-Identifier: AGPL-3.0-only
//! Write path of the memory core (ADR 0002 §4, #384).
//!
//! A [`Command`] is checked against the log as it stands under the write lock, becomes events of
//! the kinds the current release already writes, and is committed in the same transaction as
//! what is projected from them (the bot of a folder). The commands of one call are all written,
//! or none of them.
//!
//! Keys, perimeters, write rules and the guards on text stay with the caller.

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::values::{check_columns, check_name, check_time, check_values, fold};
use super::Memory;
#[cfg(feature = "bots")]
use crate::bots::exchanges::{self, Exchange};
#[cfg(feature = "bots")]
use crate::bots::write::{self as chat, RunEnd};
use crate::cards::{self, CardState, Moved, NewCard, Writer as CardWriter};
use crate::error::{Error, Result};
use crate::event::{EventKind, NotePayload};
use crate::state::{Base, BaseColumn, BaseRow, FileStatus, Note, NoteStatus, RowStatus, State};
use crate::store::{now, Draft, Store};
use crate::tasks;

/// Longest name of a table.
const TABLE_NAME_MAX: usize = 80;
/// Space of the events that belong to no folder (aliases).
const INSTANCE: &str = "_instance";

/// The text of a new note.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NoteText {
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub links: Vec<String>,
    pub source: Option<String>,
    pub pinned: bool,
    /// Creation time, now when absent.
    pub at: Option<i64>,
}

/// What an edit changes; `None` keeps the current value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NoteEdit {
    pub title: Option<String>,
    pub body: Option<String>,
    pub tags: Option<Vec<String>>,
    pub links: Option<Vec<String>>,
    pub source: Option<String>,
    pub pinned: Option<bool>,
}

/// A row to add. `origin` is the `[app, id]` of the writer: sending it again adds nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewRow {
    /// Chosen by the caller, who may report it; made here when absent.
    pub id: Option<String>,
    pub values: Map<String, Value>,
    /// Capture time, now when absent.
    pub at: Option<i64>,
    pub origin: Option<(String, String)>,
    pub author: String,
    pub source: String,
}

/// A file whose content the caller has already stored under its SHA-256.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewFile {
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub sha256: String,
    pub preview: Option<String>,
    pub note: Option<String>,
    /// The active file of the same folder that this one supersedes.
    pub replaces: Option<String>,
}

/// Who changes a task.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum TaskBy {
    /// The person of the account: never stopped by a claim.
    #[default]
    Person,
    /// An agent, with the token of its claim if it has one: stopped by the claim of another.
    Agent { token: Option<String> },
}

/// One change to the memory. Folders are named. A note is addressed by folder and identifier (a
/// moved note keeps its identifier), a table, a row or a file by identifier.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Create a folder, bring a retired one back, or set its label and parent (the values to keep).
    SaveFolder { folder: String, label: Option<String>, parent: Option<String> },
    RetireFolder { folder: String },
    /// `note: None` removes the alias.
    SetAlias { alias: String, note: Option<String> },
    CreateNote { folder: String, id: Option<String>, text: NoteText },
    /// A new version under a new identifier: the old one is replaced and hands over its links and
    /// its pin.
    ReplaceNote {
        folder: String,
        note: String,
        id: Option<String>,
        title: String,
        body: String,
        tags: Option<Vec<String>>,
        source: Option<String>,
    },
    /// A new version under the same identifier.
    EditNote { folder: String, note: String, edit: NoteEdit },
    RetractNote { folder: String, note: String },
    RestoreNote { folder: String, note: String },
    /// A state note (tag `etat`) that still holds.
    ConfirmNote { folder: String, note: String },
    MoveNote { folder: String, note: String, to: String },
    CreateTable { folder: String, name: String, columns: Vec<BaseColumn> },
    AddRows { table: String, rows: Vec<NewRow> },
    ReplaceRow { row: String, values: Map<String, Value>, author: String, source: String, reason: String },
    RetireRow { row: String, reason: String },
    DropTable { table: String, reason: String },
    StoreFile { folder: String, file: NewFile },
    RetireFile { file: String, reason: String },
    /// A task at the end of the list of its folder. Claims are not memory: they stay with
    /// [`Store::card_claim`], and what a repeat brings back is the caller's.
    AddTask { folder: String, title: String, body: String, priority: i64, due: Option<String>, repeats: Option<String> },
    MoveTask { task: String, state: CardState, by: TaskBy },
    AssignTask { task: String, assignee: Option<String>, by: TaskBy },
    /// `reason: None` unblocks.
    BlockTask { task: String, reason: Option<String>, by: TaskBy },
    CommentTask { task: String, body: String },
    RetireTask { task: String, reason: String, by: TaskBy },
    /// A chat message of a folder; `role` is `user`, `assistant`, `system` or `tool`.
    #[cfg(feature = "bots")]
    PostMessage { folder: String, role: String, text: String, run: Option<i64> },
    /// A run of the bot of a folder, open until [`Command::FinishRun`].
    #[cfg(feature = "bots")]
    StartRun { folder: String, provider: String, model: Option<String>, parent: Option<i64> },
    #[cfg(feature = "bots")]
    FinishRun { run: i64, end: RunEnd, input_tokens: u64, output_tokens: u64, error: Option<String> },
    /// The answer to an approval or to a widget, taken once: sent again, it writes nothing.
    #[cfg(feature = "bots")]
    AnswerWidget { folder: String, widget: String, kind: String, action: String },
}

/// What one command did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Receipt {
    /// The folder, alias, note, table or file written; for rows, one identifier per row sent.
    pub ids: Vec<String>,
    /// Events appended: 0 when there was nothing to change.
    pub events: usize,
}

/// Why a command was refused. Nothing of the call is written.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("unknown folder \"{0}\"")]
    UnknownFolder(String),
    #[error("the folder \"{0}\" is retired")]
    RetiredFolder(String),
    #[error("a folder name is made of lowercase letters, digits and hyphens")]
    FolderName,
    #[error("a folder cannot go under itself or under one of its subfolders")]
    FolderCycle,
    #[error("the folder is not empty: {notes} notes, {tables} tables, {folders} subfolders, {tasks} unfinished tasks")]
    FolderNotEmpty { notes: usize, tables: usize, folders: usize, tasks: usize },
    #[error("an alias is 3 to 64 letters, digits, - _ .")]
    AliasName,
    #[error("unknown alias \"{0}\"")]
    UnknownAlias(String),
    #[error("unknown note \"{0}\"")]
    UnknownNote(String),
    #[error("the note \"{0}\" is retired or replaced")]
    NoteNotActive(String),
    #[error("the note \"{0}\" already has a newer version")]
    NoteReplaced(String),
    #[error("the note \"{0}\" is not retired")]
    NoteNotRetracted(String),
    #[error("the note \"{0}\" is not a state note")]
    NotStateNote(String),
    #[error("the identifier \"{0}\" is already used")]
    IdTaken(String),
    #[error("unknown table \"{0}\"")]
    UnknownTable(String),
    #[error("a table of that name already exists")]
    TableExists,
    #[error("the table still has {0} active rows")]
    TableNotEmpty(usize),
    #[error("unknown row \"{0}\"")]
    UnknownRow(String),
    #[error("the row \"{0}\" is no longer active")]
    RowNotActive(String),
    #[error("unknown file \"{0}\"")]
    UnknownFile(String),
    #[error("the file \"{0}\" is no longer active")]
    FileNotActive(String),
    #[error("unknown task \"{0}\"")]
    UnknownTask(String),
    #[error("\"{0}\" holds the task")]
    TaskHeld(String),
    #[error("the claim on the task \"{0}\" is lost")]
    TaskClaimLost(String),
    #[error("{0}")]
    Invalid(String),
}

fn refused<T>(refusal: Refusal) -> Result<T> {
    Err(Error::Refused(refusal))
}

fn invalid(message: String) -> Error {
    Error::Refused(Refusal::Invalid(message))
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

impl Memory {
    /// Apply `commands` to the memory of `account` as `actor`, in one transaction: one receipt per
    /// command, or an error and an untouched database.
    pub fn write(store: &mut Store, account: &str, actor: &str, commands: &[Command]) -> Result<Vec<Receipt>> {
        store.draft(|draft| {
            let mut writer = Writer { draft, account, actor };
            commands.iter().map(|command| writer.run(command)).collect()
        })
    }
}

struct Writer<'w, 'c> {
    draft: &'w mut Draft<'c>,
    account: &'w str,
    actor: &'w str,
}

impl Writer<'_, '_> {
    fn run(&mut self, command: &Command) -> Result<Receipt> {
        let before = self.draft.appended();
        let ids = self.apply(command)?;
        Ok(Receipt { ids, events: self.draft.appended() - before })
    }

    fn state(&self) -> &State {
        self.draft.state()
    }

    fn append(&mut self, space: &str, kind: EventKind, payload: Value) -> Result<()> {
        self.append_at(space, kind, now(), payload)
    }

    fn append_at(&mut self, space: &str, kind: EventKind, at: i64, payload: Value) -> Result<()> {
        self.draft.append(self.account, space, kind, self.actor, at, payload)
    }

    fn append_note(&mut self, space: &str, kind: EventKind, payload: &NotePayload) -> Result<()> {
        self.append(space, kind, serde_json::to_value(payload)?)
    }

    fn apply(&mut self, command: &Command) -> Result<Vec<String>> {
        match command {
            Command::SaveFolder { folder, label, parent } => self.save_folder(folder, label.as_deref(), parent.as_deref()),
            Command::RetireFolder { folder } => self.retire_folder(folder),
            Command::SetAlias { alias, note } => self.set_alias(alias, note.as_deref()),
            Command::CreateNote { folder, id, text } => self.create_note(folder, id.as_deref(), text),
            Command::ReplaceNote { folder, note, id, title, body, tags, source } => {
                let old = self.latest(folder, note)?;
                if !is_live(&old) {
                    return refused(Refusal::NoteNotActive(old.id));
                }
                let id = self.free_id(folder, id.as_deref())?;
                let payload = NotePayload {
                    note_id: Some(id.clone()),
                    title: title.clone(),
                    body: body.clone(),
                    tags: tags.clone().unwrap_or_else(|| old.tags.clone()),
                    links: old.links.clone(),
                    source: source.clone(),
                    pinned: old.pinned,
                    replaces: Some(old.id.clone()),
                };
                self.append_note(folder, EventKind::NoteCreated, &payload)?;
                // The pin follows the new version.
                if old.pinned {
                    let mut unpinned = self.note(folder, &old.id).map(payload_of)?;
                    unpinned.pinned = false;
                    self.append_note(folder, EventKind::NoteUpdated, &unpinned)?;
                }
                Ok(vec![id])
            }
            Command::EditNote { folder, note, edit } => {
                let old = self.latest(folder, note)?;
                if old.status == NoteStatus::Retracted || (edit.pinned.is_some() && !is_live(&old)) {
                    return refused(Refusal::NoteNotActive(old.id));
                }
                let mut payload = payload_of(&old);
                if let Some(title) = &edit.title {
                    payload.title = title.clone();
                }
                if let Some(body) = &edit.body {
                    payload.body = body.clone();
                }
                if let Some(tags) = &edit.tags {
                    payload.tags = tags.clone();
                }
                if let Some(links) = &edit.links {
                    payload.links = links.clone();
                }
                if edit.source.is_some() {
                    payload.source = edit.source.clone();
                }
                if let Some(pinned) = edit.pinned {
                    payload.pinned = pinned;
                }
                self.append_note(folder, EventKind::NoteUpdated, &payload)?;
                Ok(vec![old.id])
            }
            Command::RetractNote { folder, note } => {
                let old = self.note(folder, note)?;
                if old.status != NoteStatus::Retracted {
                    let payload = NotePayload { note_id: Some(note.clone()), ..Default::default() };
                    self.append_note(folder, EventKind::NoteRetracted, &payload)?;
                }
                Ok(vec![note.clone()])
            }
            Command::RestoreNote { folder, note } => {
                let old = self.note(folder, note)?.clone();
                if old.status != NoteStatus::Retracted {
                    return refused(Refusal::NoteNotRetracted(old.id));
                }
                // Neither this note nor its predecessor may end up with two live versions.
                let forks = self.has_successor(&old.id, &old.id)
                    || old.replaces.as_deref().is_some_and(|previous| self.has_successor(previous, &old.id));
                if forks {
                    return refused(Refusal::NoteReplaced(old.id));
                }
                self.append_note(folder, EventKind::NoteUpdated, &payload_of(&old))?;
                Ok(vec![old.id])
            }
            Command::ConfirmNote { folder, note } => {
                let old = self.latest(folder, note)?;
                if !old.tags.iter().any(|tag| tag == "etat") {
                    return refused(Refusal::NotStateNote(old.id));
                }
                if !is_live(&old) {
                    return refused(Refusal::NoteNotActive(old.id));
                }
                let payload = NotePayload { note_id: Some(old.id.clone()), ..Default::default() };
                self.append_note(folder, EventKind::NoteConfirmed, &payload)?;
                Ok(vec![old.id])
            }
            Command::MoveNote { folder, note, to } => self.move_note(folder, note, to),
            Command::CreateTable { folder, name, columns } => self.create_table(folder, name, columns),
            Command::AddRows { table, rows } => self.add_rows(table, rows),
            Command::ReplaceRow { row, values, author, source, reason } => {
                let (base, previous) = self.active_row(row)?;
                let values = check_values(&base.columns, values).map_err(invalid)?;
                let id = new_id();
                let new = json!({
                    "id": id, "values": values, "at": previous.at, "author": author, "source": source, "origin": null,
                });
                let payload = json!({ "base": base.id, "row": previous.id, "reason": reason, "new": new });
                let space = base.space.clone();
                self.append(&space, EventKind::RowSuperseded, payload)?;
                Ok(vec![id])
            }
            Command::RetireRow { row, reason } => {
                let (base, _) = self.active_row(row)?;
                let (space, payload) = (base.space.clone(), json!({ "base": base.id, "row": row, "reason": reason }));
                self.append(&space, EventKind::RowRetired, payload)?;
                Ok(vec![row.clone()])
            }
            Command::DropTable { table, reason } => {
                let base = self.table(table)?;
                if base.active_count() > 0 {
                    return refused(Refusal::TableNotEmpty(base.active_count()));
                }
                let (space, payload) = (base.space.clone(), json!({ "base": base.id, "reason": reason }));
                self.append(&space, EventKind::BaseDropped, payload)?;
                Ok(vec![table.clone()])
            }
            Command::StoreFile { folder, file } => self.store_file(folder, file),
            Command::RetireFile { file, reason } => {
                if reason.trim().is_empty() {
                    return Err(invalid("A reason is needed to retire a file".into()));
                }
                let space = self.active_file(file)?;
                self.append(&space, EventKind::FileRetired, json!({ "id": file, "reason": reason }))?;
                Ok(vec![file.clone()])
            }
            Command::AddTask { folder, title, body, priority, due, repeats } => {
                self.open_folder(folder)?;
                if repeats.as_deref().is_some_and(|every| !matches!(every, "day" | "week" | "month")) {
                    return Err(invalid("A task repeats every day, week or month".into()));
                }
                let new = NewCard {
                    space: folder,
                    title,
                    body,
                    priority: *priority,
                    due: due.as_deref(),
                    repeats: repeats.as_deref(),
                };
                let (account, actor) = (self.account, self.actor);
                self.task(|conn| cards::add_in(conn, account, &[(new, Vec::new())], actor, now()))
            }
            Command::MoveTask { task, state, by } => {
                self.change_task(task, by, |conn, account, writer| cards::move_in(conn, account, task, *state, writer, now()))
            }
            Command::AssignTask { task, assignee, by } => self.change_task(task, by, |conn, account, writer| {
                cards::assign_in(conn, account, task, assignee.as_deref(), writer, now())
            }),
            Command::BlockTask { task, reason, by } => self.change_task(task, by, |conn, account, writer| {
                cards::block_in(conn, account, task, reason.as_deref(), writer, now())
            }),
            Command::RetireTask { task, reason, by } => self.change_task(task, by, |conn, account, writer| {
                cards::retire_in(conn, account, task, reason, writer, now())
            }),
            Command::CommentTask { task, body } => {
                let (account, actor) = (self.account, self.actor);
                self.task(|conn| cards::comment_in(conn, account, task, actor, body, now()))
                    .map_err(|error| task_error(task, error))?;
                Ok(vec![task.clone()])
            }
            #[cfg(feature = "bots")]
            Command::PostMessage { folder, role, text, run } => {
                if !["user", "assistant", "system", "tool"].contains(&role.as_str()) {
                    return Err(invalid("A message comes from the user, the assistant, the system or a tool".into()));
                }
                let account = self.account;
                self.open_chat(folder)?;
                if let Some(run) = run {
                    self.run_of(*run, Some(folder))?;
                }
                let id = chat::add_message_in(self.draft.conn(), account, folder, *run, role, text, "[]", now())?;
                self.exchange(Exchange::Message, id)
            }
            #[cfg(feature = "bots")]
            Command::StartRun { folder, provider, model, parent } => {
                if provider.is_empty() {
                    return Err(invalid("A run names its provider".into()));
                }
                let account = self.account;
                self.open_chat(folder)?;
                if let Some(parent) = parent {
                    self.run_of(*parent, None)?;
                }
                let model = model.as_deref();
                let id = chat::run_start_in(self.draft.conn(), account, folder, *parent, provider, model, now())?;
                self.exchange(Exchange::Run, id)
            }
            #[cfg(feature = "bots")]
            Command::FinishRun { run, end, input_tokens, output_tokens, error } => {
                let account = self.account;
                exchanges::ensure_logged(self.draft, account)?;
                self.run_of(*run, None)?;
                let error = error.as_deref();
                chat::run_finish_in(self.draft.conn(), account, *run, *end, *input_tokens, *output_tokens, error, now())?;
                self.exchange(Exchange::Run, *run)
            }
            #[cfg(feature = "bots")]
            Command::AnswerWidget { folder, widget, kind, action } => {
                let account = self.account;
                self.open_chat(folder)?;
                let detail = json!({ "action": action, "kind": kind });
                match chat::widget_settle_in(self.draft.conn(), account, folder, widget, &detail, now())? {
                    Some(id) => self.exchange(Exchange::Decision, id),
                    None => Ok(Vec::new()),
                }
            }
        }
    }

    // Exchanges

    /// An open folder with a live bot, in a log that holds the exchanges of the account.
    #[cfg(feature = "bots")]
    fn open_chat(&mut self, folder: &str) -> Result<()> {
        self.open_folder(folder)?;
        let account = self.account;
        exchanges::ensure_logged(self.draft, account)?;
        let conn = self.draft.conn();
        crate::bots::lifecycle::insert_bot(conn, account, folder, now())?;
        let retired: Option<i64> = conn.query_row(
            "SELECT retired_at FROM bots WHERE account = ?1 AND space = ?2",
            rusqlite::params![account, folder],
            |row| row.get(0),
        )?;
        if retired.is_some() {
            return refused(Refusal::RetiredFolder(folder.into()));
        }
        Ok(())
    }

    #[cfg(feature = "bots")]
    fn run_of(&self, run: i64, folder: Option<&str>) -> Result<()> {
        let found: bool = self.draft.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM bot_runs WHERE id = ?1 AND account = ?2 AND (?3 IS NULL OR space = ?3))",
            rusqlite::params![run, self.account, folder],
            |row| row.get(0),
        )?;
        if !found {
            return Err(invalid(format!("unknown run {run}")));
        }
        Ok(())
    }

    /// Append the event of the row just written.
    #[cfg(feature = "bots")]
    fn exchange(&mut self, exchange: Exchange, row: i64) -> Result<Vec<String>> {
        if let Some(event) = exchanges::event_of(self.draft.conn(), self.account, exchange, row)? {
            self.append(&event.folder, event.kind, event.payload)?;
        }
        Ok(vec![row.to_string()])
    }

    // Tasks

    /// Run `write` on the card tables and append the events of what it wrote, in this write.
    fn task<T>(&mut self, write: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        tasks::ensure_logged(self.draft, self.account)?;
        let conn = self.draft.conn();
        let mark = tasks::mark(conn)?;
        let answer = write(conn).map_err(|error| match error {
            Error::Invalid(message) => invalid(message),
            other => other,
        })?;
        for event in tasks::changes(conn, mark, &Default::default())? {
            self.append(&event.folder, event.kind, event.payload)?;
        }
        Ok(answer)
    }

    fn change_task(
        &mut self,
        task: &str,
        by: &TaskBy,
        change: impl FnOnce(&Connection, &str, CardWriter<'_>) -> Result<Moved>,
    ) -> Result<Vec<String>> {
        let (account, actor) = (self.account, self.actor);
        let writer = match by {
            TaskBy::Person => CardWriter::Person(actor),
            TaskBy::Agent { token } => CardWriter::Agent { name: actor, token: Option::as_deref(token) },
        };
        match self.task(|conn| change(conn, account, writer)).map_err(|error| task_error(task, error))? {
            Moved::Done => Ok(vec![task.to_string()]),
            Moved::Held(holder) => refused(Refusal::TaskHeld(holder.agent)),
            Moved::Lost => refused(Refusal::TaskClaimLost(task.to_string())),
        }
    }

    // Folders

    fn known_folder(&self, folder: &str) -> bool {
        self.state().spaces.contains_key(&(self.account.to_string(), folder.to_string()))
    }

    /// A folder that exists and is not retired: what new content needs.
    fn open_folder(&self, folder: &str) -> Result<()> {
        if !self.known_folder(folder) {
            return refused(Refusal::UnknownFolder(folder.into()));
        }
        if self.state().is_retired(self.account, folder) {
            return refused(Refusal::RetiredFolder(folder.into()));
        }
        Ok(())
    }

    fn parent_of(&self, folder: &str) -> Option<&str> {
        self.state()
            .spaces
            .get(&(self.account.to_string(), folder.to_string()))
            .and_then(|space| space.parent.as_deref())
    }

    /// Whether `folder` is `start` or one of the folders above it.
    fn is_above(&self, folder: &str, start: &str) -> bool {
        let mut seen = std::collections::BTreeSet::new();
        let mut cursor = Some(start);
        while let Some(name) = cursor {
            if name == folder {
                return true;
            }
            if !seen.insert(name) {
                return false;
            }
            cursor = self.parent_of(name);
        }
        false
    }

    fn save_folder(&mut self, folder: &str, label: Option<&str>, parent: Option<&str>) -> Result<Vec<String>> {
        let known = self.state().spaces.get(&(self.account.to_string(), folder.to_string()));
        let plain = !folder.is_empty() && folder.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if known.is_none() && !plain {
            return refused(Refusal::FolderName);
        }
        if known.is_some_and(|space| space.label.as_deref() == label && space.parent.as_deref() == parent)
            && !self.state().is_retired(self.account, folder)
        {
            return Ok(vec![folder.to_string()]);
        }
        // Only a new attachment is checked: a change of label keeps the parent as it is.
        if let Some(parent) = parent.filter(|parent| self.parent_of(folder) != Some(*parent)) {
            if self.is_above(folder, parent) {
                return refused(Refusal::FolderCycle);
            }
            self.open_folder(parent)?;
        }
        self.append(folder, EventKind::SpaceLabeled, json!({ "label": label, "parent": parent }))?;
        Ok(vec![folder.to_string()])
    }

    fn retire_folder(&mut self, folder: &str) -> Result<Vec<String>> {
        if !self.known_folder(folder) {
            return refused(Refusal::UnknownFolder(folder.into()));
        }
        let state = self.state();
        if state.is_retired(self.account, folder) {
            return Ok(vec![folder.to_string()]);
        }
        let notes = state
            .notes_in(self.account, folder)
            .into_iter()
            .filter(|note| is_live(note) && !note.tags.iter().any(|tag| tag == "todo"))
            .count();
        let tables = state.live_bases(self.account).filter(|base| base.space == folder).count();
        let folders = state
            .spaces
            .values()
            .filter(|space| space.account == self.account && space.parent.as_deref() == Some(folder))
            .filter(|space| !state.is_retired(self.account, &space.space))
            .count();
        let tasks = self.draft.open_cards(self.account, folder)?;
        if notes + tables + folders + tasks > 0 {
            return refused(Refusal::FolderNotEmpty { notes, tables, folders, tasks });
        }
        self.append(folder, EventKind::SpaceRetired, json!({}))?;
        Ok(vec![folder.to_string()])
    }

    fn set_alias(&mut self, alias: &str, note: Option<&str>) -> Result<Vec<String>> {
        let alias = alias.to_lowercase();
        match note {
            Some(note) => {
                let plain = (3..=64).contains(&alias.len())
                    && alias.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
                if !plain {
                    return refused(Refusal::AliasName);
                }
                if !self.state().notes.values().any(|held| held.account == self.account && held.id == note) {
                    return refused(Refusal::UnknownNote(note.into()));
                }
            }
            None => {
                if !self.state().aliases.contains_key(&alias) {
                    return refused(Refusal::UnknownAlias(alias));
                }
            }
        }
        let payload = json!({ "name": alias, "id": note.unwrap_or("") });
        self.append(INSTANCE, EventKind::AliasDefined, payload)?;
        Ok(vec![alias])
    }

    // Notes

    fn note(&self, folder: &str, id: &str) -> Result<&Note> {
        self.state()
            .note(self.account, folder, id)
            .ok_or_else(|| Error::Refused(Refusal::UnknownNote(id.into())))
    }

    /// Whether a version other than `except` replaces `previous` and is not retired.
    fn has_successor(&self, previous: &str, except: &str) -> bool {
        self.state().notes.values().any(|note| {
            note.account == self.account
                && note.id != except
                && note.replaces.as_deref() == Some(previous)
                && note.status != NoteStatus::Retracted
        })
    }

    /// The note, when no newer version of it is around: writing over an older one would fork it.
    fn latest(&self, folder: &str, id: &str) -> Result<Note> {
        let note = self.note(folder, id)?;
        if self.has_successor(id, id) {
            return refused(Refusal::NoteReplaced(id.into()));
        }
        Ok(note.clone())
    }

    fn free_id(&self, folder: &str, id: Option<&str>) -> Result<String> {
        match id {
            None => Ok(new_id()),
            Some("") => Err(invalid("An identifier cannot be empty".into())),
            Some(id) if self.state().note(self.account, folder, id).is_some() => refused(Refusal::IdTaken(id.into())),
            Some(id) => Ok(id.to_string()),
        }
    }

    fn create_note(&mut self, folder: &str, id: Option<&str>, text: &NoteText) -> Result<Vec<String>> {
        self.open_folder(folder)?;
        let id = self.free_id(folder, id)?;
        let payload = NotePayload {
            note_id: Some(id.clone()),
            title: text.title.clone(),
            body: text.body.clone(),
            tags: text.tags.clone(),
            links: text.links.clone(),
            source: text.source.clone(),
            pinned: text.pinned,
            replaces: None,
        };
        self.append_at(folder, EventKind::NoteCreated, text.at.unwrap_or_else(now), serde_json::to_value(payload)?)?;
        Ok(vec![id])
    }

    /// The same identifier is created in the target folder with its versions, then retired where
    /// it was.
    fn move_note(&mut self, folder: &str, id: &str, to: &str) -> Result<Vec<String>> {
        let note = self.latest(folder, id)?;
        if !is_live(&note) {
            return refused(Refusal::NoteNotActive(note.id));
        }
        if folder == to {
            return Ok(vec![note.id]);
        }
        self.open_folder(to)?;
        for version in &note.history {
            let mut payload = payload_of(&note);
            payload.title = version.title.clone();
            payload.body = version.body.clone();
            payload.tags = version.tags.clone();
            self.append_at(to, EventKind::NoteUpdated, version.at, serde_json::to_value(payload)?)?;
        }
        let kind = if note.history.is_empty() { EventKind::NoteCreated } else { EventKind::NoteUpdated };
        self.append_at(to, kind, note.updated_at, serde_json::to_value(payload_of(&note))?)?;
        let retracted = NotePayload { note_id: Some(note.id.clone()), ..Default::default() };
        self.append_note(folder, EventKind::NoteRetracted, &retracted)?;
        Ok(vec![note.id])
    }

    // Tables and rows

    fn table(&self, id: &str) -> Result<&Base> {
        self.state()
            .live_bases(self.account)
            .find(|base| base.id == id)
            .ok_or_else(|| Error::Refused(Refusal::UnknownTable(id.into())))
    }

    /// A row that can still change, with its table.
    fn active_row(&self, id: &str) -> Result<(&Base, &BaseRow)> {
        let found = self
            .state()
            .bases
            .values()
            .filter(|base| base.account == self.account)
            .find_map(|base| base.row_by_id(id).map(|row| (base, row)));
        match found {
            None => refused(Refusal::UnknownRow(id.into())),
            Some((base, row)) if base.is_dropped() || row.status != RowStatus::Active => {
                refused(Refusal::RowNotActive(id.into()))
            }
            Some(found) => Ok(found),
        }
    }

    fn create_table(&mut self, folder: &str, name: &str, columns: &[BaseColumn]) -> Result<Vec<String>> {
        self.open_folder(folder)?;
        check_name("base", name, TABLE_NAME_MAX).map_err(invalid)?;
        check_columns(columns).map_err(invalid)?;
        let existing = self
            .state()
            .bases
            .values()
            .find(|base| base.account == self.account && base.space == folder && fold(&base.name) == fold(name));
        // A dropped table of that name comes back, with its history.
        let (id, name, created_at) = match existing {
            Some(base) if !base.is_dropped() => return refused(Refusal::TableExists),
            Some(base) if base.columns != columns => {
                return Err(invalid("A dropped base of that name exists with other columns".into()))
            }
            Some(base) => (base.id.clone(), base.name.clone(), base.created_at),
            None => (new_id(), name.to_string(), now()),
        };
        let columns: Vec<Value> = columns
            .iter()
            .map(|column| json!({ "name": column.name, "kind": column.kind, "required": column.required }))
            .collect();
        let payload = json!({ "id": id, "name": name, "columns": columns, "created_at": created_at });
        self.append(folder, EventKind::BaseCreated, payload)?;
        Ok(vec![id])
    }

    fn add_rows(&mut self, table: &str, rows: &[NewRow]) -> Result<Vec<String>> {
        let base = self.table(table)?;
        let time = now();
        let mut ids = Vec::new();
        let mut created = Vec::new();
        let mut origins = std::collections::HashMap::new();
        for (index, row) in rows.iter().enumerate() {
            let wrap = |message: String| invalid(format!("Row {}: {message}", index + 1));
            if let Some(origin) = &row.origin {
                let known = origins
                    .get(origin)
                    .cloned()
                    .or_else(|| base.origin_row(&origin.0, &origin.1).map(|held| held.id.clone()));
                if let Some(id) = known {
                    ids.push(id);
                    continue;
                }
            }
            let at = check_time(row.at, time).map_err(wrap)?;
            let values = check_values(&base.columns, &row.values).map_err(wrap)?;
            let id = match &row.id {
                None => new_id(),
                Some(id) if id.is_empty() || base.row_by_id(id).is_some() => return refused(Refusal::IdTaken(id.clone())),
                Some(id) => id.clone(),
            };
            if let Some(origin) = &row.origin {
                origins.insert(origin.clone(), id.clone());
            }
            created.push(json!({
                "id": id, "values": values, "at": at, "author": row.author, "source": row.source, "origin": row.origin,
            }));
            ids.push(id);
        }
        if !created.is_empty() {
            let (space, payload) = (base.space.clone(), json!({ "base": base.id, "rows": created }));
            self.append_at(&space, EventKind::RowsAdded, time, payload)?;
        }
        Ok(ids)
    }

    // Files

    /// The folder where a file is still active. A moved file keeps its identifier: the copy left
    /// behind is retired.
    fn active_file(&self, id: &str) -> Result<String> {
        let mut copies =
            self.state().files.values().filter(|file| file.account == self.account && file.id == id).peekable();
        if copies.peek().is_none() {
            return refused(Refusal::UnknownFile(id.into()));
        }
        match copies.find(|file| file.status == FileStatus::Active) {
            Some(file) => Ok(file.space.clone()),
            None => refused(Refusal::FileNotActive(id.into())),
        }
    }

    fn store_file(&mut self, folder: &str, file: &NewFile) -> Result<Vec<String>> {
        self.open_folder(folder)?;
        let name = file.name.as_str();
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) || name.chars().any(char::is_control) {
            return Err(invalid("A file name must be a plain name".into()));
        }
        let is_sha = |sha: &str| sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !is_sha(&file.sha256) || file.preview.as_deref().is_some_and(|preview| !is_sha(preview)) {
            return Err(invalid("A file content is named by its SHA-256 in lowercase hexadecimal".into()));
        }
        if let Some(old) = &file.replaces {
            let key = (self.account.to_string(), folder.to_string(), old.clone());
            match self.state().files.get(&key) {
                None => return refused(Refusal::UnknownFile(old.clone())),
                Some(held) if held.status != FileStatus::Active => return refused(Refusal::FileNotActive(old.clone())),
                Some(_) => {}
            }
        }
        let id = new_id();
        let mut payload = json!({
            "id": id, "name": name, "mime": file.mime, "size": file.size, "sha256": file.sha256,
        });
        for (key, value) in [("preview", &file.preview), ("note", &file.note), ("replaces", &file.replaces)] {
            if let Some(value) = value {
                payload[key] = json!(value);
            }
        }
        self.append(folder, EventKind::FileStored, payload)?;
        Ok(vec![id])
    }
}

/// The card tables answer "not found" for a task that is absent or retired.
fn task_error(task: &str, error: Error) -> Error {
    match error {
        Error::NotFound(_) => Error::Refused(Refusal::UnknownTask(task.to_string())),
        other => other,
    }
}

fn is_live(note: &Note) -> bool {
    matches!(note.status, NoteStatus::Active | NoteStatus::Confirmed)
}

/// The current content of a note, as the payload of its next event.
fn payload_of(note: &Note) -> NotePayload {
    NotePayload {
        note_id: Some(note.id.clone()),
        title: note.title.clone(),
        body: note.body.clone(),
        tags: note.tags.clone(),
        links: note.links.clone(),
        source: note.source.clone(),
        pinned: note.pinned,
        replaces: note.replaces.clone(),
    }
}

#[cfg(test)]
mod tests;
