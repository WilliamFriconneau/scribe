// SPDX-License-Identifier: AGPL-3.0-only
//! The one access check of the command list: key scope, administration, write right and the
//! folders a call reaches, whatever the command name and the transport.
//!
//! Every operation has one line in [`RULES`]; an operation without a line is refused. The
//! handlers keep their own checks behind this one.

use arcula_core::{AnomalyKind, KeyAuth, KeyScope, State, Store};
use serde_json::Value;

use crate::App;

/// What the key must hold on the folder a target belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Need {
    /// Read the folder.
    Read,
    /// Add to the folder: a deposit grant is enough.
    Add,
    /// Change what is already there: read and add.
    Change,
    /// Write grant: the tree, tasks, tables, rules and laws.
    Own,
}

/// What an argument names; the folder is found from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Folder,
    Note,
    Table,
    Row,
    File,
    Card,
}

/// `path` is an argument name; `a.b` reads `b` in every object of `a`.
type Target = (&'static str, Kind, Need);

pub(crate) struct Rule {
    pub name: &'static str,
    pub writes: bool,
    pub admin: bool,
    /// Takes write access to the whole account: no folder restriction, a real write right.
    pub account: bool,
    pub targets: &'static [Target],
}

const fn read(name: &'static str, targets: &'static [Target]) -> Rule {
    Rule { name, writes: false, admin: false, account: false, targets }
}

const fn write(name: &'static str, targets: &'static [Target]) -> Rule {
    Rule { name, writes: true, admin: false, account: false, targets }
}

const fn admin(name: &'static str, writes: bool, targets: &'static [Target]) -> Rule {
    Rule { name, writes, admin: true, account: false, targets }
}

/// A write on something the whole account shares, such as a note alias.
const fn account_wide(name: &'static str, admin: bool) -> Rule {
    Rule { name, writes: true, admin, account: true, targets: &[] }
}

use Kind::{Card, File, Folder, Note, Row, Table};
use Need::{Add, Change, Own, Read};

const IN_SPACE: &[Target] = &[("space", Folder, Read)];
const NOTE: &[Target] = &[("id", Note, Change)];
const HELD: &[Target] = &[("id", Card, Own)];

pub(crate) const RULES: &[Rule] = &[
    read("access", &[]),
    read("aide", &[]),
    read("anomalies", &[]),
    read("whoami", &[]),
    read("start", &[]),
    admin("status", false, &[]),
    admin("keys_list", false, &[]),
    admin("storage_list", false, &[]),
    admin("import_status", false, &[]),
    admin("janitor_status", false, &[]),
    admin("janitor_review", false, &[]),
    admin("janitor_run", true, &[]),
    // Folders.
    // The handler lists the readable folders only, under any parent.
    read("spaces", &[]),
    read("spaces_list", &[]),
    read("stats", IN_SPACE),
    read("dashboards", &[]),
    read("dashboard_snapshot", &[("id", File, Read)]),
    write("space_create", &[("name", Folder, Own), ("parent", Folder, Own)]),
    write("space_move", &[("name", Folder, Own), ("parent", Folder, Own)]),
    write("space_retire", &[("space", Folder, Add)]),
    account_wide("alias_set", false),
    account_wide("alias_remove", false),
    // Notes.
    read("recall", IN_SPACE),
    read("list", IN_SPACE),
    read("tags", IN_SPACE),
    read("review", IN_SPACE),
    read("memory_search", IN_SPACE),
    read("memory_read", IN_SPACE),
    read("todo", IN_SPACE),
    read("read", &[("id", Note, Read)]),
    read("history", &[("id", Note, Read)]),
    write("remember", &[("space", Folder, Add), ("also_in", Folder, Add), ("row.base", Table, Add), ("rows.base", Table, Add)]),
    write("remember_many", &[("space", Folder, Add), ("notes.also_in", Folder, Add), ("notes.row.base", Table, Add), ("notes.rows.base", Table, Add)]),
    write("memory_write", &[("space", Folder, Add)]),
    write("memory_retract", &[("space", Folder, Add)]),
    write("supersede", NOTE),
    write("retire", NOTE),
    write("restore", NOTE),
    write("pin", NOTE),
    write("tags_set", NOTE),
    write("confirm", NOTE),
    write("move", &[("ids", Note, Change), ("to_space", Folder, Add)]),
    // Journal and write rules.
    read("daily_read", &[]),
    write("daily_append", &[("row.base", Table, Add), ("rows.base", Table, Add)]),
    account_wide("daily_alias_set", true),
    read("regles_lire", &[]),
    write("regles_modifier", &[("space", Folder, Own)]),
    write("regles_annuler", &[]),
    admin("view_set", true, &[("space", Folder, Add)]),
    // Laws and truths.
    read("law_read", IN_SPACE),
    write("law_save", &[("space", Folder, Own)]),
    write("law_retire", &[("space", Folder, Own)]),
    // Files.
    read("file_get", &[("id", File, Read)]),
    read("file_list", IN_SPACE),
    write("file_put", &[("space", Folder, Add)]),
    write("file_retire", &[("id", File, Change)]),
    // Tables.
    read("base_list", &[("space", Folder, Read), ("base", Table, Read)]),
    read("base_rows", &[("base", Table, Read)]),
    write("base_create", &[("space", Folder, Own)]),
    write("base_add", &[("base", Table, Own)]),
    write("base_update", &[("row", Row, Own)]),
    write("base_retire", &[("row", Row, Own)]),
    write("base_drop", &[("base", Table, Own)]),
    // Tasks.
    read("card_list", IN_SPACE),
    read("card_next", &[]),
    read("card_read", &[("id", Card, Read)]),
    write("card_add", &[("space", Folder, Add), ("depends_on", Card, Read), ("cards.depends_on", Card, Read)]),
    write("card_claim", HELD),
    write("card_renew", HELD),
    write("card_release", HELD),
    write("card_move", HELD),
    write("card_block", HELD),
    write("card_unblock", HELD),
    write("card_assign", HELD),
    write("card_comment", HELD),
    write("card_retire", HELD),
    // Health.
    read("health_day", IN_SPACE),
    read("health_statuses", IN_SPACE),
    read("health_targets", &[]),
    read("health_status", IN_SPACE),
    read("health_symptoms", IN_SPACE),
    write("health_ingest", &[("space", Folder, Own)]),
    write("health_ingest_notes", &[("from_space", Folder, Read)]),
    write("health_raw_put", &[("space", Folder, Add)]),
    write("health_status_set", &[("space", Folder, Own)]),
    write("health_status_end", &[("space", Folder, Own)]),
    // What was noted in the memory, read back by a health app.
    read("health_moods", IN_SPACE),
    read("health_measures", IN_SPACE),
    read("health_workouts", IN_SPACE),
    read("health_food", IN_SPACE),
    // Apple Health register: every call takes a write grant on the folder.
    read("health_entry_list", &[("space", Folder, Own)]),
    write("health_entry_add", &[("space", Folder, Own), ("note_id", Note, Read)]),
    write("health_entry_cancel", &[("space", Folder, Own)]),
    write("health_entry_state", &[("space", Folder, Own)]),
    // Voice: its own handler checks the rights of a deposit.
    read("voice_tasks", &[]),
    read("voice_task", &[]),
    read("voice_settings", &[]),
    write("voice_upload_start", &[("space", Folder, Add)]),
];

/// The only operations a health key reaches, in the folders it was granted.
const HEALTH_KEY: &[&str] = &[
    "health_ingest", "health_targets", "health_status", "health_raw_put", "health_symptoms",
    "health_statuses", "health_moods", "health_measures", "health_workouts", "health_food", "whoami", "spaces_list",
];

/// Added for a health token the person gave the `entries` right.
const HEALTH_ENTRIES: &[&str] = &["health_entry_list", "health_entry_state"];

pub(crate) fn rule(operation: &str) -> Option<&'static Rule> {
    RULES.iter().find(|rule| rule.name == operation)
}

pub(crate) fn reads(operation: &str) -> bool {
    rule(operation).is_some_and(|rule| !rule.writes)
}

pub(crate) struct Refused {
    pub code: &'static str,
    pub detail: String,
}

fn refused(code: &'static str, detail: impl Into<String>) -> Refused {
    Refused { code, detail: detail.into() }
}

fn journal(app: &App, auth: &KeyAuth, operation: &str, space: Option<&str>, write: bool) {
    let kind = if write { AnomalyKind::ForbiddenWrite } else { AnomalyKind::ForbiddenSpace };
    if let Ok(mut store) = app.store.lock() {
        let _ = store.record_anomaly(&auth.account, &auth.name, kind, Some(operation), space);
    }
}

pub(crate) fn check(app: &App, auth: &KeyAuth, operation: &str, arguments: &Value) -> Result<(), Refused> {
    let health = auth.scope == KeyScope::Health;
    let health_reaches = HEALTH_KEY.contains(&operation) || (auth.entries && HEALTH_ENTRIES.contains(&operation));
    if health && (auth.spaces.is_none() || !health_reaches) {
        return Err(refused("unknown_tool", operation));
    }
    let Some(rule) = rule(operation) else {
        return Err(refused("unknown_tool", operation));
    };
    if rule.admin && !auth.is_admin() {
        return Err(refused("admin_scope_required", format!("key \"{}\" with memory scope", auth.name)));
    }
    if rule.account {
        if let Err((code, detail)) = crate::compat::require_account_write(auth) {
            journal(app, auth, operation, None, true);
            return Err(refused(code, detail));
        }
    }
    if rule.writes && !health && !auth.has_deposit_right() {
        journal(app, auth, operation, None, true);
        return Err(refused("space_not_allowed", "Write access required"));
    }
    // Space names and key grants through the journal aliases, as the handlers read them.
    let aliases = crate::daily::aliases_of(app, &auth.account);
    let (auth, params) = crate::vaults::canonical_request(
        &aliases,
        auth,
        &serde_json::json!({ "name": operation, "arguments": arguments }),
    );
    let arguments = &params["arguments"];
    let Some(store) = app.memory(&auth.account) else {
        return Err(refused("store_unavailable", "store busy"));
    };
    let Ok(state) = store.state() else {
        return Err(refused("internal_error", "Internal error"));
    };
    let mut targets: Vec<(Kind, Need, String)> = Vec::new();
    for (path, kind, need) in rule.targets {
        for value in values(arguments, path) {
            // A folder that keeps its parent needs no right on that parent.
            if *path == "parent" && matches!(operation, "space_create" | "space_move") {
                let name = arguments["name"].as_str().unwrap_or_default();
                let current = state.spaces.get(&(auth.account.clone(), name.to_string()));
                if current.and_then(|space| space.parent.as_deref()) == Some(value) {
                    continue;
                }
            }
            targets.push((*kind, *need, value.to_string()));
        }
    }
    if matches!(operation, "daily_read") {
        targets.push((Folder, Read, crate::daily::JOURNAL.to_string()));
    }
    if operation == "daily_append" {
        targets.push((Folder, Add, crate::daily::JOURNAL.to_string()));
    }
    let mut denied = None;
    for (kind, need, value) in &targets {
        // A health key reads with the grant it writes with.
        let need = if health && *need == Read { Add } else { *need };
        let folders = folders_of(&store, &state, &auth.account, *kind, value);
        // Nothing of that name: the handler answers "not found" itself.
        if folders.is_empty() || folders.iter().any(|folder| holds(&auth, folder, need)) {
            continue;
        }
        let readable = folders.iter().any(|folder| auth.allows_space(folder));
        let code = match kind {
            Note if !readable => "note_not_found",
            Table if !readable => "base_not_found",
            Row if !readable => "row_not_found",
            File if !readable => "file_not_found",
            Card if !readable => "card_not_found",
            _ => "space_not_allowed",
        };
        let detail = match (code, kind) {
            ("space_not_allowed", Folder) if need == Read => format!("space \"{value}\""),
            ("space_not_allowed", Folder) => format!("space \"{value}\" (write)"),
            ("space_not_allowed", _) => "Write access required".to_string(),
            _ => value.clone(),
        };
        let folder = (*kind == Folder).then(|| value.clone());
        denied = Some((refused(code, detail), folder, need != Read));
        break;
    }
    drop(store);
    match denied {
        None => Ok(()),
        Some((why, folder, write)) => {
            journal(app, &auth, operation, folder.as_deref(), write);
            Err(why)
        }
    }
}

fn holds(auth: &KeyAuth, folder: &str, need: Need) -> bool {
    match need {
        Read => auth.allows_space(folder),
        Add => auth.writes_space(folder),
        Change => auth.allows_space(folder) && auth.writes_space(folder),
        Own => auth.allows_space(folder) && auth.write_grant(folder),
    }
}

/// The non-empty strings found at `path`, through arrays.
fn values<'a>(arguments: &'a Value, path: &str) -> Vec<&'a str> {
    fn walk<'a>(value: &'a Value, path: &[&str], out: &mut Vec<&'a str>) {
        match (value, path.split_first()) {
            (Value::Array(items), _) => items.iter().for_each(|item| walk(item, path, out)),
            (Value::String(text), None) if !text.trim().is_empty() => out.push(text),
            (Value::Object(map), Some((key, rest))) => {
                if let Some(child) = map.get(*key) {
                    walk(child, rest, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(arguments, &path.split('.').collect::<Vec<_>>(), &mut out);
    out
}

/// Whether `id` is designated by `wanted`: whole, or by a prefix of 8 characters or more.
fn names(id: &str, wanted: &str) -> bool {
    id == wanted || (wanted.len() >= 8 && id.to_ascii_lowercase().starts_with(&wanted.to_ascii_lowercase()))
}

/// The folders of everything `value` may designate, readable or not.
fn folders_of(store: &Store, state: &State, account: &str, kind: Kind, value: &str) -> Vec<String> {
    let alias = |name: &str| {
        state.aliases.iter().find(|(known, _)| known.eq_ignore_ascii_case(name)).map(|(_, id)| id.as_str())
    };
    let notes = |wanted: &str| -> Vec<String> {
        state
            .notes
            .values()
            .filter(|note| note.account == account && names(&note.id, wanted))
            .map(|note| note.space.clone())
            .collect()
    };
    match kind {
        Folder => vec![value.to_string()],
        Note => match value.strip_prefix('@') {
            Some(name) => alias(name).map(notes).unwrap_or_default(),
            None => notes(value),
        },
        Table => {
            let by_name = crate::rules::norm(value.trim());
            state
                .bases
                .values()
                .filter(|base| base.account == account)
                .filter(|base| names(&base.id, value) || crate::rules::norm(&base.name) == by_name)
                .map(|base| base.space.clone())
                .collect()
        }
        Row => state
            .bases
            .values()
            .filter(|base| base.account == account)
            .filter(|base| base.row_log.iter().any(|row| names(&row.id, value)))
            .map(|base| base.space.clone())
            .collect(),
        File => state
            .files
            .values()
            .filter(|file| file.account == account && names(&file.id, value))
            .map(|file| file.space.clone())
            .collect(),
        Card => store
            .card(account, value, arcula_core::now())
            .ok()
            .flatten()
            .map(|card| vec![card.space])
            .unwrap_or_default(),
    }
}
