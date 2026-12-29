// SPDX-License-Identifier: AGPL-3.0-only
//! Renaming, moving, trashing and restoring what is not a note: files, tables, dashboards
//! and folders. Nothing is erased: every action appends an entry to the journal, and the
//! identifier of the object stays the same.

use arcula_core::store::NewEvent;
use arcula_core::{Base, Dashboard, EventKind, FileRecord, FileStatus, KeyAuth, State};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::i18n::{self, Language};
use crate::App;

/// Longest names, in characters.
const FILE_NAME_MAX: usize = 255;
const NAME_MAX: usize = 80;
/// Largest dashboard manifest the server reads.
const MANIFEST_MAX: usize = 32_768;
/// Reason written on the record a file leaves behind when it moves.
const MOVED: &str = "moved:";
/// Suffixes that change what a file is allowed to do.
const SPECIAL: [&str; 2] = [".app.html", crate::dashboards::MANIFEST_SUFFIX];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    File,
    Table,
    Dashboard,
    Folder,
}

/// "f:id", "t:id", "b:id" or "d:space", as the explorer names its items.
pub(super) fn parse(key: &str) -> Option<(Kind, &str)> {
    let (mark, id) = key.split_once(':')?;
    let kind = match mark {
        "f" => Kind::File,
        "t" => Kind::Table,
        "b" => Kind::Dashboard,
        "d" => Kind::Folder,
        _ => return None,
    };
    (!id.is_empty()).then_some((kind, id))
}

#[derive(Debug)]
pub(super) enum Refusal {
    Gone,
    NameTaken,
    BadName,
    Guarded,
    Kept,
    UsedBy(String),
    UsesTables,
    NotEmpty,
    Failed(String),
}

impl Refusal {
    pub(super) fn text(&self, language: Language) -> String {
        match self {
            Refusal::Gone => language.text(i18n::XP_ITEM_GONE).to_string(),
            Refusal::NameTaken => language.text(i18n::XP_NAME_TAKEN).to_string(),
            Refusal::BadName => language.text(i18n::XP_NAME_BAD).to_string(),
            Refusal::Guarded => language.text(i18n::XP_TITLE_GUARDED).to_string(),
            Refusal::Kept => language.text(i18n::XP_TYPE_KEPT).to_string(),
            Refusal::UsedBy(title) => language.format(i18n::XP_USED_BY, &[("name", title)]),
            Refusal::UsesTables => language.text(i18n::XP_USES_TABLES).to_string(),
            Refusal::NotEmpty => language.text(i18n::XP_NOT_EMPTY).to_string(),
            Refusal::Failed(why) => why.clone(),
        }
    }
}

fn failed(error: impl std::fmt::Display) -> Refusal {
    Refusal::Failed(error.to_string())
}

fn state_of(app: &App, account: &str) -> Result<std::sync::Arc<State>, Refusal> {
    app.memory(account).ok_or(Refusal::Gone)?.state().map_err(failed)
}

fn write(app: &App, account: &str, events: Vec<(&str, EventKind, i64, Value)>) -> Result<(), Refusal> {
    let batch = events
        .into_iter()
        .map(|(space, kind, at, payload)| NewEvent {
            account: account.to_string(),
            space: space.to_string(),
            kind,
            at,
            actor: "web".to_string(),
            payload,
        })
        .collect();
    let mut store = app.memory(account).ok_or(Refusal::Gone)?;
    store.append_batch(batch).map_err(failed)?;
    Ok(())
}

fn run(app: &App, account: &str, tool: &str, arguments: Value) -> Result<(), Refusal> {
    crate::mcp::run_tool(app, &KeyAuth::local(account), tool, arguments).map(|_| ()).map_err(Refusal::Failed)
}

fn fold(name: &str) -> String {
    name.chars().flat_map(char::to_lowercase).collect()
}

fn file<'a>(state: &'a State, account: &str, space: &str, id: &str) -> Option<&'a FileRecord> {
    state.files.values().find(|f| f.account == account && f.space == space && f.id == id)
}

fn live_file<'a>(state: &'a State, account: &str, space: &str, id: &str) -> Result<&'a FileRecord, Refusal> {
    file(state, account, space, id).filter(|f| f.status == FileStatus::Active).ok_or(Refusal::Gone)
}

fn file_name_taken(state: &State, account: &str, space: &str, name: &str, but: &str) -> bool {
    state.files.values().any(|f| {
        f.account == account && f.space == space && f.id != but && f.status == FileStatus::Active && fold(&f.name) == fold(name)
    })
}

/// The entry that writes a file record as it is, under another name or in another folder.
fn stored(file: &FileRecord) -> Value {
    let mut payload = json!({
        "id": file.id, "name": file.name, "mime": file.mime, "size": file.size, "sha256": file.sha256,
    });
    for (key, value) in [("preview", &file.preview), ("note", &file.note), ("replaces", &file.replaces)] {
        if let Some(value) = value {
            payload[key] = json!(value);
        }
    }
    payload
}

fn base<'a>(state: &'a State, account: &str, space: &str, id: &str) -> Option<&'a Base> {
    state.bases.values().find(|b| b.account == account && b.space == space && b.id == id)
}

fn live_base<'a>(state: &'a State, account: &str, space: &str, id: &str) -> Result<&'a Base, Refusal> {
    base(state, account, space, id).filter(|b| !b.is_dropped()).ok_or(Refusal::Gone)
}

fn base_name_taken(state: &State, account: &str, space: &str, name: &str, but: &str) -> bool {
    state.live_bases(account).any(|b| b.space == space && b.id != but && fold(&b.name) == fold(name))
}

fn created(base: &Base) -> Value {
    json!({ "id": base.id, "name": base.name, "columns": base.columns, "created_at": base.created_at })
}

/// A dashboard is a manifest stored as a file, else one kept by the journal.
enum Board<'a> {
    File(&'a FileRecord),
    Imported(&'a Dashboard),
}

fn board<'a>(state: &'a State, account: &str, space: &str, id: &str) -> Option<Board<'a>> {
    match file(state, account, space, id) {
        Some(found) => Some(Board::File(found)),
        None => state.dashboards.values().find(|d| d.account == account && d.space == space && d.id == id).map(Board::Imported),
    }
}

fn live_board<'a>(state: &'a State, account: &str, space: &str, id: &str) -> Result<Board<'a>, Refusal> {
    board(state, account, space, id)
        .filter(|found| match found {
            Board::File(file) => file.status == FileStatus::Active,
            Board::Imported(dashboard) => !dashboard.trashed,
        })
        .ok_or(Refusal::Gone)
}

fn imported(dashboard: &Dashboard) -> Result<Value, Refusal> {
    serde_json::to_value(dashboard).map_err(failed)
}

/// Whether a manifest names this identifier anywhere.
fn mentions(value: &Value, id: &str) -> bool {
    match value {
        Value::String(text) => text == id,
        Value::Array(items) => items.iter().any(|item| mentions(item, id)),
        Value::Object(fields) => fields.values().any(|item| mentions(item, id)),
        _ => false,
    }
}

/// The first dashboard of the folder that reads this table.
fn reader_of(app: &App, account: &str, state: &State, space: &str, table: &str) -> Option<String> {
    crate::dashboards::manifests(app, account, state)
        .into_iter()
        .find(|(_, at, _, manifest)| at == space && mentions(manifest, table))
        .map(|(_, _, title, _)| title)
}

fn guarded(app: &App, account: &str, state: &State, space: &str, name: &str) -> Result<(), Refusal> {
    crate::compat::guard_text(app, state, &KeyAuth::local(account), &[space], name, false)
        .map(|_| ())
        .map_err(|_| Refusal::Guarded)
}

fn checked(name: &str, max: usize) -> Result<(), Refusal> {
    if name.is_empty() || name.chars().count() > max || name.chars().any(char::is_control) {
        return Err(Refusal::BadName);
    }
    Ok(())
}

fn folder_label(state: &State, account: &str, space: &str) -> String {
    state
        .spaces
        .get(&(account.to_string(), space.to_string()))
        .and_then(|s| s.label.clone())
        .unwrap_or_else(|| space.to_string())
}

fn parent_of(state: &State, account: &str, space: &str) -> Option<String> {
    state.spaces.get(&(account.to_string(), space.to_string())).and_then(|s| s.parent.clone())
}

fn folder_name_taken(state: &State, account: &str, parent: &str, name: &str, but: &str) -> bool {
    state.spaces.values().any(|s| {
        s.account == account
            && s.space != but
            && s.parent.as_deref() == Some(parent)
            && !state.is_retired(account, &s.space)
            && fold(s.label.as_deref().unwrap_or(&s.space)) == fold(name)
    })
}

/// `id` is a live folder directly inside `space`.
fn child_folder(state: &State, account: &str, space: &str, id: &str) -> Result<(), Refusal> {
    let here = state.spaces.contains_key(&(account.to_string(), id.to_string())) && !state.is_retired(account, id);
    if here && parent_of(state, account, id).as_deref() == Some(space) {
        Ok(())
    } else {
        Err(Refusal::Gone)
    }
}

/// Gives another name. Returns the name it had, or nothing when it already has this one.
pub(super) fn rename(app: &App, account: &str, space: &str, kind: Kind, id: &str, name: &str) -> Result<Option<String>, Refusal> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let state = state_of(app, account)?;
    match kind {
        Kind::File => {
            let found = live_file(&state, account, space, id)?;
            if name == found.name {
                return Ok(None);
            }
            checked(&name, FILE_NAME_MAX)?;
            if name == "." || name == ".." || name.contains(['/', '\\']) {
                return Err(Refusal::BadName);
            }
            if SPECIAL.iter().any(|suffix| found.name.ends_with(suffix) != name.ends_with(suffix)) {
                return Err(Refusal::Kept);
            }
            if file_name_taken(&state, account, space, &name, id) {
                return Err(Refusal::NameTaken);
            }
            guarded(app, account, &state, space, &name)?;
            let next = FileRecord { name, ..found.clone() };
            write(app, account, vec![(space, EventKind::FileStored, found.created_at, stored(&next))])?;
            Ok(Some(found.name.clone()))
        }
        Kind::Table => {
            let found = live_base(&state, account, space, id)?;
            if name == found.name || name == crate::words::label(&found.name) {
                return Ok(None);
            }
            checked(&name, NAME_MAX)?;
            if base_name_taken(&state, account, space, &name, id) {
                return Err(Refusal::NameTaken);
            }
            crate::rules::refuse_view(found).map_err(|(_, why)| Refusal::Failed(why))?;
            guarded(app, account, &state, space, &name)?;
            let mut payload = created(found);
            payload["name"] = json!(name);
            payload["renamed"] = json!(true);
            write(app, account, vec![(space, EventKind::BaseCreated, arcula_core::now(), payload)])?;
            Ok(Some(found.name.clone()))
        }
        Kind::Dashboard => {
            let old = crate::dashboards::manifests(app, account, &state)
                .into_iter()
                .find(|(found, at, ..)| found == id && at == space)
                .map(|(_, _, title, _)| title)
                .ok_or(Refusal::Gone)?;
            if name == old {
                return Ok(None);
            }
            checked(&name, NAME_MAX)?;
            guarded(app, account, &state, space, &name)?;
            match live_board(&state, account, space, id)? {
                Board::File(found) => {
                    let bytes = crate::files::read_blob(app, account, &found.sha256).map_err(|(_, why)| Refusal::Failed(why))?;
                    let mut manifest: Value = serde_json::from_slice(&bytes).map_err(failed)?;
                    manifest["title"] = json!(name);
                    let bytes = serde_json::to_vec(&manifest).map_err(failed)?;
                    if bytes.len() > MANIFEST_MAX {
                        return Err(Refusal::BadName);
                    }
                    let sha256 = arcula_core::event::hex(&Sha256::digest(&bytes));
                    let dir = crate::files::blobs_dir(app, account).map_err(|(_, why)| Refusal::Failed(why))?;
                    crate::files::store_blob(&dir, &sha256, &bytes).map_err(Refusal::Failed)?;
                    let next = FileRecord { sha256, size: bytes.len() as u64, ..found.clone() };
                    write(app, account, vec![(space, EventKind::FileStored, arcula_core::now(), stored(&next))])?;
                }
                Board::Imported(dashboard) => {
                    let mut next = dashboard.clone();
                    next.title = name.clone();
                    if next.definition.get("title").is_some() {
                        next.definition["title"] = json!(name);
                    }
                    write(app, account, vec![(space, EventKind::DashboardImported, arcula_core::now(), imported(&next)?)])?;
                }
            }
            Ok(Some(old))
        }
        Kind::Folder => {
            child_folder(&state, account, space, id)?;
            let old = folder_label(&state, account, id);
            if name == old {
                return Ok(None);
            }
            checked(&name, NAME_MAX)?;
            if folder_name_taken(&state, account, space, &name, id) {
                return Err(Refusal::NameTaken);
            }
            guarded(app, account, &state, space, &name)?;
            drop(state);
            run(app, account, "space_move", json!({ "name": id, "label": name }))?;
            Ok(Some(old))
        }
    }
}

/// Moves to another folder. The caller has checked that the target exists.
pub(super) fn move_to(app: &App, account: &str, space: &str, kind: Kind, id: &str, target: &str) -> Result<(), Refusal> {
    let state = state_of(app, account)?;
    let now = arcula_core::now();
    let move_file = |found: &FileRecord| {
        if file_name_taken(&state, account, target, &found.name, id) {
            return Err(Refusal::NameTaken);
        }
        let leave = json!({ "id": id, "reason": format!("{MOVED}{target}") });
        write(
            app,
            account,
            vec![
                (space, EventKind::FileRetired, now, leave),
                (target, EventKind::FileStored, found.created_at, stored(found)),
            ],
        )
    };
    match kind {
        Kind::File => move_file(live_file(&state, account, space, id)?),
        Kind::Table => {
            let found = live_base(&state, account, space, id)?;
            crate::rules::refuse_view(found).map_err(|(_, why)| Refusal::Failed(why))?;
            if base_name_taken(&state, account, target, &found.name, id) {
                return Err(Refusal::NameTaken);
            }
            if let Some(title) = reader_of(app, account, &state, space, id) {
                return Err(Refusal::UsedBy(title));
            }
            let mut payload = created(found);
            payload["moved_from"] = json!(space);
            write(app, account, vec![(target, EventKind::BaseCreated, now, payload)])
        }
        Kind::Dashboard => {
            let found = live_board(&state, account, space, id)?;
            let reads = crate::dashboards::manifests(app, account, &state).into_iter().any(|(other, at, _, manifest)| {
                other == id && at == space && state.live_bases(account).any(|b| b.space == space && mentions(&manifest, &b.id))
            });
            if reads {
                return Err(Refusal::UsesTables);
            }
            match found {
                Board::File(found) => move_file(found),
                Board::Imported(dashboard) => {
                    let mut payload = imported(dashboard)?;
                    payload["moved_from"] = json!(space);
                    write(app, account, vec![(target, EventKind::DashboardImported, now, payload)])
                }
            }
        }
        Kind::Folder => {
            child_folder(&state, account, space, id)?;
            if folder_name_taken(&state, account, target, &folder_label(&state, account, id), id) {
                return Err(Refusal::NameTaken);
            }
            drop(state);
            run(app, account, "space_move", json!({ "name": id, "parent": target }))
        }
    }
}

pub(super) fn trash(app: &App, account: &str, space: &str, kind: Kind, id: &str) -> Result<(), Refusal> {
    let state = state_of(app, account)?;
    let now = arcula_core::now();
    let retire = json!({ "id": id, "reason": "explorer trash" });
    match kind {
        Kind::File => {
            live_file(&state, account, space, id)?;
            write(app, account, vec![(space, EventKind::FileRetired, now, retire)])
        }
        Kind::Table => {
            let found = live_base(&state, account, space, id)?;
            crate::rules::refuse_view(found).map_err(|(_, why)| Refusal::Failed(why))?;
            if let Some(title) = reader_of(app, account, &state, space, id) {
                return Err(Refusal::UsedBy(title));
            }
            let drop = json!({ "base": id, "reason": "explorer trash" });
            write(app, account, vec![(space, EventKind::BaseDropped, now, drop)])
        }
        Kind::Dashboard => match live_board(&state, account, space, id)? {
            Board::File(_) => write(app, account, vec![(space, EventKind::FileRetired, now, retire)]),
            Board::Imported(dashboard) => {
                let next = Dashboard { trashed: true, ..dashboard.clone() };
                write(app, account, vec![(space, EventKind::DashboardImported, now, imported(&next)?)])
            }
        },
        Kind::Folder => {
            child_folder(&state, account, space, id)?;
            // Everything counts, not only what the tool looks at: a folder with a file or a
            // dashboard in it is not empty.
            let filled = state.notes_in(account, id).into_iter().any(super::live_note)
                || state.live_bases(account).any(|b| b.space == id)
                || state.files.values().any(|f| f.account == account && f.space == id && f.status == FileStatus::Active)
                || crate::dashboards::titles(&state, account).iter().any(|(_, at, ..)| at == id)
                || state.spaces.values().any(|s| {
                    s.account == account && s.parent.as_deref() == Some(id) && !state.is_retired(account, &s.space)
                });
            if filled {
                return Err(Refusal::NotEmpty);
            }
            drop(state);
            run(app, account, "space_retire", json!({ "space": id }))
        }
    }
}

pub(super) fn restore(app: &App, account: &str, space: &str, kind: Kind, id: &str) -> Result<(), Refusal> {
    let state = state_of(app, account)?;
    if !thrown(app, account, &state, space).iter().any(|item| item.kind == kind && item.id == id) {
        return Err(Refusal::Gone);
    }
    let bring_back = |found: &FileRecord| {
        if file_name_taken(&state, account, space, &found.name, id) {
            return Err(Refusal::NameTaken);
        }
        write(app, account, vec![(space, EventKind::FileStored, found.created_at, stored(found))])
    };
    match kind {
        Kind::File => bring_back(file(&state, account, space, id).ok_or(Refusal::Gone)?),
        Kind::Table => {
            let found = base(&state, account, space, id).ok_or(Refusal::Gone)?;
            if base_name_taken(&state, account, space, &found.name, id) {
                return Err(Refusal::NameTaken);
            }
            write(app, account, vec![(space, EventKind::BaseCreated, arcula_core::now(), created(found))])
        }
        Kind::Dashboard => match board(&state, account, space, id).ok_or(Refusal::Gone)? {
            Board::File(found) => bring_back(found),
            Board::Imported(dashboard) => {
                let next = Dashboard { trashed: false, ..dashboard.clone() };
                write(app, account, vec![(space, EventKind::DashboardImported, arcula_core::now(), imported(&next)?)])
            }
        },
        Kind::Folder => {
            drop(state);
            run(app, account, "space_create", json!({ "name": id }))
        }
    }
}

/// One thing of a folder that is in the trash and can come back.
pub(super) struct Thrown {
    pub(super) kind: Kind,
    pub(super) id: String,
    pub(super) name: String,
}

impl Thrown {
    pub(super) fn key(&self) -> String {
        let mark = match self.kind {
            Kind::File => "f",
            Kind::Table => "t",
            Kind::Dashboard => "b",
            Kind::Folder => "d",
        };
        format!("{mark}:{}", self.id)
    }
}

/// What the trash of a folder holds besides notes.
pub(super) fn thrown(app: &App, account: &str, state: &State, space: &str) -> Vec<Thrown> {
    let mut found = Vec::new();
    for s in state.spaces.values() {
        if s.account == account && s.parent.as_deref() == Some(space) && state.is_retired(account, &s.space) {
            let name = s.label.clone().unwrap_or_else(|| s.space.clone());
            found.push(Thrown { kind: Kind::Folder, id: s.space.clone(), name });
        }
    }
    for b in state.bases.values() {
        if b.account == account && b.space == space && b.is_dropped() {
            found.push(Thrown { kind: Kind::Table, id: b.id.clone(), name: crate::words::label(&b.name) });
        }
    }
    for f in state.files.values() {
        let gone = f.account == account
            && f.space == space
            && f.status == FileStatus::Retired
            && !f.reason.as_deref().is_some_and(|reason| reason.starts_with(MOVED));
        if !gone {
            continue;
        }
        if f.name.ends_with(crate::dashboards::MANIFEST_SUFFIX) {
            let title = crate::files::read_blob(app, account, &f.sha256)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|manifest| manifest["title"].as_str().map(str::to_string));
            found.push(Thrown { kind: Kind::Dashboard, id: f.id.clone(), name: title.unwrap_or_else(|| f.name.clone()) });
        } else {
            found.push(Thrown { kind: Kind::File, id: f.id.clone(), name: f.name.clone() });
        }
    }
    for d in state.dashboards.values() {
        let has_file = state.files.values().any(|f| f.account == account && f.id == d.id);
        if d.account == account && d.space == space && d.trashed && !has_file {
            found.push(Thrown { kind: Kind::Dashboard, id: d.id.clone(), name: d.title.clone() });
        }
    }
    found.sort_by_key(|item| fold(&item.name));
    found
}
