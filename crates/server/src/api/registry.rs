// SPDX-License-Identifier: AGPL-3.0-only
//! The command list: one definition per command (name, audience, description, arguments and the
//! operations it may run). The MCP tool list and the HTTP command list are generated from it;
//! the rights of each operation are in [`super::gate`].

use arcula_core::{KeyAuth, KeyScope};
use serde_json::{json, Map, Value};

use super::gate;
use crate::{mcp, App};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    /// Offered to assistants and bots over MCP, and on the HTTP API.
    Assistant,
    /// Like `Assistant`, listed only for a key that reaches health data.
    Health,
    /// On the HTTP API only; over MCP the name is answered but not listed.
    App,
}

/// Where the description and the arguments of a command come from.
#[derive(Clone, Copy)]
pub enum Shape {
    /// Written here: description, arguments as `name:type` (`*` when required, `[]` for a list
    /// of strings, `[object]` for a list of objects).
    Own(&'static str, &'static [&'static str]),
    /// Same command as the tool of that name: its definition is the one the server already has.
    Same,
}

pub struct Command {
    pub name: &'static str,
    pub audience: Audience,
    pub shape: Shape,
    /// The operations it may run. The first one is the default.
    pub operations: &'static [&'static str],
}

const fn own(
    name: &'static str,
    description: &'static str,
    arguments: &'static [&'static str],
    operations: &'static [&'static str],
) -> Command {
    Command { name, audience: Audience::Assistant, shape: Shape::Own(description, arguments), operations }
}

const fn same(name: &'static str, audience: Audience, operations: &'static [&'static str]) -> Command {
    Command { name, audience, shape: Shape::Same, operations }
}

const TELEGRAPHIC: &str = " Write telegraphic: reader = LLM; no articles, filler. Keep exact: numbers, dates, names, paths, ids, negations, quotes. Text meant for a person: whole.";

pub const COMMANDS: &[Command] = &[
    own(
        "start",
        "Once per conversation: rights, todo, tasks, instructions, journal, agent notes. show: access|whoami|status|help instead.",
        &["agent:string", "show:string"],
        &["start", "access", "whoami", "status", "aide"],
    ),
    own(
        "folders",
        "Folders (spaces) with counts; pick before writing, never invent a name. show: stats|dashboards|rules (write rules; history). dashboard: id -> its cards and rows.",
        &["show:string", "dashboard:string", "space:string", "parent:string", "writable:boolean", "short:boolean", "detail:boolean", "history:boolean", "cursor:string"],
        &["spaces", "stats", "dashboards", "dashboard_snapshot", "regles_lire"],
    ),
    own(
        "folder_save",
        "Create (name+label, parent?) or move (name, parent) a folder. alias+id: stable @name for a note; alias+remove. journal_alias+space: journal #routing. rules/mode/similar/force + reason: write rules of space (omit: general); undo: entry id + reason.",
        &["name:string", "label:string", "parent:string", "alias:string", "id:string", "remove:boolean", "journal_alias:string", "space:string", "reason:string", "mode:string", "similar:string", "force:string", "origin:string", "rules:[object]", "undo:string"],
        &["space_create", "space_move", "alias_set", "alias_remove", "daily_alias_set", "regles_modifier", "regles_annuler"],
    ),
    own(
        "recall",
        "Word search of person's notes. FIRST for questions about them/theirs, even without naming Scribe; not general knowledge. Accents, case, filler words ignored. All words first, then FR/EN synonyms, then near notes: approximate: true, match_percent = closeness rank, not truth. No query: list notes, newest first. show: tags. Filters: space, tags (tags_mode all|any), since/until (unix s), pinned, status. limit, cursor. full true: full texts.",
        &["query:string", "show:string", "space:string", "pinned:boolean", "tags:[]", "since:integer", "until:integer", "tags_mode:string", "status:string", "limit:integer", "cursor:string", "full:boolean"],
        &["recall", "list", "tags"],
    ),
    own(
        "read",
        "One full note by id or @alias; history true: its versions. journal true (date?): daily page. space alone: laws and truths that apply to that folder, inherited included.",
        &["id:string", "history:boolean", "journal:boolean", "date:string", "space:string"],
        &["read", "history", "daily_read", "law_read"],
    ),
    own(
        "remember",
        "Store ONE fact per note, line1=title, in space. recall first; known note changed: id+text+reason (never a second note). notes: several. journal true: append to daily page. kind law|truth + space: standing rule or fact of a folder (id to edit). Outcomes: created; duplicate (no write, no retry); similar (restates -> update it); conflict (merge, retry on current). origin [app,id]: safe retry. row/rows: table rows required by write rules.",
        &["space:string", "text:string", "tags:[]", "id:string", "reason:string", "expected_version:integer", "notes:[object]", "journal:boolean", "date:string", "kind:string", "title:string", "also_in:[]", "origin:[]", "at:integer", "allow_personal:boolean", "force:boolean", "row:object", "rows:[object]"],
        &["remember", "supersede", "remember_many", "daily_append", "law_save"],
    ),
    own(
        "note_set",
        "One change to a note, text unchanged: pinned, tags (whole list), to_space (id or ids), or confirm (state note still true).",
        &["id:string", "ids:[]", "pinned:boolean", "tags:[]", "to_space:string", "confirm:boolean", "allow_personal:boolean"],
        &["pin", "tags_set", "move", "confirm"],
    ),
    own(
        "retire",
        "Retire (hide, history kept) with reason. kind: note (default; restore true brings back), row, table (empty), file, folder (empty; id = name), task, law (with space).",
        &["id*:string", "reason:string", "kind:string", "restore:boolean", "space:string", "token:string", "agent:string"],
        &["retire", "restore", "base_retire", "base_drop", "file_retire", "space_retire", "card_retire", "law_retire"],
    ),
    same("file_put", Audience::Assistant, &["file_put"]),
    own(
        "file_get",
        "id: file as base64 (8 MB max). No id: active files, newest first (query = name part, space, limit, cursor).",
        &["id:string", "query:string", "space:string", "limit:integer", "cursor:string", "full:boolean"],
        &["file_get", "file_list"],
    ),
    same("base_list", Audience::Assistant, &["base_list"]),
    same("base_rows", Audience::Assistant, &["base_rows"]),
    own(
        "base_create",
        "Named table in space. columns {name, kind: text|number|integer|bool|date, required?}, immutable. Admin, computed view: source + group_by, or remove.",
        &["space*:string", "name*:string", "columns:[object]", "source:string", "group_by:string", "metrics:[]", "labels:object", "remove:boolean"],
        &["base_create", "view_set"],
    ),
    same("base_add", Audience::Assistant, &["base_add"]),
    same("base_update", Audience::Assistant, &["base_update"]),
    own(
        "tasks",
        "Tasks of one space or all (state: a_faire, en_cours, a_controler, fait). id: one task with comments. next true: next ready task. todo true + space: pinned todo + tasks.",
        &["space:string", "state:string", "id:string", "next:boolean", "todo:boolean", "full:boolean", "agent:string"],
        &["card_list", "card_read", "card_next", "todo"],
    ),
    own(
        "task_save",
        "No id: create in space (title, or cards {title, body?, priority?, due?, depends_on?, after?}). With id, one of: state (fait needs result; version+proof = delivery), blocked (reason), unblock true, assignee (empty removes). token from task_claim.",
        &["space:string", "title:string", "body:string", "priority:integer", "repeat:string", "due:string", "depends_on:[]", "cards:[object]", "id:string", "state:string", "result:string", "version:string", "proof:string", "blocked:string", "unblock:boolean", "assignee:string", "token:string", "agent:string"],
        &["card_add", "card_move", "card_block", "card_unblock", "card_assign"],
    ),
    own(
        "task_claim",
        "Take a task before working (action claim, default): one holder, 30 min; keep token. renew, release.",
        &["id*:string", "action:string", "token:string", "agent:string"],
        &["card_claim", "card_renew", "card_release"],
    ),
    own(
        "task_comment",
        "Comment or link on a task.",
        &["id*:string", "text*:string", "agent:string"],
        &["card_comment"],
    ),
    same("health_ingest", Audience::Health, &["health_ingest"]),
    same("health_day", Audience::Health, &["health_day"]),
    same("health_statuses", Audience::Health, &["health_statuses"]),
    same("health_status_set", Audience::Health, &["health_status_set"]),
    // Apple Health register. A health token keeps its own list, with the report of the app.
    same("health_entry_add", Audience::Health, &["health_entry_add"]),
    same("health_entry_list", Audience::Health, &["health_entry_list"]),
    same("health_entry_cancel", Audience::Health, &["health_entry_cancel"]),
    // For the app and the command line.
    same("keys_list", Audience::App, &["keys_list"]),
    same("storage_list", Audience::App, &["storage_list"]),
    same("import_status", Audience::App, &["import_status"]),
    same("anomalies", Audience::App, &["anomalies"]),
    same("review", Audience::App, &["review"]),
    same("janitor_status", Audience::App, &["janitor_status"]),
    same("janitor_run", Audience::App, &["janitor_run"]),
    same("janitor_review", Audience::App, &["janitor_review"]),
    same("health_ingest_notes", Audience::App, &["health_ingest_notes"]),
    same("voice_tasks", Audience::App, &["voice_tasks"]),
    same("voice_task", Audience::App, &["voice_task"]),
    same("voice_upload_start", Audience::App, &["voice_upload_start"]),
    same("voice_settings", Audience::App, &["voice_settings"]),
];

pub fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.name == name)
}

// ---------------------------------------------------------------------------------------------
// From a command to the operation that runs

fn has(args: &Value, name: &str) -> bool {
    args.get(name).is_some_and(|value| !value.is_null())
}

fn word<'a>(args: &'a Value, name: &str) -> &'a str {
    args.get(name).and_then(Value::as_str).unwrap_or("").trim()
}

fn flag(args: &Value, name: &str) -> bool {
    args.get(name).and_then(Value::as_bool).unwrap_or(false)
}

/// The arguments listed, under their new names (`new=old`).
fn pick(args: &Value, names: &[&str]) -> Value {
    let mut out = Map::new();
    for name in names {
        let (to, from) = name.split_once('=').unwrap_or((name, name));
        if has(args, from) {
            out.insert(to.to_string(), args[from].clone());
        }
    }
    Value::Object(out)
}

fn without(args: &Value, names: &[&str]) -> Value {
    let mut out = args.clone();
    if let Some(map) = out.as_object_mut() {
        names.iter().for_each(|name| {
            map.remove(*name);
        });
    }
    out
}

/// The operation and arguments of a call. A name that is not a command, or a command called
/// with the arguments of the tool it replaces, goes through unchanged.
pub(super) fn route(name: &str, args: &Value) -> Result<(String, Value), String> {
    let kept = |operation: &str| Ok((operation.to_string(), args.clone()));
    let to = |operation: &str, arguments: Value| Ok((operation.to_string(), arguments));
    match name {
        "start" => match word(args, "show") {
            "" => kept("start"),
            "access" => to("access", json!({})),
            "whoami" => to("whoami", json!({})),
            "status" => to("status", json!({})),
            "help" => to("aide", json!({})),
            _ => Err("show: access, whoami, status or help".into()),
        },
        "folders" => {
            if has(args, "dashboard") {
                return to("dashboard_snapshot", pick(args, &["id=dashboard"]));
            }
            match word(args, "show") {
                "" => to("spaces", pick(args, &["parent", "writable", "short", "cursor"])),
                "stats" => to("stats", pick(args, &["space", "detail"])),
                "dashboards" => to("dashboards", json!({})),
                "rules" => to("regles_lire", pick(args, &["space", "history"])),
                _ => Err("show: stats, dashboards or rules".into()),
            }
        }
        "folder_save" => {
            if has(args, "undo") {
                to("regles_annuler", pick(args, &["entry=undo", "reason"]))
            } else if ["rules", "mode", "similar", "force", "origin"].iter().any(|key| has(args, key)) {
                to("regles_modifier", pick(args, &["space", "reason", "mode", "similar", "force", "rules", "origin"]))
            } else if has(args, "journal_alias") {
                to("daily_alias_set", pick(args, &["alias=journal_alias", "space"]))
            } else if has(args, "alias") {
                if flag(args, "remove") {
                    to("alias_remove", pick(args, &["name=alias"]))
                } else {
                    to("alias_set", pick(args, &["name=alias", "id"]))
                }
            } else if has(args, "label") {
                to("space_create", pick(args, &["name", "label", "parent"]))
            } else if has(args, "name") {
                to("space_move", pick(args, &["name", "parent"]))
            } else {
                Err("give name (folder), alias, journal_alias, rules or undo".into())
            }
        }
        "recall" => {
            if word(args, "show") == "tags" {
                to("tags", pick(args, &["space", "query", "limit"]))
            } else if has(args, "show") {
                Err("show: tags".into())
            } else if word(args, "query").is_empty() {
                to("list", without(args, &["query"]))
            } else {
                kept("recall")
            }
        }
        "read" => {
            if flag(args, "journal") {
                to("daily_read", pick(args, &["date"]))
            } else if has(args, "id") {
                if flag(args, "history") {
                    to("history", pick(args, &["id"]))
                } else {
                    kept("read")
                }
            } else if has(args, "space") {
                to("law_read", pick(args, &["space"]))
            } else {
                kept("read")
            }
        }
        "remember" => {
            if matches!(word(args, "kind"), "law" | "truth") {
                to("law_save", pick(args, &["space", "kind", "text", "title", "id"]))
            } else if has(args, "notes") && !has(args, "text") {
                to("remember_many", pick(args, &["space", "notes", "allow_personal", "force"]))
            } else if flag(args, "journal") {
                to("daily_append", pick(args, &["text", "date", "row", "rows"]))
            } else if has(args, "id") && !has(args, "space") {
                to("supersede", pick(args, &["id", "text", "reason", "tags", "expected_version", "allow_personal"]))
            } else {
                kept("remember")
            }
        }
        "note_set" => {
            let asked: Vec<&str> = ["pinned", "tags", "to_space", "confirm"].into_iter().filter(|key| has(args, key)).collect();
            match asked.as_slice() {
                ["pinned"] => to("pin", pick(args, &["id", "pinned"])),
                ["tags"] => to("tags_set", pick(args, &["id", "tags"])),
                ["confirm"] if flag(args, "confirm") => to("confirm", pick(args, &["id"])),
                ["to_space"] => {
                    let mut moved = pick(args, &["ids", "to_space", "allow_personal"]);
                    if !has(args, "ids") {
                        moved["ids"] = json!([word(args, "id")]);
                    }
                    to("move", moved)
                }
                _ => Err("give one of pinned, tags, to_space, confirm true".into()),
            }
        }
        "retire" => match word(args, "kind") {
            "" | "note" if flag(args, "restore") => to("restore", pick(args, &["id"])),
            "" => kept("retire"),
            "note" => to("retire", pick(args, &["id", "reason"])),
            "row" => to("base_retire", pick(args, &["row=id", "reason"])),
            "table" => to("base_drop", pick(args, &["base=id", "reason"])),
            "file" => to("file_retire", pick(args, &["id", "reason"])),
            "folder" => to("space_retire", pick(args, &["space=id"])),
            "task" => to("card_retire", pick(args, &["id", "reason", "token", "agent"])),
            "law" => to("law_retire", pick(args, &["space", "id", "reason"])),
            _ => Err("kind: note, row, table, file, folder, task or law".into()),
        },
        "file_get" => {
            if has(args, "id") {
                to("file_get", pick(args, &["id"]))
            } else {
                to("file_list", args.clone())
            }
        }
        "base_create" => {
            if has(args, "source") || has(args, "remove") {
                to("view_set", args.clone())
            } else {
                kept("base_create")
            }
        }
        "tasks" => {
            if has(args, "id") {
                to("card_read", pick(args, &["id"]))
            } else if flag(args, "next") {
                to("card_next", pick(args, &["space", "agent"]))
            } else if flag(args, "todo") {
                to("todo", pick(args, &["space", "full"]))
            } else {
                to("card_list", pick(args, &["space", "state"]))
            }
        }
        "task_save" => {
            if !has(args, "id") {
                return kept("card_add");
            }
            let asked: Vec<&str> = ["state", "blocked", "unblock", "assignee"].into_iter().filter(|key| has(args, key)).collect();
            match asked.as_slice() {
                ["state"] => to("card_move", pick(args, &["id", "to=state", "result", "version", "proof", "token", "agent"])),
                ["blocked"] => to("card_block", pick(args, &["id", "reason=blocked", "token", "agent"])),
                ["unblock"] if flag(args, "unblock") => to("card_unblock", pick(args, &["id", "token", "agent"])),
                ["assignee"] => to("card_assign", pick(args, &["id", "assignee", "token", "agent"])),
                _ => Err("with id, give one of state, blocked, unblock true, assignee".into()),
            }
        }
        "task_claim" => {
            let arguments = without(args, &["action"]);
            match word(args, "action") {
                "" | "claim" => to("card_claim", arguments),
                "renew" => to("card_renew", arguments),
                "release" => to("card_release", arguments),
                _ => Err("action: claim, renew or release".into()),
            }
        }
        "task_comment" => kept("card_comment"),
        _ => kept(name),
    }
}

// ---------------------------------------------------------------------------------------------
// Lists generated from the commands

/// Whether the key reaches health data: a readable folder that holds a health table, or one an
/// app with the right to the Apple Health register is signed in to.
fn reaches_health(app: &App, auth: &KeyAuth) -> bool {
    // Read before the memory is held.
    if crate::health::entries::read_spaces(app, &auth.account).iter().any(|space| auth.allows_space(space)) {
        return true;
    }
    let Some(store) = app.memory(&auth.account) else { return false };
    let Ok(state) = store.state() else { return false };
    let found = state
        .live_bases(&auth.account)
        .any(|base| crate::health::is_health_table(&base.name) && auth.allows_space(&base.space));
    found
}

fn schema(arguments: &[&str]) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for argument in arguments {
        let (name, kind) = argument.split_once(':').unwrap_or((argument, "string"));
        let (name, needed) = match name.strip_suffix('*') {
            Some(name) => (name, true),
            None => (name, false),
        };
        let property = match kind {
            "[]" => json!({ "type": "array", "items": { "type": "string" } }),
            "[object]" => json!({ "type": "array", "items": { "type": "object" } }),
            other => json!({ "type": other }),
        };
        properties.insert(name.to_string(), property);
        if needed {
            required.push(json!(name));
        }
    }
    json!({ "type": "object", "properties": properties, "required": required })
}

/// The definition of one command. `same` holds the definitions the server already has.
fn definition(command: &Command, same: &[Value]) -> Option<Value> {
    let mut tool = match command.shape {
        Shape::Own(description, arguments) => {
            let mut description = description.to_string();
            if command.name == "remember" {
                description.push_str(TELEGRAPHIC);
            }
            json!({ "name": command.name, "description": description, "inputSchema": schema(arguments) })
        }
        Shape::Same => same.iter().find(|tool| tool["name"] == command.name)?.clone(),
    };
    let operations: Vec<&gate::Rule> = command.operations.iter().filter_map(|name| gate::rule(name)).collect();
    let writes = operations.iter().any(|rule| rule.writes);
    let destructive = matches!(command.name, "retire");
    tool["annotations"] = json!({
        "readOnlyHint": !writes,
        "destructiveHint": destructive,
        "idempotentHint": !writes,
        "openWorldHint": false,
    });
    Some(tool)
}

/// The definitions the server already has, as the widest key sees them.
fn known(auth: &KeyAuth) -> Vec<Value> {
    let widest = KeyAuth { scope: KeyScope::Admin, spaces: None, rights: None, ..auth.clone() };
    mcp::tools_for(&widest)
}

fn visible(app: &App, auth: &KeyAuth, app_commands: bool) -> Vec<(&'static Command, Value)> {
    let same = known(auth);
    let health = reaches_health(app, auth);
    COMMANDS
        .iter()
        .filter(|command| match command.audience {
            Audience::Assistant => true,
            Audience::Health => health,
            Audience::App => app_commands,
        })
        .filter_map(|command| definition(command, &same).map(|tool| (command, tool)))
        .collect()
}

/// The MCP tool list. A health key keeps its own list, unchanged.
pub(super) fn tools(app: &App, auth: &KeyAuth) -> Vec<Value> {
    if auth.scope == KeyScope::Health {
        return mcp::tools_for(auth);
    }
    visible(app, auth, false).into_iter().map(|(_, tool)| tool).collect()
}

/// The HTTP command list: the MCP commands plus those of the app.
pub(super) fn commands(app: &App, auth: &KeyAuth) -> Vec<Value> {
    if auth.scope == KeyScope::Health {
        return mcp::tools_for(auth);
    }
    visible(app, auth, true)
        .into_iter()
        .map(|(command, mut tool)| {
            tool["audience"] = json!(match command.audience {
                Audience::Assistant => "assistant",
                Audience::Health => "health",
                Audience::App => "app",
            });
            tool
        })
        .collect()
}

/// Whether the HTTP API answers `name` for this key. A health command that is not listed is
/// still answered, as over MCP.
pub(super) fn offers(auth: &KeyAuth, name: &str) -> bool {
    if auth.scope == KeyScope::Health {
        return mcp::tools_for(auth).iter().any(|tool| tool["name"] == name);
    }
    find(name).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_command_is_named_once_and_only_runs_checked_operations() {
        let mut seen = BTreeSet::new();
        for command in COMMANDS {
            assert!(seen.insert(command.name), "{} twice", command.name);
            assert!(!command.operations.is_empty(), "{}", command.name);
            for operation in command.operations {
                assert!(gate::rule(operation).is_some(), "{}: {operation} has no access rule", command.name);
            }
        }
    }

    #[test]
    fn every_command_has_a_definition() {
        let all = known(&KeyAuth::local("someone"));
        for command in COMMANDS {
            let tool = definition(command, &all).unwrap_or_else(|| panic!("{} has no definition", command.name));
            assert!(tool["description"].as_str().is_some_and(|text| !text.is_empty()), "{}", command.name);
        }
    }

    #[test]
    fn every_tool_of_the_current_list_has_an_access_rule() {
        let local = KeyAuth::local("someone");
        let mut names = mcp::tool_names_for(&local);
        names.extend(["spaces_list", "memory_search", "memory_read", "memory_write", "memory_retract"].map(String::from));
        let health = KeyAuth { scope: KeyScope::Health, spaces: Some(Vec::new()), entries: true, ..local };
        names.extend(mcp::tool_names_for(&health));
        for name in names {
            assert!(gate::rule(&name).is_some(), "{name} has no access rule");
        }
    }

    #[test]
    fn a_command_called_like_the_tool_it_replaces_is_that_tool() {
        for (name, args) in [
            ("remember", json!({ "space": "a", "text": "t", "origin": ["x", "1"] })),
            ("retire", json!({ "id": "abc", "reason": "r" })),
            ("recall", json!({ "query": "q", "space": "a" })),
            ("read", json!({ "id": "abc" })),
            ("start", json!({ "agent": "x" })),
            ("supersede", json!({ "id": "abc", "text": "t", "reason": "r" })),
        ] {
            assert_eq!(route(name, &args).unwrap(), (name.to_string(), args));
        }
    }
}
