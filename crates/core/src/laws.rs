// SPDX-License-Identifier: AGPL-3.0-only
//! Laws: the standing instructions of the memory (docs/laws-and-truths.md).
//!
//! They are memory data, not bot configuration. Each folder (space) has a list of atomic
//! items kept as rows of a native base named [`BASE_NAME`], so they get the history, the
//! supersede and the listing of every base for free. A bot, the web workspace and any
//! other reader only READ the effective list through [`effective`].
//!
//! A **law** is a rule or a durable fact that holds for the folder. Older rows and API
//! clients still say `truth`: they are read as laws, and a migration turns every truth row
//! into a law row keeping its text, source and order.
//!
//! Inheritance runs from the top: the items at the top level of the general folder (the
//! Assistants root, named by the configuration) apply to every folder of every root, then each
//! folder of the branch adds its own. A child folder can mark an inherited law as "does not
//! apply here", with a reason (an exception row, journaled like every row). An item can also
//! be linked from another folder: the link is a row that points at the item, so editing the
//! item in one place updates every folder that links it.
//!
//! The pinned notes written before this model (instructions, rules, todo) are never
//! rewritten or split here: they appear in the chain as legacy notes, with their source id.
//! Only the normal chain brings them: the legacy notes of the general folder do not reach the
//! other roots (only its laws do).

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::error::Error;
use crate::event::EventKind;
use crate::state::{Base, BaseColumn, BaseRow, NoteStatus, RowStatus, State};
use crate::store::{NewEvent, Store};

/// Name of the base that holds the items of a folder.
pub const BASE_NAME: &str = "laws-and-truths";
/// Origin application written on every row, so an item keeps its identity across edits.
pub const APP: &str = "laws";

/// The folders of an account and the one whose items apply everywhere.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    /// `space -> parent` of the live folders.
    pub parents: BTreeMap<String, Option<String>>,
    /// The general folder: its own items apply to every folder, itself and its subfolders included.
    pub general: Option<String>,
}

impl Tree {
    pub fn new(parents: BTreeMap<String, Option<String>>, general: Option<&str>) -> Self {
        let general = general.filter(|name| parents.contains_key(*name)).map(str::to_string);
        Tree { parents, general }
    }
}

pub const TITLE_MAX: usize = 120;
pub const TEXT_MAX: usize = 1200;
pub const REASON_MIN: usize = 3;
pub const REASON_MAX: usize = 300;
pub const ITEMS_MAX: usize = 200;
pub const IMPORT_MAX: usize = 50;

/// Hard budgets of the prompt, in estimated tokens (one token is about four characters).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Budget {
    pub laws: usize,
    pub legacy: usize,
    pub todo: usize,
}

impl Default for Budget {
    fn default() -> Self {
        // One list replaced the two former lists: the same total room as before.
        Budget { laws: 6000, legacy: 3000, todo: 1500 }
    }
}

/// Estimated tokens of a text: characters divided by four, rounded up. An estimate, not a tokenizer.
pub fn tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Law,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ItemKind::Law => "law",
        }
    }
    /// `truth` is accepted during the transition and maps to `law`.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "law" | "truth" => Some(ItemKind::Law),
            _ => None,
        }
    }
}

/// An item written in a folder.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Item {
    /// Stable identifier: the same across edits.
    pub id: String,
    /// Identifier of the current row of the base.
    pub row: String,
    pub space: String,
    pub kind: ItemKind,
    pub title: String,
    pub text: String,
    pub order: f64,
    /// Where the item was lifted from, for example `note:<id>@v<version>`.
    pub source: Option<String>,
    pub created_at: i64,
    pub changed_at: i64,
    pub version: usize,
}

/// A reference to an item of another folder.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Link {
    pub id: String,
    pub space: String,
    pub target_space: String,
    pub target_item: String,
    pub order: f64,
    pub created_at: i64,
}

/// "This inherited law does not apply here", with the reason.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Exception {
    pub id: String,
    pub space: String,
    pub target_space: String,
    pub target_item: String,
    pub reason: String,
    pub created_at: i64,
}

/// What one folder holds itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Own {
    pub items: Vec<Item>,
    pub links: Vec<Link>,
    pub exceptions: Vec<Exception>,
}

fn columns() -> Vec<BaseColumn> {
    let column = |name: &str, kind: &str, required: bool| BaseColumn { name: name.into(), kind: kind.into(), required };
    vec![
        column("kind", "text", true),
        column("title", "text", false),
        column("text", "text", false),
        column("order", "number", false),
        column("source", "text", false),
        column("ref_space", "text", false),
        column("ref_item", "text", false),
    ]
}

/// The live base of a folder, if it has one.
pub fn base_of<'a>(state: &'a State, account: &str, space: &str) -> Option<&'a Base> {
    state
        .bases
        .values()
        .find(|base| base.account == account && base.space == space && !base.is_dropped() && base.name == BASE_NAME)
}

fn text_of(row: &BaseRow, name: &str) -> String {
    row.values.get(name).and_then(Value::as_str).unwrap_or("").to_string()
}

fn identity(row: &BaseRow) -> String {
    match &row.origin {
        Some((app, id)) if app == APP => id.clone(),
        _ => row.id.clone(),
    }
}

/// Creation time and number of versions of a row, walking its chain of replacements.
fn lineage(base: &Base, row: &BaseRow) -> (i64, usize) {
    let (mut created, mut count) = (row.created_at, 1);
    let mut current = row;
    while let Some(previous) = current.replaces.as_deref().and_then(|id| base.row_by_id(id)) {
        created = previous.created_at;
        count += 1;
        current = previous;
        if count > 10_000 {
            break;
        }
    }
    (created, count)
}

/// What a folder holds itself: items, links and exceptions, in display order.
pub fn own(state: &State, account: &str, space: &str) -> Own {
    let mut found = Own::default();
    let Some(base) = base_of(state, account, space) else { return found };
    for row in base.active_rows() {
        if row.status != RowStatus::Active {
            continue;
        }
        let order = row.values.get("order").and_then(Value::as_f64).unwrap_or(f64::MAX);
        let id = identity(row);
        let (created_at, version) = lineage(base, row);
        match text_of(row, "kind").as_str() {
            "law" | "truth" => {
                let Some(kind) = ItemKind::parse(&text_of(row, "kind")) else { continue };
                let source = Some(text_of(row, "source")).filter(|text| !text.is_empty());
                found.items.push(Item {
                    id,
                    row: row.id.clone(),
                    space: space.to_string(),
                    kind,
                    title: text_of(row, "title"),
                    text: text_of(row, "text"),
                    order,
                    source,
                    created_at,
                    changed_at: row.created_at,
                    version,
                });
            }
            "link" => found.links.push(Link {
                id,
                space: space.to_string(),
                target_space: text_of(row, "ref_space"),
                target_item: text_of(row, "ref_item"),
                order,
                created_at,
            }),
            "exception" => found.exceptions.push(Exception {
                id,
                space: space.to_string(),
                target_space: text_of(row, "ref_space"),
                target_item: text_of(row, "ref_item"),
                reason: text_of(row, "text"),
                created_at,
            }),
            _ => {}
        }
    }
    let by_order = |a: f64, b: f64| a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal);
    found.items.sort_by(|a, b| by_order(a.order, b.order).then(a.created_at.cmp(&b.created_at)).then(a.id.cmp(&b.id)));
    found.links.sort_by(|a, b| by_order(a.order, b.order).then(a.created_at.cmp(&b.created_at)).then(a.id.cmp(&b.id)));
    found.exceptions.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
    found
}

/// One item of a folder, by its stable identifier.
pub fn find_item(state: &State, account: &str, space: &str, id: &str) -> Option<Item> {
    own(state, account, space).items.into_iter().find(|item| item.id == id)
}

// ---------------------------------------------------------------------------------------------
// Legacy notes

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LegacyKind {
    Instructions,
    Rules,
    Todo,
}

/// What a pinned note is, from its tags. Instructions win over rules, rules over todo.
pub fn legacy_kind(tags: &[String]) -> Option<LegacyKind> {
    let has = |wanted: &[&str], prefixes: &[&str]| {
        tags.iter().any(|tag| {
            let tag = tag.trim().to_lowercase();
            wanted.contains(&tag.as_str()) || prefixes.iter().any(|prefix| tag.starts_with(prefix))
        })
    };
    if has(&["instructions", "instruction", "consigne", "consignes"], &["instructions-", "consignes/"]) {
        Some(LegacyKind::Instructions)
    } else if has(&["regles", "regle", "rules", "rule", "regles-todo"], &["regles/"]) {
        Some(LegacyKind::Rules)
    } else if has(&["todo"], &["todo/"]) {
        Some(LegacyKind::Todo)
    } else {
        None
    }
}

/// A pinned note written before the model: shown as it is, never rewritten.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LegacyNote {
    pub note_id: String,
    pub space: String,
    pub version: u32,
    pub title: String,
    pub tags: Vec<String>,
    pub kind: LegacyKind,
    /// The text kept in the prompt (cut when over budget).
    pub text: String,
    pub full_tokens: usize,
    pub tokens: usize,
    pub truncated: bool,
    pub included: bool,
    pub updated_at: i64,
    /// `own` or `inherited`, relative to the folder asked for.
    pub via: &'static str,
}

pub(crate) fn legacy_in(state: &State, account: &str, space: &str) -> Vec<(LegacyKind, crate::state::Note)> {
    let mut found: Vec<(LegacyKind, crate::state::Note)> = state
        .notes
        .values()
        .filter(|note| note.account == account && note.space == space && note.pinned)
        .filter(|note| matches!(note.status, NoteStatus::Active | NoteStatus::Confirmed))
        .filter_map(|note| legacy_kind(&note.tags).map(|kind| (kind, (*note).clone())))
        .collect();
    found.sort_by(|a, b| a.1.created_at.cmp(&b.1.created_at).then(a.1.id.cmp(&b.1.id)));
    found
}

// ---------------------------------------------------------------------------------------------
// Resolver

/// Where an entry of the effective list comes from, relative to the folder asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    Own,
    Inherited,
    Linked,
    /// Brought by a permanent role worn by the folder (docs/bots-roles.md).
    Role,
    /// Written in a subfolder: a parent folder reads the laws of its children.
    Child,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Entry {
    pub id: String,
    pub kind: ItemKind,
    pub title: String,
    pub text: String,
    /// The folder that owns the item (where it is edited).
    pub owner: String,
    /// The folder of the chain in which the item is listed.
    pub shown_in: String,
    pub via: Via,
    /// For a linked item, the identifier of the link row (to remove the link).
    pub link: Option<String>,
    pub order: f64,
    pub source: Option<String>,
    pub created_at: i64,
    pub changed_at: i64,
    pub version: usize,
    pub tokens: usize,
    /// False when the item did not fit in the budget: it is stored but not sent to the bot.
    pub included: bool,
}

/// An inherited law that an exception removed from the list.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Excepted {
    pub entry: Entry,
    /// The folder that declared the exception, its identifier and its reason.
    pub declared_in: String,
    pub exception: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Notice {
    pub code: &'static str,
    pub space: String,
    pub item: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ChainLink {
    pub space: String,
    pub laws: usize,
    pub links: usize,
    pub legacy: usize,
    pub todo: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Section {
    pub budget: usize,
    pub tokens: usize,
    pub full_tokens: usize,
    pub entries: usize,
    pub omitted: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Size {
    pub laws: Section,
    pub legacy: Section,
    pub todo: Section,
    pub total_tokens: usize,
    pub total_budget: usize,
    /// Always true: tokens are estimated from characters.
    pub estimate: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Effective {
    pub space: String,
    pub chain: Vec<ChainLink>,
    pub laws: Vec<Entry>,
    pub excepted: Vec<Excepted>,
    pub legacy: Vec<LegacyNote>,
    pub todo: Vec<LegacyNote>,
    pub size: Size,
    pub notices: Vec<Notice>,
    /// The nearest folder above the asked one that contributes something.
    pub inherits_from: Option<String>,
    /// The general folder of this account, whose items show under the `General` heading.
    pub general: Option<String>,
    /// Items, links and legacy notes of the asked folder itself.
    pub own_count: usize,
    /// The role folders whose laws are in the list, in the order they were applied.
    pub roles: Vec<String>,
}

/// Folders of the chain, root first. The general folder comes first for a folder outside its
/// subtree (inside it, it is already the root). Loops end the walk.
pub fn chain_of(tree: &Tree, space: &str) -> (Vec<String>, bool) {
    let mut up = vec![space.to_string()];
    let mut seen = BTreeSet::from([space.to_string()]);
    let mut current = space.to_string();
    let mut looped = false;
    while let Some(parent) = tree.parents.get(&current).cloned().flatten() {
        if !tree.parents.contains_key(&parent) {
            break;
        }
        if !seen.insert(parent.clone()) {
            looped = true;
            break;
        }
        up.push(parent.clone());
        current = parent;
    }
    if let Some(general) = &tree.general {
        if !up.contains(general) {
            up.push(general.clone());
        }
    }
    up.reverse();
    (up, looped)
}

fn entry_of(item: &Item, shown_in: &str, target: &str, link: Option<&Link>) -> Entry {
    let via = if link.is_some() {
        Via::Linked
    } else if item.space == target {
        Via::Own
    } else {
        Via::Inherited
    };
    Entry {
        id: item.id.clone(),
        kind: item.kind,
        title: item.title.clone(),
        text: item.text.clone(),
        owner: item.space.clone(),
        shown_in: shown_in.to_string(),
        via,
        link: link.map(|link| link.id.clone()),
        order: link.map_or(item.order, |link| link.order),
        source: item.source.clone(),
        created_at: item.created_at,
        changed_at: item.changed_at,
        version: item.version,
        tokens: tokens(&item.title) + tokens(&item.text) + 2,
        included: true,
    }
}

/// The effective laws and legacy notes of a folder, with the size report.
///
/// Pure with respect to the state: the same state gives the same answer. It reads only the
/// folders of the chain (and the items they link), never a sibling.
pub fn effective(
    state: &State,
    account: &str,
    tree: &Tree,
    space: &str,
    budget: Budget,
) -> Effective {
    effective_with(state, account, tree, space, budget, &[])
}

/// The laws of one permanent role, to put in the list of a folder that wears it.
#[derive(Clone, Debug)]
pub struct RoleItems {
    /// The role folder (its name is the name of the role).
    pub role: String,
    pub items: Vec<Item>,
}

/// Same as [`effective`] with the permanent roles worn by the folder. The order is: the general
/// folder, then each role (in the order given), then the chain of the folder (ancestors, then
/// the folder). Two roles that say different things under the same title are reported in a
/// `role_conflict` notice; every law stays (both apply, the stricter wins).
pub fn effective_with(
    state: &State,
    account: &str,
    tree: &Tree,
    space: &str,
    budget: Budget,
    roles: &[RoleItems],
) -> Effective {
    let (chain, looped) = chain_of(tree, space);
    // The general folder reaches every root with its laws only. Its pinned legacy notes were
    // never validated as neutral, so they follow the normal chain and nothing else.
    let natural = chain_of(&Tree { parents: tree.parents.clone(), general: None }, space).0;
    let mut notices = Vec::new();
    if looped {
        notices.push(Notice {
            code: "cycle",
            space: space.to_string(),
            item: None,
            message: "The parent links of this branch loop: the chain stops where it repeats.".into(),
        });
    }
    let mut laws: Vec<Entry> = Vec::new();
    let mut legacy: Vec<LegacyNote> = Vec::new();
    let mut todo: Vec<LegacyNote> = Vec::new();
    let mut links_seen = Vec::new();
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut declared: Vec<(usize, Exception)> = Vec::new();
    let mut links_of_chain = Vec::new();

    let roles_after_general = tree.general.as_deref().is_some_and(|general| chain.first().map(String::as_str) == Some(general));
    let mut role_pending = !roles.is_empty();
    let mut role_names = Vec::new();
    let mut by_title: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut push_roles = |laws: &mut Vec<Entry>, notices: &mut Vec<Notice>, seen: &mut BTreeSet<(String, String)>| {
        for role in roles {
            role_names.push(role.role.clone());
            for item in &role.items {
                if !item.title.is_empty() {
                    let key = item.title.to_lowercase();
                    match by_title.get(&key) {
                        Some((other, text)) if *text != item.text => {
                            notices.push(Notice {
                                code: "role_conflict",
                                space: role.role.clone(),
                                item: Some(item.id.clone()),
                                message: format!(
                                    "The roles {other} and {} say different things under the title `{}`: both laws apply, the stricter wins.",
                                    role.role, item.title
                                ),
                            });
                        }
                        Some(_) => {}
                        None => {
                            by_title.insert(key, (role.role.clone(), item.text.clone()));
                        }
                    }
                }
                if seen.insert((item.space.clone(), item.id.clone())) {
                    let mut entry = entry_of(item, &role.role, space, None);
                    entry.via = Via::Role;
                    laws.push(entry);
                }
            }
        }
    };
    if role_pending && !roles_after_general {
        push_roles(&mut laws, &mut notices, &mut seen);
        role_pending = false;
    }

    for (index, folder) in chain.iter().enumerate() {
        let held = own(state, account, folder);
        let mut entries: Vec<(f64, Entry)> = Vec::new();
        for item in &held.items {
            if seen.insert((item.space.clone(), item.id.clone())) {
                entries.push((item.order, entry_of(item, folder, space, None)));
            }
        }
        for link in &held.links {
            let target = find_item(state, account, &link.target_space, &link.target_item);
            match target {
                Some(item) if link.target_space != *folder => {
                    if seen.insert((item.space.clone(), item.id.clone())) {
                        entries.push((link.order, entry_of(&item, folder, space, Some(link))));
                    } else {
                        notices.push(Notice {
                            code: "duplicate_link",
                            space: folder.clone(),
                            item: Some(link.target_item.clone()),
                            message: "A linked item is already in the list through another path.".into(),
                        });
                    }
                }
                _ => notices.push(Notice {
                    code: "broken_link",
                    space: folder.clone(),
                    item: Some(link.target_item.clone()),
                    message: "A link points at an item that no longer exists or is not usable.".into(),
                }),
            }
        }
        entries.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        for (_, entry) in entries {
            laws.push(entry);
        }
        if role_pending {
            push_roles(&mut laws, &mut notices, &mut seen);
            role_pending = false;
        }
        for exception in held.exceptions.iter().cloned() {
            declared.push((index, exception));
        }
        let mut notes = 0;
        let mut todos = 0;
        let legacy_here = if natural.contains(folder) { legacy_in(state, account, folder) } else { Vec::new() };
        for (kind, note) in legacy_here {
            let full = tokens(&note.body) + tokens(&note.title) + 2;
            let record = LegacyNote {
                note_id: note.id.clone(),
                space: folder.clone(),
                version: note.version,
                title: note.title.clone(),
                tags: note.tags.clone(),
                kind,
                text: note.body.clone(),
                full_tokens: full,
                tokens: full,
                truncated: false,
                included: true,
                updated_at: note.updated_at,
                via: if folder == space { "own" } else { "inherited" },
            };
            if kind == LegacyKind::Todo {
                todos += 1;
                todo.push(record);
            } else {
                notes += 1;
                legacy.push(record);
            }
        }
        if todos > 1 {
            notices.push(Notice {
                code: "multiple_todo",
                space: folder.clone(),
                item: None,
                message: format!("{todos} pinned todo notes in this folder: all are shown, none is chosen for you."),
            });
        }
        links_of_chain.push(ChainLink {
            space: folder.clone(),
            laws: held.items.iter().filter(|item| item.kind == ItemKind::Law).count(),
            links: held.links.len(),
            legacy: notes,
            todo: todos,
        });
        links_seen.push(held.exceptions.len());
    }

    // A parent folder reads the laws of its children: every descendant's own items and links
    // are added after the chain, marked `child`. They stay owned by the descendant folder and
    // are read-only here; exceptions of a descendant do not remove them from its parent. The
    // descendants are visited depth first, siblings by folder name, so a child's own branch
    // stays together before the next child.
    let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (folder, parent) in &tree.parents {
        if let Some(parent) = parent {
            children.entry(parent.clone()).or_default().push(folder.clone());
        }
    }
    let mut descendants = Vec::new();
    let mut seen_tree = BTreeSet::from([space.to_string()]);
    let mut stack: Vec<(String, usize)> = vec![(space.to_string(), 0)];
    while let Some((current, index)) = stack.pop() {
        if let Some(kids) = children.get(&current) {
            if index < kids.len() {
                stack.push((current, index + 1));
                let kid = kids[index].clone();
                if seen_tree.insert(kid.clone()) {
                    descendants.push(kid.clone());
                    stack.push((kid, 0));
                }
            }
        }
    }
    for folder in descendants {
        let held = own(state, account, &folder);
        let mut entries: Vec<(f64, Entry)> = Vec::new();
        for item in &held.items {
            if seen.insert((item.space.clone(), item.id.clone())) {
                let mut entry = entry_of(item, &folder, space, None);
                entry.via = Via::Child;
                entries.push((item.order, entry));
            }
        }
        for link in &held.links {
            let target = find_item(state, account, &link.target_space, &link.target_item);
            if let Some(item) = target {
                if link.target_space != folder && seen.insert((item.space.clone(), item.id.clone())) {
                    let mut entry = entry_of(&item, &folder, space, Some(link));
                    entry.via = Via::Child;
                    entries.push((link.order, entry));
                }
            }
        }
        entries.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        for (_, entry) in entries {
            laws.push(entry);
        }
    }

    // Exceptions: they remove an inherited law at their folder and below, never its own item.
    let mut excepted = Vec::new();
    for (index, exception) in declared {
        let position = laws.iter().position(|entry| {
            entry.owner == exception.target_space
                && entry.id == exception.target_item
                && entry.shown_in != exception.space
                && chain.iter().position(|folder| *folder == entry.shown_in).is_some_and(|shown| shown <= index)
        });
        match position {
            Some(position) => {
                let entry = laws.remove(position);
                excepted.push(Excepted {
                    entry,
                    declared_in: exception.space.clone(),
                    exception: exception.id.clone(),
                    reason: exception.reason.clone(),
                });
            }
            None => {
                notices.push(Notice {
                    code: "exception_unused",
                    space: exception.space.clone(),
                    item: Some(exception.target_item.clone()),
                    message: "An exception points at no inherited law of this branch.".into(),
                });
            }
        }
    }

    // Budgets. Laws are atomic: when one does not fit, it and the later ones are left out.
    // Legacy notes may be cut. The todo of the nearest folder comes first.
    let mut size = Size { estimate: true, ..Size::default() };
    size.laws = fit_entries(&mut laws, budget.laws, &mut notices, "laws");
    size.legacy = fit_notes(&mut legacy, budget.legacy, &mut notices, "legacy");
    todo.reverse();
    size.todo = fit_notes(&mut todo, budget.todo, &mut notices, "todo");
    size.total_budget = budget.laws + budget.legacy + budget.todo;
    size.total_tokens = size.laws.tokens + size.legacy.tokens + size.todo.tokens;

    let own_count = links_of_chain
        .iter()
        .find(|link| link.space == space)
        .map_or(0, |link| link.laws + link.links + link.legacy + link.todo);
    let inherits_from = links_of_chain
        .iter()
        .rev()
        .filter(|link| link.space != space)
        .find(|link| link.laws + link.links + link.legacy + link.todo > 0)
        .map(|link| link.space.clone());
    Effective { space: space.to_string(), chain: links_of_chain, laws, excepted, legacy, todo, size, notices, inherits_from, general: tree.general.clone(), own_count, roles: role_names }
}

fn fit_entries(entries: &mut [Entry], budget: usize, notices: &mut Vec<Notice>, name: &str) -> Section {
    let mut section = Section { budget, entries: entries.len(), ..Section::default() };
    let mut open = true;
    for entry in entries.iter_mut() {
        section.full_tokens += entry.tokens;
        if open && section.tokens + entry.tokens <= budget {
            section.tokens += entry.tokens;
        } else {
            open = false;
            entry.included = false;
            section.omitted += 1;
        }
    }
    if section.omitted > 0 {
        notices.push(Notice {
            code: "over_budget",
            space: String::new(),
            item: None,
            message: format!("{} of {} {name} do not fit in {budget} tokens and are not sent to the bot.", section.omitted, entries.len()),
        });
    }
    section
}

fn fit_notes(notes: &mut [LegacyNote], budget: usize, notices: &mut Vec<Notice>, name: &str) -> Section {
    let mut section = Section { budget, entries: notes.len(), ..Section::default() };
    let mut open = true;
    for note in notes.iter_mut() {
        section.full_tokens += note.full_tokens;
        let room = budget.saturating_sub(section.tokens);
        if open && note.full_tokens <= room {
            section.tokens += note.full_tokens;
        } else if open && room >= 50 {
            // Cut on a line or a word, then say so in the text itself.
            let keep = (room.saturating_sub(tokens(&note.title) + 2 + 8)) * 4;
            let mut cut: String = note.text.chars().take(keep).collect();
            if let Some(position) = cut.rfind('\n').filter(|position| *position > cut.len() / 2) {
                cut.truncate(position);
            }
            cut.push_str("\n[cut: over budget]");
            note.tokens = tokens(&cut) + tokens(&note.title) + 2;
            note.text = cut;
            note.truncated = true;
            section.tokens += note.tokens;
            open = false;
            notices.push(Notice {
                code: "note_truncated",
                space: note.space.clone(),
                item: Some(note.note_id.clone()),
                message: format!("A {name} note is cut to fit {budget} tokens."),
            });
        } else {
            open = false;
            note.included = false;
            note.tokens = 0;
            section.omitted += 1;
        }
    }
    if section.omitted > 0 {
        notices.push(Notice {
            code: "over_budget",
            space: String::new(),
            item: None,
            message: format!("{} of {} {name} notes do not fit in {budget} tokens and are not sent to the bot.", section.omitted, notes.len()),
        });
    }
    section
}

/// The text a bot receives: laws first, then legacy notes, then the todo.
pub fn render(effective: &Effective) -> String {
    let mut out = String::new();
    let label = |space: &str| {
        if effective.general.as_deref() == Some(space) {
            "General".to_string()
        } else if effective.roles.iter().any(|role| role == space) {
            format!("Role {space}")
        } else {
            space.to_string()
        }
    };
    let mut push_entries = |title: &str, entries: &[Entry]| {
        let included: Vec<&Entry> = entries.iter().filter(|entry| entry.included).collect();
        if included.is_empty() {
            return;
        }
        out.push_str(&format!("## {title}\n"));
        for entry in included {
            let head = if entry.title.is_empty() { String::new() } else { format!("{}: ", entry.title) };
            out.push_str(&format!("- [{}] {head}{}\n", label(&entry.owner), entry.text.trim()));
        }
        out.push('\n');
    };
    push_entries("Laws (must be followed)", &effective.laws);
    let mut push_notes = |title: &str, notes: &[LegacyNote]| {
        let included: Vec<&LegacyNote> = notes.iter().filter(|note| note.included).collect();
        if included.is_empty() {
            return;
        }
        out.push_str(&format!("## {title}\n"));
        for note in included {
            out.push_str(&format!("### {} [{}, note {}]\n{}\n\n", note.title, label(&note.space), note.note_id, note.text.trim()));
        }
    };
    push_notes("Legacy notes (not yet split into laws)", &effective.legacy);
    push_notes("Todo of the branch", &effective.todo);
    out.trim_end().to_string()
}

// ---------------------------------------------------------------------------------------------
// Writing

/// Why a write was refused.
#[derive(Debug)]
pub enum WriteError {
    Invalid { field: &'static str, message: String },
    NotFound,
    Refused(String),
    Store(Error),
}

impl From<Error> for WriteError {
    fn from(error: Error) -> Self {
        WriteError::Store(error)
    }
}

fn invalid<T>(field: &'static str, message: impl Into<String>) -> Result<T, WriteError> {
    Err(WriteError::Invalid { field, message: message.into() })
}

type Written<T> = Result<T, WriteError>;

fn clean(value: &str, field: &'static str, max: usize, required: bool) -> Written<String> {
    let value = value.trim();
    if value.is_empty() && required {
        return invalid(field, format!("{field} is required"));
    }
    if value.chars().count() > max {
        return invalid(field, format!("{field} is too long (max {max} characters)"));
    }
    if value.contains('\0') {
        return invalid(field, format!("{field} holds a forbidden character"));
    }
    Ok(value.to_string())
}

fn event(account: &str, space: &str, kind: EventKind, payload: Value, now: i64, actor: &str) -> NewEvent {
    NewEvent { account: account.to_string(), space: space.to_string(), kind, at: now, actor: actor.to_string(), payload }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// A prepared batch for one folder: creates the base when the folder has none.
struct Batch<'a> {
    account: &'a str,
    space: &'a str,
    base: String,
    events: Vec<NewEvent>,
    actor: &'a str,
    now: i64,
}

impl<'a> Batch<'a> {
    fn new(state: &State, account: &'a str, space: &'a str, actor: &'a str, now: i64) -> Self {
        let mut events = Vec::new();
        let base = match base_of(state, account, space) {
            Some(base) => base.id.clone(),
            None => {
                let id = new_id();
                let payload = json!({
                    "id": id, "name": BASE_NAME, "created_at": now,
                    "columns": columns().iter().map(|c| json!({"name": c.name, "kind": c.kind, "required": c.required})).collect::<Vec<_>>(),
                });
                events.push(event(account, space, EventKind::BaseCreated, payload, now, actor));
                id
            }
        };
        Batch { account, space, base, events, actor, now }
    }

    fn row_payload(&self, id: &str, values: &Map<String, Value>, item: &str) -> Value {
        json!({ "id": id, "values": values, "at": self.now, "author": self.actor, "source": "bots-ui", "origin": [APP, item] })
    }

    fn add(&mut self, item: &str, values: Map<String, Value>) -> String {
        let row = new_id();
        let payload = json!({ "base": self.base, "rows": [self.row_payload(&row, &values, item)] });
        self.events.push(event(self.account, self.space, EventKind::RowsAdded, payload, self.now, self.actor));
        row
    }

    fn replace(&mut self, old: &str, item: &str, values: Map<String, Value>, reason: &str) -> String {
        let row = new_id();
        let payload = json!({ "base": self.base, "row": old, "reason": reason, "new": self.row_payload(&row, &values, item) });
        self.events.push(event(self.account, self.space, EventKind::RowSuperseded, payload, self.now, self.actor));
        row
    }

    fn retire(&mut self, row: &str, reason: &str) {
        let payload = json!({ "base": self.base, "row": row, "reason": reason });
        self.events.push(event(self.account, self.space, EventKind::RowRetired, payload, self.now, self.actor));
    }

    fn commit(self, store: &mut Store) -> Written<()> {
        store.append_batch(self.events)?;
        Ok(())
    }
}

fn values(kind: &str, title: &str, text: &str, order: f64, source: Option<&str>) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("kind".into(), json!(kind));
    if !title.is_empty() {
        map.insert("title".into(), json!(title));
    }
    if !text.is_empty() {
        map.insert("text".into(), json!(text));
    }
    map.insert("order".into(), json!(order));
    if let Some(source) = source.filter(|source| !source.is_empty()) {
        map.insert("source".into(), json!(source));
    }
    map
}

/// What the owner of a folder enters for a new item.
#[derive(Clone, Debug, Default)]
pub struct NewItem {
    pub kind: Option<ItemKind>,
    pub title: String,
    pub text: String,
    pub source: Option<String>,
}

fn next_order(held: &Own) -> f64 {
    let top = held
        .items
        .iter()
        .map(|item| item.order)
        .chain(held.links.iter().map(|link| link.order))
        .filter(|order| *order < f64::MAX)
        .fold(0.0_f64, f64::max);
    top + 1.0
}

fn check_scope(space: &str, tree: &Tree) -> Written<()> {
    if tree.parents.contains_key(space) {
        Ok(())
    } else {
        Err(WriteError::NotFound)
    }
}

fn prepare_item(new: &NewItem) -> Written<(ItemKind, String, String, Option<String>)> {
    let Some(kind) = new.kind else { return invalid("kind", "kind must be `law`") };
    let title = clean(&new.title, "title", TITLE_MAX, false)?;
    let text = clean(&new.text, "text", TEXT_MAX, true)?;
    let source = match new.source.as_deref() {
        Some(source) => Some(clean(source, "source", 200, false)?).filter(|source| !source.is_empty()),
        None => None,
    };
    Ok((kind, title, text, source))
}

/// Add an item to a folder. Returns the item as written.
#[allow(clippy::too_many_arguments)]
pub fn create_item(
    store: &mut Store,
    state: &State,
    tree: &Tree,
    account: &str,
    space: &str,
    new: &NewItem,
    actor: &str,
    now: i64,
) -> Written<Item> {
    check_scope(space, tree)?;
    let (kind, title, text, source) = prepare_item(new)?;
    let held = own(state, account, space);
    if held.items.len() + held.links.len() >= ITEMS_MAX {
        return invalid("text", format!("a folder holds at most {ITEMS_MAX} items"));
    }
    let id = new_id();
    let order = next_order(&held);
    let mut batch = Batch::new(state, account, space, actor, now);
    let row = batch.add(&id, values(kind.as_str(), &title, &text, order, source.as_deref()));
    batch.commit(store)?;
    Ok(Item { id, row, space: space.to_string(), kind, title, text, order, source, created_at: now, changed_at: now, version: 1 })
}

/// Several items at once, all or nothing, skipping an identical active item. The import path
/// of the owner's validated triage: nothing is invented here, the caller supplies the items.
#[allow(clippy::too_many_arguments)]
pub fn import_items(
    store: &mut Store,
    state: &State,
    tree: &Tree,
    account: &str,
    space: &str,
    items: &[NewItem],
    actor: &str,
    now: i64,
) -> Written<(Vec<Item>, usize)> {
    check_scope(space, tree)?;
    if items.is_empty() || items.len() > IMPORT_MAX {
        return invalid("items", format!("send between 1 and {IMPORT_MAX} items"));
    }
    let held = own(state, account, space);
    let mut order = next_order(&held);
    let mut batch = Batch::new(state, account, space, actor, now);
    let mut created = Vec::new();
    let mut skipped = 0;
    let mut texts: BTreeSet<(ItemKind, String)> = held.items.iter().map(|item| (item.kind, item.text.clone())).collect();
    for new in items {
        let (kind, title, text, source) = prepare_item(new)?;
        if !texts.insert((kind, text.clone())) {
            skipped += 1;
            continue;
        }
        if held.items.len() + held.links.len() + created.len() >= ITEMS_MAX {
            return invalid("items", format!("a folder holds at most {ITEMS_MAX} items"));
        }
        let id = new_id();
        let row = batch.add(&id, values(kind.as_str(), &title, &text, order, source.as_deref()));
        created.push(Item { id, row, space: space.to_string(), kind, title, text, order, source, created_at: now, changed_at: now, version: 1 });
        order += 1.0;
    }
    if !created.is_empty() {
        batch.commit(store)?;
    }
    Ok((created, skipped))
}

/// Edit the title or the text of an item of the folder (a new version of the row).
#[allow(clippy::too_many_arguments)]
pub fn update_item(
    store: &mut Store,
    state: &State,
    account: &str,
    space: &str,
    id: &str,
    title: Option<&str>,
    text: Option<&str>,
    actor: &str,
    now: i64,
) -> Written<Item> {
    let Some(current) = find_item(state, account, space, id) else { return Err(WriteError::NotFound) };
    let title = match title {
        Some(title) => clean(title, "title", TITLE_MAX, false)?,
        None => current.title.clone(),
    };
    let text = match text {
        Some(text) => clean(text, "text", TEXT_MAX, true)?,
        None => current.text.clone(),
    };
    if title == current.title && text == current.text {
        return Ok(current);
    }
    let mut batch = Batch::new(state, account, space, actor, now);
    let row = batch.replace(&current.row, id, values(current.kind.as_str(), &title, &text, current.order, current.source.as_deref()), "edited");
    batch.commit(store)?;
    Ok(Item { row, title, text, changed_at: now, version: current.version + 1, ..current })
}

/// Retire an item of the folder. The history stays.
#[allow(clippy::too_many_arguments)]
pub fn retire_item(store: &mut Store, state: &State, account: &str, space: &str, id: &str, reason: &str, actor: &str, now: i64) -> Written<()> {
    let Some(current) = find_item(state, account, space, id) else { return Err(WriteError::NotFound) };
    let reason = clean(reason, "reason", REASON_MAX, false)?;
    let mut batch = Batch::new(state, account, space, actor, now);
    batch.retire(&current.row, if reason.is_empty() { "retired" } else { &reason });
    batch.commit(store)
}

/// Put the items of one kind in the given order; the others keep their place after them.
#[allow(clippy::too_many_arguments)]
pub fn reorder(store: &mut Store, state: &State, account: &str, space: &str, kind: ItemKind, ids: &[String], actor: &str, now: i64) -> Written<()> {
    let held = own(state, account, space);
    let mut mine: Vec<&Item> = held.items.iter().filter(|item| item.kind == kind).collect();
    if ids.iter().collect::<BTreeSet<_>>().len() != ids.len() || ids.iter().any(|id| !mine.iter().any(|item| &item.id == id)) {
        return invalid("order", "the list must hold distinct items of this folder and kind");
    }
    mine.sort_by(|a, b| {
        let rank = |item: &Item| ids.iter().position(|id| *id == item.id).unwrap_or(ids.len());
        rank(a).cmp(&rank(b)).then(a.order.partial_cmp(&b.order).unwrap_or(std::cmp::Ordering::Equal))
    });
    let mut batch = Batch::new(state, account, space, actor, now);
    let mut changed = false;
    for (position, item) in mine.iter().enumerate() {
        let order = position as f64 + 1.0;
        if (item.order - order).abs() > f64::EPSILON {
            batch.replace(&item.row, &item.id, values(item.kind.as_str(), &item.title, &item.text, order, item.source.as_deref()), "reordered");
            changed = true;
        }
    }
    if changed {
        batch.commit(store)?;
    }
    Ok(())
}

/// Link an item of another folder into this one.
#[allow(clippy::too_many_arguments)]
pub fn add_link(
    store: &mut Store,
    state: &State,
    tree: &Tree,
    account: &str,
    space: &str,
    target_space: &str,
    target_item: &str,
    actor: &str,
    now: i64,
) -> Written<Link> {
    check_scope(space, tree)?;
    check_scope(target_space, tree)?;
    if target_space == space {
        return invalid("target_space", "an item cannot be linked into its own folder");
    }
    if find_item(state, account, target_space, target_item).is_none() {
        return Err(WriteError::NotFound);
    }
    let held = own(state, account, space);
    if held.links.iter().any(|link| link.target_space == target_space && link.target_item == target_item) {
        return invalid("target_item", "this item is already linked here");
    }
    if held.items.len() + held.links.len() >= ITEMS_MAX {
        return invalid("target_item", format!("a folder holds at most {ITEMS_MAX} items"));
    }
    let id = new_id();
    let order = next_order(&held);
    let mut map = Map::new();
    map.insert("kind".into(), json!("link"));
    map.insert("ref_space".into(), json!(target_space));
    map.insert("ref_item".into(), json!(target_item));
    map.insert("order".into(), json!(order));
    let mut batch = Batch::new(state, account, space, actor, now);
    batch.add(&id, map);
    batch.commit(store)?;
    Ok(Link { id, space: space.to_string(), target_space: target_space.to_string(), target_item: target_item.to_string(), order, created_at: now })
}

/// Remove a link of the folder (the linked item itself is untouched).
pub fn remove_link(store: &mut Store, state: &State, account: &str, space: &str, id: &str, actor: &str, now: i64) -> Written<()> {
    let row = base_of(state, account, space)
        .into_iter()
        .flat_map(|base| base.active_rows())
        .find(|row| identity(row) == id && text_of(row, "kind") == "link")
        .map(|row| row.id.clone())
        .ok_or(WriteError::NotFound)?;
    let mut batch = Batch::new(state, account, space, actor, now);
    batch.retire(&row, "link removed");
    batch.commit(store)
}

/// Declare that an inherited law does not apply in this folder and below.
#[allow(clippy::too_many_arguments)]
pub fn add_exception(
    store: &mut Store,
    state: &State,
    tree: &Tree,
    account: &str,
    space: &str,
    target_space: &str,
    target_item: &str,
    reason: &str,
    actor: &str,
    now: i64,
) -> Written<Exception> {
    check_scope(space, tree)?;
    let reason = clean(reason, "reason", REASON_MAX, true)?;
    if reason.chars().count() < REASON_MIN {
        return invalid("reason", "give the reason this law does not apply here");
    }
    // The target must be listed in this folder's effective list above its own items.
    let above = effective(state, account, tree, space, Budget::default());
    let inherited = above
        .laws
        .iter()
        .any(|entry| entry.owner == target_space && entry.id == target_item && entry.shown_in != space);
    if !inherited {
        return Err(WriteError::NotFound);
    }
    let held = own(state, account, space);
    if held.exceptions.iter().any(|held| held.target_space == target_space && held.target_item == target_item) {
        return invalid("target_item", "this law already has an exception here");
    }
    let id = new_id();
    let mut map = Map::new();
    map.insert("kind".into(), json!("exception"));
    map.insert("ref_space".into(), json!(target_space));
    map.insert("ref_item".into(), json!(target_item));
    map.insert("text".into(), json!(reason));
    let mut batch = Batch::new(state, account, space, actor, now);
    batch.add(&id, map);
    batch.commit(store)?;
    Ok(Exception { id, space: space.to_string(), target_space: target_space.to_string(), target_item: target_item.to_string(), reason, created_at: now })
}

/// Take an exception back: the law applies again here.
pub fn remove_exception(store: &mut Store, state: &State, account: &str, space: &str, id: &str, actor: &str, now: i64) -> Written<()> {
    let row = base_of(state, account, space)
        .into_iter()
        .flat_map(|base| base.active_rows())
        .find(|row| identity(row) == id && text_of(row, "kind") == "exception")
        .map(|row| row.id.clone())
        .ok_or(WriteError::NotFound)?;
    let mut batch = Batch::new(state, account, space, actor, now);
    batch.retire(&row, "exception removed");
    batch.commit(store)
}

fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A pinned note of the chain, found by id.
pub fn legacy_note<'a>(state: &'a State, account: &str, tree: &Tree, space: &str, note_id: &str) -> Option<&'a crate::state::Note> {
    let (chain, _) = chain_of(tree, space);
    state.notes.values().find(|note| {
        note.account == account
            && note.id == note_id
            && chain.contains(&note.space)
            && note.pinned
            && matches!(note.status, NoteStatus::Active | NoteStatus::Confirmed)
            && legacy_kind(&note.tags).is_some()
    })
}

/// Source reference of an item lifted from a note.
pub fn source_of(note_id: &str, version: u32) -> String {
    format!("note:{note_id}@v{version}")
}

/// Promote a passage of a legacy note to a law of the folder, keeping the source.
/// The passage must be in the note: nothing is invented.
#[allow(clippy::too_many_arguments)]
pub fn promote(
    store: &mut Store,
    state: &State,
    tree: &Tree,
    account: &str,
    space: &str,
    note_id: &str,
    kind: ItemKind,
    passage: &str,
    title: &str,
    actor: &str,
    now: i64,
) -> Written<Item> {
    let Some(note) = legacy_note(state, account, tree, space, note_id) else { return Err(WriteError::NotFound) };
    let wanted = squash(passage);
    if wanted.is_empty() || !squash(&note.body).contains(&wanted) {
        return invalid("passage", "the passage is not in the note");
    }
    let new = NewItem { kind: Some(kind), title: title.to_string(), text: passage.trim().to_string(), source: Some(source_of(&note.id, note.version)) };
    create_item(store, state, tree, account, space, &new, actor, now)
}

/// Where a source reference points: note id, space and version, when the note still exists.
pub fn resolve_source(state: &State, account: &str, source: &str) -> Option<(String, String, u32)> {
    let rest = source.strip_prefix("note:")?;
    let (id, _) = rest.split_once("@v").unwrap_or((rest, ""));
    state
        .notes
        .values()
        .find(|note| note.account == account && note.id == id)
        .map(|note| (note.id.clone(), note.space.clone(), note.version))
}

/// Move every active `truth` row of the laws base to a `law` row, keeping text, title, order,
/// source and the history of the row. One `RowSuperseded` event per row: the journal stays
/// append-only and an older binary can still replay it. Idempotent: a database without active
/// truth rows gets no event. Called when a store is opened.
pub fn migrate_truths(store: &mut Store) -> Result<usize, Error> {
    let state = store.state()?;
    let now = crate::now();
    let actor = "laws-migration";
    let mut events = Vec::new();
    for base in state.bases.values() {
        if base.name != BASE_NAME || base.is_dropped() {
            continue;
        }
        for row in base.active_rows() {
            if row.status != RowStatus::Active || text_of(row, "kind") != "truth" {
                continue;
            }
            let mut new_values = row.values.clone();
            new_values.insert("kind".into(), json!("law"));
            let item = identity(row);
            let id = new_id();
            let payload = json!({
                "base": base.id,
                "row": row.id,
                "reason": "truth merged into law",
                "new": {
                    "id": id,
                    "values": new_values,
                    "at": now,
                    "author": actor,
                    "source": "laws-migration",
                    "origin": [APP, item],
                },
            });
            events.push(event(&base.account, &base.space, EventKind::RowSuperseded, payload, now, actor));
        }
    }
    let count = events.len();
    if !events.is_empty() {
        store.append_batch(events)?;
    }
    Ok(count)
}

/// Every own item of every folder of the account, for the "link an item" choice.
pub fn catalogue(state: &State, account: &str, tree: &Tree) -> Vec<Item> {
    let mut found = Vec::new();
    for space in tree.parents.keys() {
        found.extend(own(state, account, space).items);
    }
    found
}

#[cfg(test)]
mod tests;

// ---------------------------------------------------------------------------------------------
// Skills of a permanent role (docs/bots-roles.md)

/// Characters of the name of a skill, of its description and of its procedure.
pub const SKILL_NAME_MAX: usize = 60;
pub const SKILL_DESCRIPTION_MAX: usize = 160;
pub const SKILL_TEXT_MAX: usize = 4000;

/// A named short procedure of a role. Stored as a row of kind `skill` in the base of the role
/// folder: `title` is the name, `text` is the one-line description, a blank line, then the
/// procedure. Readers that do not know the kind ignore the row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Skill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub procedure: String,
}

/// The skills of a role folder, by order of creation.
pub fn skills_of(state: &State, account: &str, space: &str) -> Vec<Skill> {
    let Some(base) = base_of(state, account, space) else { return Vec::new() };
    let mut rows: Vec<&BaseRow> = base.active_rows().filter(|row| row.status == RowStatus::Active && text_of(row, "kind") == "skill").collect();
    rows.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
    rows.into_iter()
        .map(|row| {
            let text = text_of(row, "text");
            let (description, procedure) = match text.split_once("\n\n") {
                Some((first, rest)) => (first.to_string(), rest.to_string()),
                None => (text.clone(), String::new()),
            };
            Skill { id: identity(row), name: text_of(row, "title"), description: squash(&description), procedure }
        })
        .collect()
}

/// Adds a skill to a role folder. The name is unique in the folder (case-insensitive).
#[allow(clippy::too_many_arguments)]
pub fn create_skill(
    store: &mut Store,
    state: &State,
    tree: &Tree,
    account: &str,
    space: &str,
    name: &str,
    description: &str,
    procedure: &str,
    actor: &str,
    now: i64,
) -> Written<Skill> {
    check_scope(space, tree)?;
    let name = clean(name, "name", SKILL_NAME_MAX, true)?;
    let description = squash(&clean(description, "description", SKILL_DESCRIPTION_MAX, true)?);
    if procedure.chars().count() > SKILL_TEXT_MAX {
        return invalid("procedure", format!("a procedure is at most {SKILL_TEXT_MAX} characters"));
    }
    if skills_of(state, account, space).iter().any(|s| s.name.eq_ignore_ascii_case(&name)) {
        return Err(WriteError::Refused("a skill with this name already exists in the role".into()));
    }
    let id = new_id();
    let text = if procedure.trim().is_empty() { description.clone() } else { format!("{description}\n\n{}", procedure.trim()) };
    let mut batch = Batch::new(state, account, space, actor, now);
    batch.add(&id, values("skill", &name, &text, 0.0, None));
    batch.commit(store)?;
    Ok(Skill { id, name, description, procedure: procedure.trim().to_string() })
}
