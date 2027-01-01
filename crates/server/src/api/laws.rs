// SPDX-License-Identifier: AGPL-3.0-only
//! Laws and truths through the note commands (`read` of a folder, `remember` and `retire` with
//! a kind). One resolver reads what a folder inherits; the core writers keep a folder from
//! removing or weakening what it inherits.
//!
//! A key that reads a folder is shown the whole list that applies to it, inherited items
//! included: their text and the folder they come from, and nothing else of that folder. The one
//! exception is a link written where the key can write, to a folder it cannot read: such an item
//! is only counted, so that a key cannot pull it in by itself.

use arcula_core::laws::{self, Budget, Entry, ItemKind, NewItem, Tree, Via, WriteError};
use arcula_core::{KeyAuth, State};
use serde_json::{json, Value};

use super::{content, refusal};
use crate::App;

pub(super) fn handles(operation: &str) -> bool {
    matches!(operation, "law_read" | "law_save" | "law_retire")
}

/// The folder whose own laws apply everywhere, named as for the bots.
fn general() -> String {
    std::env::var("ARCULA_BOTS_GENERAL_SPACE")
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "assistants".to_string())
}

fn tree(state: &State, account: &str) -> Tree {
    let parents = state
        .spaces
        .iter()
        .filter(|((owner, space), _)| owner == account && !state.is_retired(account, space))
        .map(|((_, space), info)| (space.clone(), info.parent.clone()))
        .collect();
    Tree::new(parents, Some(&general()))
}

pub(super) fn call(app: &App, auth: &KeyAuth, operation: &str, arguments: &Value) -> Value {
    let aliases = crate::daily::aliases_of(app, &auth.account);
    let (auth, params) =
        crate::vaults::canonical_request(&aliases, auth, &json!({ "name": operation, "arguments": arguments }));
    let arguments = &params["arguments"];
    let outcome = if operation == "law_read" {
        read(app, &auth, arguments)
    } else {
        app.with_account_lock(&auth.account, || write(app, &auth, operation, arguments))
            .unwrap_or(Err(("store_unavailable", "write in progress on this account, try again".to_string())))
    };
    match outcome {
        Ok(value) => content(value, false),
        Err((code, detail)) => refusal(code, &detail),
    }
}

type Fail = (&'static str, String);

fn text<'a>(arguments: &'a Value, name: &str) -> &'a str {
    arguments.get(name).and_then(Value::as_str).unwrap_or("")
}

fn item(entry: &Entry) -> Value {
    let mut value = json!({ "id": entry.id, "space": entry.owner, "text": entry.text, "via": entry.via });
    if !entry.title.is_empty() {
        value["title"] = json!(entry.title);
    }
    if !entry.included {
        value["over_budget"] = json!(true);
    }
    value
}

fn read(app: &App, auth: &KeyAuth, arguments: &Value) -> Result<Value, Fail> {
    let space = text(arguments, "space");
    let store = app.memory(&auth.account).ok_or(("store_unavailable", "store busy".to_string()))?;
    let state = store.state().map_err(|_| ("internal_error", "Internal error".to_string()))?;
    let tree = tree(&state, &auth.account);
    if !tree.parents.contains_key(space) {
        return Err(("space_not_found", format!("space \"{space}\" unknown or retired")));
    }
    #[cfg(feature = "bots")]
    let effective = {
        let roles = crate::bots::roles_of(&store, &state, &auth.account, space, &general())
            .ok_or(("store_unavailable", "store busy".to_string()))?;
        laws::effective_with(&state, &auth.account, &tree, space, Budget::default(), &roles.items)
    };
    #[cfg(not(feature = "bots"))]
    let effective = laws::effective(&state, &auth.account, &tree, space, Budget::default());

    let visible = |entry: &&Entry| {
        entry.via != Via::Linked || auth.allows_space(&entry.owner) || !auth.writes_space(&entry.shown_in)
    };
    let shown = |entries: &[Entry]| -> Vec<Value> { entries.iter().filter(visible).map(item).collect() };
    let (laws, truths) = (shown(&effective.laws), shown(&effective.truths));
    let hidden = effective.laws.len() + effective.truths.len() - laws.len() - truths.len();
    let notices: Vec<&str> = effective
        .notices
        .iter()
        .filter(|notice| notice.space.is_empty() || auth.allows_space(&notice.space))
        .map(|notice| notice.message.as_str())
        .collect();
    let mut value = json!({ "space": space, "laws": laws, "truths": truths });
    if hidden > 0 {
        value["hidden"] = json!(hidden);
    }
    if !notices.is_empty() {
        value["notices"] = json!(notices);
    }
    Ok(value)
}

fn refused(error: WriteError) -> Fail {
    match error {
        WriteError::Invalid { message, .. } => ("invalid_argument", message),
        WriteError::NotFound => ("law_not_found", "no such item in this folder".to_string()),
        WriteError::Refused(message) => ("conflict", message),
        WriteError::Store(_) => ("internal_error", "Internal error".to_string()),
    }
}

fn write(app: &App, auth: &KeyAuth, operation: &str, arguments: &Value) -> Result<Value, Fail> {
    let space = text(arguments, "space");
    let id = text(arguments, "id");
    let actor = auth.writer_name().to_string();
    let now = arcula_core::now();
    let mut store = app.memory(&auth.account).ok_or(("store_unavailable", "store busy".to_string()))?;
    let state = store.state().map_err(|_| ("internal_error", "Internal error".to_string()))?;
    let tree = tree(&state, &auth.account);
    if !tree.parents.contains_key(space) {
        return Err(("space_not_found", format!("space \"{space}\" unknown or retired")));
    }
    if operation == "law_retire" {
        laws::retire_item(&mut store, &state, &auth.account, space, id, text(arguments, "reason"), &actor, now)
            .map_err(refused)?;
        return Ok(json!({ "retired": id }));
    }
    let (title, body) = (arguments.get("title").and_then(Value::as_str), text(arguments, "text"));
    let warnings = crate::compat::guard_text(
        app,
        &state,
        auth,
        &[space],
        &format!("{}\n{body}", title.unwrap_or("")),
        false,
    )?;
    let written = if id.is_empty() {
        let new = NewItem {
            kind: ItemKind::parse(text(arguments, "kind")),
            title: title.unwrap_or("").to_string(),
            text: body.to_string(),
            source: None,
        };
        laws::create_item(&mut store, &state, &tree, &auth.account, space, &new, &actor, now).map_err(refused)?
    } else {
        let body = (!body.is_empty()).then_some(body);
        laws::update_item(&mut store, &state, &auth.account, space, id, title, body, &actor, now).map_err(refused)?
    };
    let mut value = json!({ "id": written.id, "space": written.space, "kind": written.kind });
    if !warnings.is_empty() {
        value["warnings"] = json!(warnings);
    }
    Ok(value)
}
