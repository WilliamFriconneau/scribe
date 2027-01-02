// SPDX-License-Identifier: AGPL-3.0-only
//! Old todo notes become tasks (ADR 0002 §2, #437), on an explicit request only.
//!
//! Each selected note gets one task and is retired: it leaves the memory view, its text and its
//! history stay in the log, and it can be restored. The task keeps the link in `cards.note_id`
//! and `cards.import_hash`, so that running the conversion again adds nothing.
//!
//! Notes that something reads as a note stay where they are: pinned ones (a roadmap), those an
//! alias names, and those also tagged as instructions or rules.
//!
//! Only kinds of events that every release knows are written, unless the account already keeps
//! its tasks in the log: the conversion never starts that (#386).

use std::collections::BTreeSet;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::cards::{insert_card, record, NewCard, BODY_MAX, TITLE_MAX};
use crate::error::Result;
use crate::event::{EventKind, NotePayload};
use crate::laws::{legacy_kind, LegacyKind};
use crate::state::{Note, NoteStatus, State};
use crate::store::{now, Draft, Store};
use crate::tasks;

/// Author of what a conversion writes.
const ACTOR: &str = "todo-notes";
const TAG: &str = "todo";
/// Start of `cards.import_hash` for a task made from a note: `todo-note:<folder>/<note>`.
const HASH: &str = "todo-note:";
const UNDONE: &str = "conversion of the todo note undone";

/// What a conversion found and did. Counts only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TodoConversion {
    /// Live notes tagged as todo.
    pub notes: usize,
    pub kept_pinned: usize,
    pub kept_aliased: usize,
    /// Also tagged as instructions or rules.
    pub kept_rules: usize,
    pub kept_retired_folder: usize,
    /// This note, or an earlier version of it, already has a task: brought back by someone.
    pub kept_with_task: usize,
    /// Notes that are, or without `apply` would be, made into a task.
    pub selected: usize,
    /// Selected notes longer than a task holds: the task has the start, the note keeps it all.
    pub shortened: usize,
    /// Tasks made, each with its note retired.
    pub converted: usize,
}

/// What undoing the conversions did. Counts only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TodoUndo {
    /// Notes brought back.
    pub restored: usize,
    /// Notes changed or brought back by someone since, or with another live version.
    pub left_notes: usize,
    /// Tasks removed from the lists.
    pub removed: usize,
    /// Tasks worked on since: kept, their notes are not converted again.
    pub kept_tasks: usize,
}

fn live(note: &Note) -> bool {
    matches!(note.status, NoteStatus::Active | NoteStatus::Confirmed)
}

/// Whether a newer version of the note is around.
fn replaced(state: &State, account: &str, id: &str) -> bool {
    state
        .notes
        .values()
        .any(|n| n.account == account && n.replaces.as_deref() == Some(id) && n.status != NoteStatus::Retracted)
}

/// The text cut at a character boundary, marked, within `max` bytes.
fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max - '…'.len_utf8();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", text[..end].trim_end())
}

fn title_of(note: &Note) -> String {
    let first = std::iter::once(note.title.as_str())
        .chain(note.body.lines())
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Note");
    cut(first, TITLE_MAX)
}

fn hash(folder: &str, id: &str) -> String {
    format!("{HASH}{folder}/{id}")
}

fn has_task(conn: &Connection, account: &str, hash: &str) -> Result<bool> {
    let held: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM cards WHERE account = ?1 AND import_hash = ?2",
            params![account, hash],
            |row| row.get(0),
        )
        .optional()?;
    Ok(held.is_some())
}

/// Whether the note or a version it replaces already has a task.
fn lineage_has_task(conn: &Connection, state: &State, note: &Note) -> Result<bool> {
    let mut seen = BTreeSet::new();
    let mut cursor = Some(note.id.clone());
    while let Some(id) = cursor {
        if !seen.insert(id.clone()) {
            break;
        }
        if has_task(conn, &note.account, &hash(&note.space, &id))? {
            return Ok(true);
        }
        cursor = state.note(&note.account, &note.space, &id).and_then(|held| held.replaces.clone());
    }
    Ok(false)
}

/// Count the todo notes of the account and return those to convert, oldest first.
fn select(state: &State, conn: &Connection, account: &str) -> Result<(TodoConversion, Vec<Note>)> {
    let mut report = TodoConversion::default();
    let mut selected = Vec::new();
    let aliased: BTreeSet<&str> = state.aliases.values().map(String::as_str).collect();
    let mut notes: Vec<&Note> = state
        .notes
        .values()
        .filter(|note| note.account == account && live(note) && note.tags.iter().any(|tag| tag == TAG))
        .filter(|note| !replaced(state, account, &note.id))
        .collect();
    notes.sort_by(|a, b| (a.created_at, &a.space, &a.id).cmp(&(b.created_at, &b.space, &b.id)));
    for note in notes {
        report.notes += 1;
        if note.pinned {
            report.kept_pinned += 1;
        } else if aliased.contains(note.id.as_str()) || aliased_earlier(state, note, &aliased) {
            report.kept_aliased += 1;
        } else if legacy_kind(&note.tags) != Some(LegacyKind::Todo) {
            report.kept_rules += 1;
        } else if state.is_retired(account, &note.space) {
            report.kept_retired_folder += 1;
        } else if lineage_has_task(conn, state, note)? {
            report.kept_with_task += 1;
        } else {
            report.selected += 1;
            report.shortened += usize::from(note.body.len() > BODY_MAX);
            selected.push(note.clone());
        }
    }
    Ok((report, selected))
}

/// An alias that names an earlier version is followed to the latest one when read.
fn aliased_earlier(state: &State, note: &Note, aliased: &BTreeSet<&str>) -> bool {
    let mut seen = BTreeSet::new();
    let mut cursor = note.replaces.as_deref();
    while let Some(id) = cursor {
        if !seen.insert(id) {
            break;
        }
        if aliased.contains(id) {
            return true;
        }
        cursor = state.note(&note.account, &note.space, id).and_then(|held| held.replaces.as_deref());
    }
    false
}

/// One task for the note, then the note retired.
fn convert(draft: &mut Draft<'_>, note: &Note) -> Result<()> {
    let conn = draft.conn();
    let account = note.account.as_str();
    let title = title_of(note);
    let body = cut(&note.body, BODY_MAX);
    let new = NewCard { space: &note.space, title: &title, body: &body, ..Default::default() };
    let at = now();
    let card = insert_card(conn, account, &note.space, &title, &new, at)?;
    conn.execute(
        "UPDATE cards SET note_id = ?2, import_hash = ?3, created_at = ?4, updated_at = ?5 WHERE id = ?1",
        params![card, note.id, hash(&note.space, &note.id), note.created_at, note.updated_at],
    )?;
    // The version is what an undo compares with, to leave alone a note touched since.
    let detail = json!({ "space": note.space, "title": title, "note": note.id, "version": note.version });
    record(conn, account, &card, at, ACTOR, "created", detail)?;
    let retired = NotePayload { note_id: Some(note.id.clone()), ..Default::default() };
    draft.append(account, &note.space, EventKind::NoteRetracted, ACTOR, at, serde_json::to_value(retired)?)
}

/// The task events of what was written since `mark`, if the account keeps its tasks in the log.
fn log_tasks(draft: &mut Draft<'_>, account: &str, mark: tasks::Mark) -> Result<()> {
    if !tasks::logged(draft.conn(), account)? {
        return Ok(());
    }
    for event in tasks::changes(draft.conn(), mark, &Default::default())? {
        draft.append(&event.account, &event.folder, event.kind, &event.actor, now(), event.payload)?;
    }
    Ok(())
}

/// A task made from a note, and what happened to it.
struct Made {
    card: String,
    folder: String,
    note: String,
    /// Version the note had when converted.
    version: Option<u64>,
    /// Nothing but its creation: no move, comment, claim or removal.
    untouched: bool,
}

fn made(conn: &Connection, account: &str) -> Result<Vec<Made>> {
    let rows: Vec<(String, String)> = conn
        .prepare("SELECT id, import_hash FROM cards WHERE account = ?1 AND import_hash LIKE 'todo-note:%' ORDER BY created_at, id")?
        .query_map(params![account], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut made = Vec::new();
    for (card, hash) in rows {
        let Some((folder, note)) = hash.strip_prefix(HASH).and_then(|rest| rest.split_once('/')) else { continue };
        let detail: Option<String> = conn
            .query_row(
                "SELECT detail FROM card_history WHERE account = ?1 AND card_id = ?2 AND action = 'created' ORDER BY id LIMIT 1",
                params![account, card],
                |row| row.get(0),
            )
            .optional()?;
        let version = detail
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| value.get("version").and_then(Value::as_u64));
        let untouched: bool = conn.query_row(
            "SELECT (SELECT COUNT(*) FROM card_history WHERE account = ?1 AND card_id = ?2) <= 1
                AND NOT EXISTS (SELECT 1 FROM card_comments WHERE account = ?1 AND card_id = ?2)
                AND NOT EXISTS (SELECT 1 FROM card_claims WHERE card_id = ?2)",
            params![account, card],
            |row| row.get(0),
        )?;
        made.push(Made { folder: folder.to_string(), note: note.to_string(), card, version, untouched });
    }
    Ok(made)
}

/// Bring the note back if nothing happened to it since its conversion.
fn restore(draft: &mut Draft<'_>, account: &str, made: &Made) -> Result<bool> {
    let state = draft.state();
    let Some(note) = state.note(account, &made.folder, &made.note).cloned() else { return Ok(false) };
    let retired_by_conversion =
        note.status == NoteStatus::Retracted && made.version.is_some_and(|version| u64::from(note.version) == version + 1);
    let forked = replaced(state, account, &note.id)
        || note.replaces.as_deref().is_some_and(|previous| {
            state.notes.values().any(|n| {
                n.account == account
                    && n.id != note.id
                    && n.replaces.as_deref() == Some(previous)
                    && n.status != NoteStatus::Retracted
            })
        });
    if !retired_by_conversion || forked {
        return Ok(false);
    }
    let confirmed = note.history.last().is_some_and(|before| before.status == NoteStatus::Confirmed);
    let payload = serde_json::to_value(NotePayload {
        note_id: Some(note.id.clone()),
        title: note.title.clone(),
        body: note.body.clone(),
        tags: note.tags.clone(),
        links: note.links.clone(),
        source: note.source.clone(),
        pinned: note.pinned,
        replaces: note.replaces.clone(),
    })?;
    draft.append(account, &made.folder, EventKind::NoteUpdated, ACTOR, now(), payload)?;
    if confirmed {
        let payload = serde_json::to_value(NotePayload { note_id: Some(note.id), ..Default::default() })?;
        draft.append(account, &made.folder, EventKind::NoteConfirmed, ACTOR, now(), payload)?;
    }
    Ok(true)
}

impl Store {
    /// Make a task of every old todo note of the account and retire the note, all or nothing.
    /// Without `apply`, only count and write nothing.
    pub fn convert_todo_notes(&mut self, account: &str, apply: bool) -> Result<TodoConversion> {
        self.draft(|draft| {
            let (mut report, selected) = select(draft.state(), draft.conn(), account)?;
            if apply {
                let mark = tasks::mark(draft.conn())?;
                for note in &selected {
                    convert(draft, note)?;
                    report.converted += 1;
                }
                log_tasks(draft, account, mark)?;
            }
            Ok(report)
        })
    }

    /// The way back: restore the notes the conversion retired and remove their tasks, but for
    /// those worked on since. Nothing is erased.
    pub fn undo_todo_conversion(&mut self, account: &str) -> Result<TodoUndo> {
        self.draft(|draft| {
            let mut report = TodoUndo::default();
            let mark = tasks::mark(draft.conn())?;
            for made in made(draft.conn(), account)? {
                if restore(draft, account, &made)? {
                    report.restored += 1;
                } else {
                    report.left_notes += 1;
                }
                if !made.untouched {
                    report.kept_tasks += 1;
                    continue;
                }
                let conn = draft.conn();
                let at = now();
                conn.execute(
                    "UPDATE cards SET retired_reason = ?2, import_hash = NULL, updated_at = ?3 WHERE id = ?1",
                    params![made.card, UNDONE, at],
                )?;
                record(conn, account, &made.card, at, ACTOR, "retired", json!({ "reason": UNDONE }))?;
                report.removed += 1;
            }
            log_tasks(draft, account, mark)?;
            Ok(report)
        })
    }
}
