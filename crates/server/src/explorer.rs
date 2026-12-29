// SPDX-License-Identifier: AGPL-3.0-only
//! The explorer: everything a folder holds (folders, notes, tables, dashboards, tasks,
//! files), as in a desktop file manager. Anything but a task can be renamed, moved to
//! another folder (with the warning of who will have access, and a way back), moved to the
//! trash and restored; no script, the address holds the view.

use std::collections::{HashMap, HashSet};

use arcula_core::store::KeyInfo;
use arcula_core::{Card, FileStatus, Note, NoteStatus, State};
use axum::extract::{Path, Query, State as AxumState};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::Deserialize;

use crate::i18n::{self, Language};
use crate::site::{csrf_ok, csrf_token, current_account, escape, memory_page, page_date, unavailable};
use crate::ui::{enc, icon, TreeData};
use crate::App;

mod objects;
use objects::{Kind, Refusal};

/// Items drawn on one screen.
const PAGE: usize = 60;
/// Longest title accepted from the rename field, in characters.
const TITLE_MAX: usize = 300;

#[derive(Deserialize, Default)]
pub(crate) struct View {
    /// Internal field: keeps the query parameter name `v`.
    #[serde(default, rename = "v")]
    mode: String,
    /// Internal field: keeps the query parameter name `tri`.
    #[serde(default, rename = "tri")]
    sorting: String,
    #[serde(default)]
    q: String,
    #[serde(default)]
    page: Option<usize>,
    /// Internal field: keeps the query parameter name `sel`.
    #[serde(default, rename = "sel")]
    picked: String,
    /// Internal field: keeps the query parameter name `fait`.
    #[serde(default, rename = "fait")]
    done: String,
    /// The note just moved to the trash; keeps the query parameter name `jete`.
    #[serde(default, rename = "jete")]
    trashed: String,
    /// Internal field: keeps the query parameter name `aller`.
    #[serde(default, rename = "aller")]
    move_to: String,
    /// Internal field: keeps the query parameter name `deplace`.
    #[serde(default, rename = "deplace")]
    moved: String,
    /// Internal field: keeps the query parameter name `vers`.
    #[serde(default, rename = "vers")]
    moved_to: String,
    /// Internal field: keeps the query parameter name `avant`.
    #[serde(default, rename = "avant")]
    previous: String,
}

impl View {
    /// A plain opening of the folder, with no list, sort, search, page or selection asked for.
    fn landing(&self) -> bool {
        self.mode.is_empty()
            && self.sorting.is_empty()
            && self.q.is_empty()
            && self.page.is_none()
            && self.picked.is_empty()
            && self.done.is_empty()
            && self.move_to.is_empty()
            && self.moved.is_empty()
            && self.moved_to.is_empty()
    }

    fn list(&self) -> bool {
        self.mode == "liste"
    }

    fn sort(&self) -> &str {
        match self.sorting.as_str() {
            "date" => "date",
            "type" => "type",
            "taille" => "taille",
            _ => "nom",
        }
    }
}

/// The address of a folder that keeps the way of looking at it.
fn address(space: &str, list: bool, sort: &str, extra: &[(&str, &str)]) -> String {
    let mut pairs = Vec::new();
    if list {
        pairs.push("v=liste".to_string());
    }
    if sort != "nom" {
        pairs.push(format!("tri={sort}"));
    }
    for (key, value) in extra {
        if !value.is_empty() {
            pairs.push(format!("{key}={}", enc(value)));
        }
    }
    let query = if pairs.is_empty() { String::new() } else { format!("?{}", pairs.join("&")) };
    format!("/app/explorer/{}{query}", enc(space))
}

struct Item {
    key: String,
    name: String,
    class: &'static str,
    kind: String,
    href: String,
    at: Option<i64>,
    weight: u64,
    size: String,
    visual: String,
}

fn drawing(name: &str) -> String {
    format!(r#"<span class="xp-visual xp-icon" aria-hidden="true">{}</span>"#, icon(name))
}

fn count_label(count: usize, language: Language) -> String {
    match count {
        0 => language.text(i18n::XP_NOTHING).to_string(),
        1 => language.format(i18n::XP_ITEM, &[("count", "1")]),
        n => language.format(i18n::XP_ITEMS, &[("count", &n.to_string())]),
    }
}

pub(crate) fn bytes_label(bytes: u64, language: Language) -> String {
    let (o, ko, mo, comma) = match language {
        Language::French => ("o", "ko", "Mo", ","),
        Language::English => ("B", "kB", "MB", "."),
    };
    if bytes < 1_000 {
        format!("{bytes} {o}")
    } else if bytes < 999_500 {
        format!("{} {ko}", (bytes + 500) / 1_000)
    } else {
        format!("{} {mo}", format!("{:.1}", bytes as f64 / 1e6).replace('.', comma))
    }
}

fn live_note(note: &Note) -> bool {
    matches!(note.status, NoteStatus::Active | NoteStatus::Confirmed)
}

/// Number of things directly inside each folder.
fn counts(state: &State, account: &str, tree: &TreeData, cards: &[Card]) -> HashMap<String, usize> {
    let mut found: HashMap<String, usize> = HashMap::new();
    let mut add = |space: &str| *found.entry(space.to_string()).or_default() += 1;
    for space in tree.all() {
        tree.children_of(&space).iter().for_each(|_| add(&space));
    }
    state.notes.values().filter(|n| n.account == account && live_note(n)).for_each(|n| add(&n.space));
    let dashboards = crate::dashboards::titles(state, account);
    dashboards.iter().for_each(|(_, space, ..)| add(space));
    let manifests: HashSet<&str> = dashboards.iter().map(|(id, ..)| id.as_str()).collect();
    state
        .files
        .values()
        .filter(|f| f.account == account && f.status == FileStatus::Active && !manifests.contains(f.id.as_str()))
        .for_each(|f| add(&f.space));
    state.live_bases(account).for_each(|b| add(&b.space));
    cards.iter().for_each(|c| add(&c.space));
    found
}

/// Everything directly inside one folder.
fn items(
    state: &State,
    account: &str,
    tree: &TreeData,
    cards: &[Card],
    space: &str,
    view: &View,
    language: Language,
) -> Vec<Item> {
    let mut found = Vec::new();
    let inside = counts(state, account, tree, cards);
    for child in tree.children_of(space) {
        let count = inside.get(child).copied().unwrap_or(0);
        found.push(Item {
            key: format!("d:{child}"),
            name: tree.label(child).to_string(),
            class: "folder",
            kind: language.text(i18n::XP_FOLDER).to_string(),
            href: address(child, view.list(), view.sort(), &[]),
            at: None,
            weight: count as u64,
            size: count_label(count, language),
            visual: folder_cover(state, account, child).unwrap_or_else(|| drawing("folder")),
        });
    }
    for note in state.notes_in(account, space).into_iter().filter(|n| live_note(n)) {
        let task = crate::stats::kind_of(note) == "todo";
        let excerpt = crate::site::note_excerpt(note);
        found.push(Item {
            key: format!("n:{}", note.id),
            name: crate::site::note_title(note),
            class: if task { "task" } else { "note" },
            kind: language.text(if task { i18n::XP_TASK } else { i18n::XP_NOTE }).to_string(),
            href: format!("/app/note/{}/{}", enc(space), enc(&note.id)),
            at: Some(note.updated_at),
            weight: note.body.len() as u64,
            size: bytes_label(note.body.len() as u64, language),
            visual: if excerpt.is_empty() {
                drawing("pen")
            } else {
                format!(r#"<span class="xp-visual xp-text" aria-hidden="true">{}<span>{}</span></span>"#, icon("pen"), escape(&excerpt))
            },
        });
    }
    let root = tree.ancestors(space).first().cloned().unwrap_or_else(|| space.to_string());
    for card in cards.iter().filter(|c| c.space == space) {
        found.push(Item {
            key: format!("c:{}", card.id),
            name: card.title.clone(),
            class: "task",
            kind: language.text(i18n::XP_TASK).to_string(),
            href: format!("/app/dashboard/{}/{}/carte/{}", enc(&root), crate::card_board::BOARD_ID, enc(&card.id)),
            at: Some(card.updated_at),
            weight: 0,
            size: language.text(crate::card_board::column_label(card.state)).to_string(),
            visual: drawing("tasks"),
        });
    }
    for base in state.live_bases(account).filter(|b| b.space == space) {
        let count = base.active_count();
        let rows = if count > 1 { i18n::TABLES_ROW_MANY } else { i18n::TABLES_ROW_ONE };
        found.push(Item {
            key: format!("t:{}", base.id),
            name: crate::words::label(&base.name),
            class: "table",
            kind: language.text(i18n::KIND_TABLE).to_string(),
            href: format!("/app/base/{}/{}", enc(space), enc(&base.id)),
            at: Some(base.row_log.iter().map(|row| row.created_at).max().unwrap_or(base.created_at)),
            weight: count as u64,
            size: language.format(rows, &[("count", &count.to_string())]),
            // The icon takes the place of the rows where the thumbnail is too small to read.
            visual: crate::home::table_visual(base)
                .replace("obj-visual", "xp-visual")
                .replacen(r#"aria-hidden="true">"#, &format!(r#"aria-hidden="true">{}"#, icon("table")), 1),
        });
    }
    let dashboards = crate::dashboards::titles(state, account);
    for (id, _, title, at) in dashboards.iter().filter(|(_, s, ..)| s == space) {
        found.push(Item {
            key: format!("b:{id}"),
            name: title.clone(),
            class: "dash",
            kind: language.text(i18n::XP_DASHBOARD).to_string(),
            href: format!("/app/dashboard/{}/{}", enc(space), enc(id)),
            at: Some(*at),
            weight: 0,
            size: "—".to_string(),
            visual: drawing("dash"),
        });
    }
    let files = state.files.values().filter(|f| {
        f.account == account
            && f.space == space
            && f.status == FileStatus::Active
            // A dashboard manifest already appears as its dashboard.
            && !dashboards.iter().any(|(id, ..)| *id == f.id)
    });
    for file in files {
        let extension = file.name.rsplit_once('.').map(|(_, e)| e.to_ascii_uppercase()).unwrap_or_default();
        let app_page = file.name.ends_with(".app.html");
        let report = !app_page && matches!(extension.as_str(), "HTML" | "HTM");
        let (class, kind) = match extension.as_str() {
            _ if app_page => ("page", language.text(i18n::XP_PAGE).to_string()),
            _ if report => ("report", language.text(i18n::XP_REPORT).to_string()),
            "STL" | "3MF" | "GLB" | "GLTF" | "OBJ" | "STEP" | "STP" => ("solid", "3D".to_string()),
            "PNG" | "JPG" | "JPEG" | "WEBP" | "GIF" | "HEIC" => ("image", language.text(i18n::KIND_IMAGE).to_string()),
            "" => ("file", language.text(i18n::KIND_FILE).to_string()),
            other => ("file", other.chars().take(5).collect()),
        };
        let visual = crate::derive::picture(file, &extension)
            .map(|img| img.replace("obj-visual", "xp-visual"))
            .unwrap_or_else(|| {
                // A page and a report have no thumbnail: their document is worth more
                // than the word "HTML" in an empty box.
                if matches!(class, "page" | "report") {
                    return drawing("page");
                }
                let short: String = extension.chars().take(5).collect();
                format!(r#"<span class="xp-visual xp-icon xp-ext" aria-hidden="true">{}</span>"#, escape(&short))
            });
        let href = if app_page {
            format!("/app/page/{}/{}", enc(space), enc(&file.id))
        } else {
            format!("/app/files/{}?fichier={}", enc(space), enc(&file.id))
        };
        found.push(Item {
            key: format!("f:{}", file.id),
            name: file.name.clone(),
            class,
            kind,
            href,
            at: Some(file.created_at),
            weight: file.size,
            size: bytes_label(file.size, language),
            visual,
        });
    }
    found
}

/// The picture of a folder that holds a project: the render of its cover, not the folder icon.
/// A visual file (3D render or image) comes before a PDF; names decide inside each rank.
fn folder_cover(state: &State, account: &str, space: &str) -> Option<String> {
    let extension = |name: &str| name.rsplit_once('.').map(|(_, e)| e.to_ascii_uppercase()).unwrap_or_default();
    let mut shown: Vec<(u8, String, String, String)> = state
        .files
        .values()
        .filter(|f| f.account == account && f.space == space && f.status == FileStatus::Active)
        .filter_map(|f| {
            let extension = extension(&f.name);
            let rank = if extension == "PDF" { 1 } else { 0 };
            crate::derive::picture(f, &extension).map(|visual| (rank, crate::dedup::fold(&f.name), f.id.clone(), visual))
        })
        .collect();
    shown.sort_by(|a, b| (a.0, &a.1, &a.2).cmp(&(b.0, &b.1, &b.2)));
    shown.into_iter().next().map(|(_, _, _, visual)| visual.replace("obj-visual", "xp-visual"))
}

/// Folders first, as in a file manager, then the order asked for.
fn order(items: &mut [Item], sort: &str) {
    items.sort_by_cached_key(|item| {
        let (rank, text) = match sort {
            "date" => (-item.at.unwrap_or(0), String::new()),
            "taille" => (-(item.weight.min(i64::MAX as u64) as i64), String::new()),
            "type" => (0, crate::dedup::fold(&item.kind)),
            _ => (0, String::new()),
        };
        (item.class != "folder", rank, text, crate::dedup::fold(&item.name), item.key.clone())
    });
}

/// The first vault, or an empty memory.
pub(crate) async fn root(AxumState(app): AxumState<App>, headers: HeaderMap) -> Response {
    let Some(account) = current_account(&app, &headers) else {
        return Redirect::to("/").into_response();
    };
    let first = {
        let Some(store) = app.memory(&account) else { return unavailable() };
        let Ok(state) = store.state() else { return unavailable() };
        TreeData::build(&state, &account).roots().first().cloned()
    };
    let language = Language::negotiate(&headers);
    match first {
        Some(space) => Redirect::to(&format!("/app/explorer/{}", enc(&space))).into_response(),
        None => {
            let title = language.text(i18n::EXPLORER);
            let body = format!("<h1>{title}</h1><div class=\"empty\">{}</div>", language.text(i18n::XP_EMPTY));
            memory_page(language, title, &body)
        }
    }
}

/// Opening a folder: its progress first when it follows a repository, else its files.
pub(crate) async fn folder(
    AxumState(app): AxumState<App>,
    headers: HeaderMap,
    Path(space): Path<String>,
    Query(view): Query<View>,
) -> Response {
    if view.landing() {
        if let Some(account) = current_account(&app, &headers) {
            if crate::progress::linked(&app, &account, &space) {
                return Redirect::to(&format!("/app/explorer/{}/suivi", enc(&space))).into_response();
            }
        }
    }
    listing(app, headers, space, view).await
}

/// The files of a folder, at the address that reaches them whatever the progress shows.
pub(crate) async fn files(
    AxumState(app): AxumState<App>,
    headers: HeaderMap,
    Path(space): Path<String>,
    Query(view): Query<View>,
) -> Response {
    listing(app, headers, space, view).await
}

async fn listing(app: App, headers: HeaderMap, space: String, view: View) -> Response {
    let Some(account) = current_account(&app, &headers) else {
        return Redirect::to("/").into_response();
    };
    let language = Language::negotiate(&headers);
    let Some(store) = app.memory(&account) else { return unavailable() };
    let Ok(state) = store.state() else { return unavailable() };
    let tree = TreeData::build(&state, &account);
    if !tree.all().contains(&space) {
        let title = language.text(i18n::SPACE_NOT_FOUND);
        let body = format!(
            "<h1>{title}</h1><p><a class=\"btn\" href=\"/app/explorer\">{}</a></p>",
            language.text(i18n::EXPLORER)
        );
        let mut response = memory_page(language, title, &body);
        *response.status_mut() = StatusCode::NOT_FOUND;
        return response;
    }
    let Ok(cards) = store.cards(&account, None, arcula_core::now()) else { return unavailable() };
    let now = arcula_core::now();
    // Who can read a folder: the owner, the connected applications, and the active keys
    // granted that folder. Read before the memory is released, like the rest.
    let (keys, grants) = {
        let meta = app.store.read();
        (
            meta.list_keys(&account).unwrap_or_default(),
            meta.oauth_grants(&account).unwrap_or_default(),
        )
    };
    let mut all = items(&state, &account, &tree, &cards, &space, &view, language);
    // The title written inside a manifest is read once the memory is released: reading it
    // takes the same lock.
    drop(store);
    let auth = arcula_core::KeyAuth::local(&account);
    for item in all.iter_mut().filter(|item| item.class == "dash") {
        if let Some(id) = item.key.strip_prefix("b:") {
            if let Ok(found) = crate::dashboards::web_snapshot(&app, &auth, id, now) {
                item.name = found.title;
            }
        }
    }
    order(&mut all, view.sort());
    let (map, progress) = (crate::codemap::offered(&app, &account), crate::progress::offered(&app));
    let switch = (map || progress).then(|| {
        let folder = format!("/app/explorer/{}", enc(&space));
        crate::codemap::switch(language, &folder, crate::codemap::Tab::Files, map, progress)
    });
    let note = view.picked.strip_prefix("n:").and_then(|id| state.note(&account, &space, id)).filter(|note| live_note(note));
    // What else can be chosen: a file, a table or a dashboard of this folder.
    let object = objects::parse(&view.picked)
        .filter(|(kind, _)| *kind != Kind::Folder)
        .filter(|_| all.iter().any(|item| item.key == view.picked));
    let chosen = note.map(|note| (note.id.clone(), false)).or_else(|| object.map(|_| (view.picked.clone(), true)));
    let renamed_from = (view.done == "renomme").then(|| match note {
        Some(note) => note.history.last().map(|version| version.title.clone()),
        None => (!view.previous.is_empty()).then(|| view.previous.clone()),
    }).flatten();
    let edit = chosen.map(|(id, object)| Edit {
        id,
        object,
        csrf: csrf_token(&headers),
        before: renamed_from,
        restored: view.done == "annule",
        back_from_trash: view.done == "restaure",
        back_from_move: view.done == "revenu",
        moved_back_to: (view.done == "revenu").then(|| tree.label(&view.moved_to).to_string()),
        trash: trash_address(&space, &view),
        back: {
            let number = view.page.map(|number| number.to_string()).unwrap_or_default();
            address(&space, view.list(), view.sort(), &[("q", &view.q), ("page", &number), ("sel", &view.picked)])
        },
        action: rename_action(&space, &view),
    });
    // The store is taken again: reading the thrown away dashboards reads their files.
    let gone = objects::thrown(&app, &account, &state, &space);
    let notes_gone = trashed(&state, &account, &space);
    let thrown_note = notes_gone.iter().any(|note| note.id == view.trashed);
    let thrown_object = gone.iter().any(|item| item.key() == view.trashed);
    let bin = Bin {
        count: notes_gone.len() + gone.len(),
        undo: (view.done == "jete" && (thrown_note || thrown_object)).then(|| (view.trashed.clone(), csrf_token(&headers), thrown_object)),
    };
    let here_key = format!("d:{space}");
    let folder = tree.ancestors(&space).last().cloned().map(|parent| Folder {
        key: here_key,
        here: space.clone(),
        label: tree.label(&space).to_string(),
        destinations: destinations(&tree, &space)
            .into_iter()
            .filter(|(id, _)| *id != parent && !tree.ancestors(id).contains(&space))
            .collect(),
        parent,
        csrf: csrf_token(&headers),
    });
    let destinations = destinations(&tree, &space);
    let mut error = None;
    let confirm = match (&edit, view.move_to.is_empty()) {
        (Some(edit), false) => {
            if view.move_to == space {
                error = Some(language.text(i18n::XP_MOVE_SAME).to_string());
                None
            } else if let Some((target, label)) = destinations.iter().find(|(id, _)| id == &view.move_to) {
                let before = audience(&keys, &grants, language, &space, now);
                let after = audience(&keys, &grants, language, target, now);
                Some(MoveConfirm::new(edit, target, label, &before, &after, language))
            } else {
                error = Some(language.text(i18n::XP_MOVE_GONE).to_string());
                None
            }
        }
        _ => None,
    };
    let just_moved = (view.done == "deplace"
        && !view.moved.is_empty()
        && destinations.iter().any(|(id, _)| id == &view.moved_to))
    .then(|| (view.moved.clone(), view.moved_to.clone()));
    let moving = MoveView { csrf: csrf_token(&headers), destinations, error, confirm, just_moved };
    let body = render(&tree, &space, &view, all, switch.as_deref().unwrap_or(""), edit.as_ref(), folder.as_ref(), &bin, &moving, language);
    memory_page(language, tree.label(&space), &body)
}

/// The folder being looked at, when it sits inside another one.
struct Folder {
    key: String,
    /// The folder itself, where a cancelled rename goes back to.
    here: String,
    label: String,
    parent: String,
    destinations: Vec<(String, String)>,
    csrf: String,
}

/// The chosen item, when it can be renamed: the id of a note, else the key of the item.
struct Edit {
    id: String,
    /// Not a note.
    object: bool,
    csrf: String,
    /// The title before the rename just made.
    before: Option<String>,
    /// The rename was just undone.
    restored: bool,
    /// The note just came back from the trash.
    back_from_trash: bool,
    /// The note just came back from another folder.
    back_from_move: bool,
    /// Where the note came back, when it just did.
    moved_back_to: Option<String>,
    /// Where the trash form posts.
    trash: String,
    /// The panel of the note, to leave the field without renaming.
    back: String,
    /// Where the rename forms post, with the way the folder is looked at.
    action: String,
}

/// What the folder shows of a move: the destinations, a refusal, or the
/// confirmation that says who will be able to read the note after.
struct MoveView {
    csrf: String,
    destinations: Vec<(String, String)>,
    error: Option<String>,
    confirm: Option<MoveConfirm>,
    /// The note just moved, and where it went, to offer the way back.
    just_moved: Option<(String, String)>,
}

struct MoveConfirm {
    id: String,
    target: String,
    csrf: String,
    status: String,
    before: String,
    after: String,
    action_label: String,
    back: String,
}

impl MoveConfirm {
    fn new(edit: &Edit, target: &str, _label: &str, before: &[String], after: &[String], language: Language) -> Self {
        let added = after.iter().any(|reader| !before.contains(reader));
        let removed = before.iter().any(|reader| !after.contains(reader));
        let [more, fewer, other, same, plain] = if edit.object {
            [i18n::XP_ITEM_MORE, i18n::XP_ITEM_FEWER, i18n::XP_ITEM_OTHER, i18n::XP_ITEM_SAME, i18n::XP_ITEM_MOVE]
        } else {
            [i18n::XP_MOVE_MORE, i18n::XP_MOVE_FEWER, i18n::XP_MOVE_OTHER_READERS, i18n::XP_MOVE_SAME_READERS, i18n::XP_MOVE_CONFIRM]
        };
        let status = if added && !removed {
            more
        } else if removed && !added {
            fewer
        } else if added || removed {
            other
        } else {
            same
        };
        let action = if added { i18n::XP_MOVE_SHARE } else { plain };
        let and = language.text(i18n::XP_AND);
        Self {
            id: edit.id.clone(),
            target: target.to_string(),
            csrf: edit.csrf.clone(),
            status: language.text(status).to_string(),
            before: readers_list(before, and),
            after: readers_list(after, and),
            action_label: language.text(action).to_string(),
            back: edit.back.clone(),
        }
    }
}

/// A list of readers in words: "you", "you and desktop", "you, desktop and key-folder".
fn readers_list(readers: &[String], and: &str) -> String {
    match readers {
        [] => String::new(),
        [one] => one.clone(),
        [first, second] => format!("{first} {and} {second}"),
        [head @ .., last] => format!("{} {and} {last}", head.join(", ")),
    }
}

/// The other folders of the tree, in label order, with their visible names.
fn destinations(tree: &TreeData, space: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = tree
        .all()
        .into_iter()
        .filter(|other| other != space)
        .map(|other| {
            let label = tree.label(&other).to_string();
            (other, label)
        })
        .collect();
    found.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then_with(|| a.0.cmp(&b.0)));
    found
}

fn push_reader(readers: &mut Vec<String>, name: &str) {
    let name = name.trim();
    if !name.is_empty() && !readers.iter().any(|reader| reader == name) {
        readers.push(name.to_string());
    }
}

/// Who can read a folder: the owner, the active keys granted it (read or
/// write, never deposit only or health), and the connected applications
/// whose grant carries read or write. The same shape as the rights checks.
fn audience(
    keys: &[KeyInfo],
    grants: &[(String, String, String, i64, Option<i64>)],
    language: Language,
    space: &str,
    now: i64,
) -> Vec<String> {
    let mut readers = vec![language.text(i18n::XP_YOU).to_string()];
    for key in keys {
        if key.revoked_at.is_some() || key.expires_at.is_some_and(|end| end <= now) || key.scope == "health" {
            continue;
        }
        let can_read = match key.spaces.as_deref().map(str::trim).filter(|list| !list.is_empty()) {
            None => true,
            Some(list) => list
                .split(',')
                .filter_map(arcula_core::store::SpaceGrant::parse)
                .any(|grant| grant.name == space && (grant.write || !grant.deposit)),
        };
        if can_read {
            push_reader(&mut readers, &key.name);
        }
    }
    for (_, name, scopes, _, _) in grants {
        let readable = scopes.split_whitespace().any(|scope| scope == "read" || scope == "write");
        if readable {
            push_reader(&mut readers, name);
        }
    }
    readers
}

/// The address of the move action: the folder's, with its list, sort, search and page.
fn move_action(space: &str, view: &View) -> String {
    rename_action(space, view).replacen("/renommer", "/deplacer", 1)
}

/// The form that moves a note back to the folder it just left.
fn move_back_form(action: &str, csrf: &str, id: &str, target: &str, place: &str, language: Language) -> String {
    format!(
        r#"<form method="post" action="{}"><input type="hidden" name="csrf" value="{}"><input type="hidden" name="id" value="{}"><input type="hidden" name="vers" value="{}"><input type="hidden" name="retour" value="1"><button class="secondary small" type="submit">{}</button></form>"#,
        escape(action),
        escape(csrf),
        escape(id),
        escape(target),
        language.format(i18n::XP_MOVE_BACK, &[("place", place)]),
    )
}

/// The address the rename forms post to: the folder's, with its list, sort, search and page.
fn rename_action(space: &str, view: &View) -> String {
    let number = view.page.map(|number| number.to_string()).unwrap_or_default();
    let folder = address(space, view.list(), view.sort(), &[("q", &view.q), ("page", &number)]);
    match folder.split_once('?') {
        Some((path, query)) => format!("{path}/renommer?{query}"),
        None => format!("{folder}/renommer"),
    }
}

/// One rename form: the chosen note, then what the form shows.
fn rename_form(edit: &Edit, title: &str, inner: String) -> String {
    format!(
        "<form method=\"post\" action=\"{}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><input type=\"hidden\" name=\"id\" value=\"{}\">{title}{inner}</form>",
        escape(&edit.action),
        escape(&edit.csrf),
        escape(&edit.id),
    )
}

/// Just after a rename: says so and offers the way back. Drawn at the top of the panel, so it
/// is seen without scrolling.
fn done_block(edit: &Edit, language: Language) -> String {
    if let Some(place) = &edit.moved_back_to {
        let said = if edit.object { i18n::XP_ITEM_MOVED_BACK } else { i18n::XP_MOVED_BACK };
        return format!(r#"<div class="xp-done" role="status"><span>{}</span></div>"#, language.format(said, &[("place", place)]));
    }
    if edit.back_from_trash {
        let said = if edit.object { i18n::XP_ITEM_RESTORED } else { i18n::XP_NOTE_RESTORED };
        return format!("<div class=\"xp-done\" role=\"status\"><span>{}</span></div>", language.text(said));
    }
    if edit.restored {
        return format!("<div class=\"xp-done\" role=\"status\"><span>{}</span></div>", language.text(i18n::XP_RESTORED));
    }
    let Some(before) = &edit.before else { return String::new() };
    let hidden = format!("<input type=\"hidden\" name=\"titre\" value=\"{}\"><input type=\"hidden\" name=\"annule\" value=\"1\">", escape(before));
    format!(
        "<div class=\"xp-done\" role=\"status\"><span>{}</span>{}</div>",
        language.text(if edit.object { i18n::XP_ITEM_RENAMED } else { i18n::XP_RENAMED }),
        rename_form(edit, &hidden, format!("<button class=\"secondary small\" type=\"submit\">{}</button>", language.text(i18n::XP_UNDO))),
    )
}

/// The rename field of a note.
fn rename_block(edit: &Edit, name: &str, language: Language) -> String {
    let field = format!(
        "<label for=\"xp-title\">{}</label><input id=\"xp-title\" type=\"text\" name=\"titre\" maxlength=\"{TITLE_MAX}\" required value=\"{}\">",
        language.text(i18n::XP_NEW_NAME),
        escape(name)
    );
    format!(
        "<details class=\"xp-rename\"><summary>{}</summary>{}</details>",
        language.text(i18n::XP_RENAME),
        rename_form(
            edit,
            &field,
            format!(
                "<button type=\"submit\">{}</button><a class=\"xp-cancel\" href=\"{}\">{}</a>",
                language.text(i18n::XP_SAVE),
                escape(&edit.back),
                language.text(i18n::XP_CANCEL),
            ),
        ),
    )
}

/// The move menu of a note: choose a folder, then read who can read it
/// after and confirm. A refused destination says why and offers the choice again.
fn move_block(edit: &Edit, name: &str, space: &str, view: &View, moving: &MoveView, language: Language) -> String {
    if let Some(confirm) = &moving.confirm {
        if confirm.id == edit.id {
            let now = language.format(i18n::XP_MOVE_NOW, &[("readers", &escape(&confirm.before))]);
            let after = language.format(i18n::XP_MOVE_AFTER, &[("readers", &escape(&confirm.after))]);
            return format!(
                r#"<div class="xp-move-confirm" role="region" aria-label="{title}"><p class="xp-move-title"><strong>{title}</strong></p><p class="xp-move-status"><strong>{status}</strong></p><p>{now}</p><p>{after}</p><p class="hint">{keep}</p><form method="post" action="{action}"><input type="hidden" name="csrf" value="{csrf}"><input type="hidden" name="id" value="{id}"><input type="hidden" name="vers" value="{target}"><button type="submit">{button}</button></form><a class="xp-cancel" href="{back}">{cancel}</a></div>"#,
                title = escape(&language.format(i18n::XP_MOVE_TITLE, &[("name", name)])),
                status = escape(&confirm.status),
                now = now,
                after = after,
                keep = language.text(i18n::XP_MOVE_KEEP),
                action = escape(&move_action(space, view)),
                csrf = escape(&confirm.csrf),
                id = escape(&confirm.id),
                target = escape(&confirm.target),
                button = escape(&confirm.action_label),
                back = escape(&confirm.back),
                cancel = language.text(i18n::XP_CANCEL),
            );
        }
    }
    let error = moving.error.as_ref().map(|why| format!(r#"<p class="xp-move-error" role="alert">{}</p>"#, escape(why))).unwrap_or_default();
    let body = if moving.destinations.is_empty() {
        format!("<p>{}</p>", language.text(i18n::XP_MOVE_NONE))
    } else {
        let options: String = moving.destinations.iter().map(|(id, label)| format!(r#"<option value="{}">{}</option>"#, escape(id), escape(label))).collect();
        let folder = address(space, view.list(), view.sort(), &[]);
        let number = view.page.map(|number| number.to_string()).unwrap_or_default();
        let selected = if edit.object { edit.id.clone() } else { format!("n:{}", edit.id) };
        let mut hidden = format!(r#"<input type="hidden" name="sel" value="{}">"#, escape(&selected));
        if view.list() {
            hidden.push_str(r#"<input type="hidden" name="v" value="liste">"#);
        }
        if view.sort() != "nom" {
            hidden.push_str(&format!(r#"<input type="hidden" name="tri" value="{}">"#, escape(view.sort())));
        }
        if !view.q.trim().is_empty() {
            hidden.push_str(&format!(r#"<input type="hidden" name="q" value="{}">"#, escape(view.q.trim())));
        }
        if !number.is_empty() {
            hidden.push_str(&format!(r#"<input type="hidden" name="page" value="{}">"#, escape(&number)));
        }
        format!(
            r#"<form method="get" action="{folder}">{hidden}<label>{to}<select name="aller">{options}</select></label><button type="submit">{next}</button></form>"#,
            folder = escape(&folder),
            hidden = hidden,
            to = language.text(i18n::XP_MOVE_TO),
            options = options,
            next = language.text(i18n::XP_MOVE_NEXT),
        )
    };
    let open = if error.is_empty() { "" } else { " open" };
    format!(
        r#"<details class="xp-move"{open}><summary>{label}</summary><p class="xp-move-title"><strong>{title}</strong></p>{error}{body}</details>"#,
        label = escape(language.text(i18n::XP_MOVE)),
        title = escape(&language.format(i18n::XP_MOVE_TITLE, &[("name", name)])),
        error = error,
        body = body,
    )
}

#[derive(Deserialize)]
pub(crate) struct Rename {
    #[serde(default)]
    csrf: String,
    id: String,
    #[serde(default, rename = "titre")]
    title: String,
    /// Set by the way back, so the page says the old name is back; keeps the field name `annule`.
    #[serde(default, rename = "annule")]
    reverted: String,
}

/// Gives a note another title: a new version of the same note, so its identifier, its text and
/// its links stay. An empty title goes back to the one drawn from the text.
pub(crate) async fn rename(
    AxumState(app): AxumState<App>,
    headers: HeaderMap,
    Path(space): Path<String>,
    Query(view): Query<View>,
    Form(asked): Form<Rename>,
) -> Response {
    let language = Language::negotiate(&headers);
    let refused = |status: StatusCode, why: &str| {
        let title = language.text(i18n::XP_NOT_RENAMED);
        let body = format!(
            "<h1>{title}</h1><p>{}</p><p><a class=\"btn\" href=\"/app/explorer/{}\">{}</a></p>",
            escape(why),
            enc(&space),
            language.text(i18n::EXPLORER)
        );
        let mut response = memory_page(language, title, &body);
        *response.status_mut() = status;
        response
    };
    if !csrf_ok(&headers, &asked.csrf) {
        return refused(StatusCode::FORBIDDEN, language.text(i18n::XP_STALE));
    }
    let Some(account) = current_account(&app, &headers) else {
        return Redirect::to("/").into_response();
    };
    let title = asked.title.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((kind, id)) = objects::parse(&asked.id) {
        let number = view.page.map(|number| number.to_string()).unwrap_or_default();
        let done = if asked.reverted.is_empty() { "renomme" } else { "annule" };
        let before = match objects::rename(&app, &account, &space, kind, id, &title) {
            Ok(before) => before,
            Err(why) => return nothing_done(language, &space, &why),
        };
        let extra = |picked: &str| match &before {
            Some(old) => address(&space, view.list(), view.sort(), &[("q", &view.q), ("page", &number), ("sel", picked), ("fait", done), ("avant", old)]),
            None => address(&space, view.list(), view.sort(), &[("q", &view.q), ("page", &number), ("sel", picked)]),
        };
        // A folder is renamed from inside it, and one stays there.
        let back = if kind == Kind::Folder {
            match &before {
                Some(old) => address(id, view.list(), view.sort(), &[("fait", done), ("avant", old)]),
                None => address(id, view.list(), view.sort(), &[]),
            }
        } else {
            extra(&asked.id)
        };
        return Redirect::to(&back).into_response();
    }
    let Some(mut store) = app.memory(&account) else { return unavailable() };
    let Ok(state) = store.state() else { return unavailable() };
    let Some(note) = state.note(&account, &space, &asked.id).filter(|note| live_note(note)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // A title the note already had is taken back whatever its length.
    if title.chars().count() > TITLE_MAX && !note.history.iter().any(|version| version.title == asked.title) {
        return refused(StatusCode::BAD_REQUEST, language.text(i18n::XP_TITLE_LONG));
    }
    let number = view.page.map(|number| number.to_string()).unwrap_or_default();
    let chosen = format!("n:{}", note.id);
    let back = address(&space, view.list(), view.sort(), &[("q", &view.q), ("page", &number), ("sel", &chosen)]);
    if title == note.title || (!title.is_empty() && title == crate::site::note_title(note)) {
        return Redirect::to(&back).into_response();
    }
    let auth = arcula_core::KeyAuth::local(&account);
    if crate::compat::guard_text(&app, &state, &auth, &[space.as_str()], &title, false).is_err() {
        return refused(StatusCode::BAD_REQUEST, language.text(i18n::XP_TITLE_GUARDED));
    }
    let payload = arcula_core::NotePayload {
        note_id: Some(note.id.clone()),
        title,
        body: note.body.clone(),
        tags: note.tags.clone(),
        links: note.links.clone(),
        source: note.source.clone(),
        pinned: note.pinned,
        replaces: note.replaces.clone(),
    };
    let written = store.update_note_checked(
        &account,
        &space,
        &asked.id,
        "web",
        arcula_core::now(),
        arcula_core::EventKind::NoteUpdated,
        &payload,
        true,
    );
    match written {
        Ok(_) => {
            let done = if asked.reverted.is_empty() { "renomme" } else { "annule" };
            Redirect::to(&format!("{back}&fait={done}")).into_response()
        }
        Err(_) => unavailable(),
    }
}

/// What the folder shows of its trash.
struct Bin {
    count: usize,
    /// What was just moved there, the page token, and whether it is not a note.
    undo: Option<(String, String, bool)>,
}

/// The notes of a folder that are in the trash and can come back, latest first.
fn trashed<'a>(state: &'a State, account: &str, space: &str) -> Vec<&'a Note> {
    let replaced = |id: &str, but: &str| {
        state.notes.values().any(|n| {
            n.account == account && n.id != but && n.replaces.as_deref() == Some(id) && n.status != NoteStatus::Retracted
        })
    };
    let mut found: Vec<&Note> = state
        .notes
        .values()
        .filter(|n| n.account == account && n.space == space && n.status == NoteStatus::Retracted)
        .filter(|n| !replaced(&n.id, &n.id) && !n.replaces.as_deref().is_some_and(|previous| replaced(previous, &n.id)))
        .collect();
    found.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.id.cmp(&b.id)));
    found
}

/// One button that moves a note to the trash or brings it back.
fn trash_form(action: &str, csrf: &str, id: &str, what: &str, class: &str, label: &str) -> String {
    format!(
        "<form method=\"post\" action=\"{}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><input type=\"hidden\" name=\"id\" value=\"{}\"><input type=\"hidden\" name=\"geste\" value=\"{what}\"><button class=\"{class}\" type=\"submit\">{label}</button></form>",
        escape(action),
        escape(csrf),
        escape(id),
    )
}

/// The trash address of a folder, with its list, sort, search and page.
fn trash_address(space: &str, view: &View) -> String {
    rename_action(space, view).replacen("/renommer", "/corbeille", 1)
}

/// The trash of a folder.
pub(crate) async fn trash(
    AxumState(app): AxumState<App>,
    headers: HeaderMap,
    Path(space): Path<String>,
    Query(view): Query<View>,
) -> Response {
    let Some(account) = current_account(&app, &headers) else {
        return Redirect::to("/").into_response();
    };
    let language = Language::negotiate(&headers);
    let Some(store) = app.memory(&account) else { return unavailable() };
    let Ok(state) = store.state() else { return unavailable() };
    let tree = TreeData::build(&state, &account);
    if !tree.all().contains(&space) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let csrf = csrf_token(&headers);
    let action = trash_address(&space, &view);
    let mut rows: String = trashed(&state, &account, &space)
        .iter()
        .map(|note| {
            format!(
                "<li><div><strong>{}</strong><span>{}</span></div>{}</li>",
                escape(&crate::site::note_title(note)),
                escape(&page_date(note.updated_at, language)),
                trash_form(&action, &csrf, &note.id, "restaurer", "secondary small", language.text(i18n::XP_RESTORE)),
            )
        })
        .collect();
    for item in objects::thrown(&app, &account, &state, &space) {
        let kind = match item.kind {
            Kind::File => i18n::KIND_FILE,
            Kind::Table => i18n::KIND_TABLE,
            Kind::Dashboard => i18n::XP_DASHBOARD,
            Kind::Folder => i18n::XP_FOLDER,
        };
        rows.push_str(&format!(
            "<li><div><strong>{}</strong><span>{}</span></div>{}</li>",
            escape(&item.name),
            language.text(kind),
            trash_form(&action, &csrf, &item.key(), "restaurer", "secondary small", language.text(i18n::XP_RESTORE)),
        ));
    }
    let list = if rows.is_empty() {
        format!("<div class=\"empty\">{}</div>", language.text(i18n::XP_TRASH_EMPTY))
    } else {
        format!("<p class=\"xp-bin-help\">{}</p><ul class=\"xp-bin\">{rows}</ul>", language.text(i18n::XP_TRASH_HELP))
    };
    let folder = address(&space, view.list(), view.sort(), &[("q", &view.q)]);
    let body = format!(
        "<style>{CSS}</style><p class=\"crumbs\"><a href=\"{}\">‹ {}</a></p><h1>{}</h1>{list}",
        escape(&folder),
        escape(tree.label(&space)),
        language.text(i18n::XP_TRASH),
    );
    memory_page(language, language.text(i18n::XP_TRASH), &body)
}

#[derive(Deserialize)]
pub(crate) struct Move {
    #[serde(default)]
    csrf: String,
    id: String,
    #[serde(default, rename = "geste")]
    action: String,
}

/// Moves a note to the trash or restores it, with the same checks as the assistants' tools.
pub(crate) async fn move_note(
    AxumState(app): AxumState<App>,
    headers: HeaderMap,
    Path(space): Path<String>,
    Query(view): Query<View>,
    Form(asked): Form<Move>,
) -> Response {
    let language = Language::negotiate(&headers);
    let refused = |status: StatusCode, why: &str| {
        let title = language.text(i18n::XP_NOT_MOVED);
        let body = format!(
            "<h1>{title}</h1><p>{}</p><p><a class=\"btn\" href=\"/app/explorer/{}\">{}</a></p>",
            escape(why),
            enc(&space),
            language.text(i18n::EXPLORER)
        );
        let mut response = memory_page(language, title, &body);
        *response.status_mut() = status;
        response
    };
    if !csrf_ok(&headers, &asked.csrf) {
        return refused(StatusCode::FORBIDDEN, language.text(i18n::XP_STALE));
    }
    let Some(account) = current_account(&app, &headers) else {
        return Redirect::to("/").into_response();
    };
    let tool = match asked.action.as_str() {
        "jeter" => "retire",
        "restaurer" => "restore",
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    if let Some((kind, id)) = objects::parse(&asked.id) {
        let number = view.page.map(|number| number.to_string()).unwrap_or_default();
        let done = if tool == "retire" {
            objects::trash(&app, &account, &space, kind, id)
        } else {
            objects::restore(&app, &account, &space, kind, id)
        };
        if let Err(why) = done {
            return nothing_done(language, &space, &why);
        }
        let back = if tool == "retire" {
            address(&space, view.list(), view.sort(), &[("q", &view.q), ("page", &number), ("fait", "jete"), ("jete", &asked.id)])
        } else if kind == Kind::Folder {
            address(id, view.list(), view.sort(), &[("fait", "restaure")])
        } else {
            address(&space, view.list(), view.sort(), &[("q", &view.q), ("page", &number), ("sel", &asked.id), ("fait", "restaure")])
        };
        return Redirect::to(&back).into_response();
    }
    {
        // The memory is released before the tool takes it.
        let Some(store) = app.memory(&account) else { return unavailable() };
        let Ok(state) = store.state() else { return unavailable() };
        if state.note(&account, &space, &asked.id).is_none() {
            return StatusCode::NOT_FOUND.into_response();
        }
    }
    let auth = arcula_core::KeyAuth::local(&account);
    if let Err(why) = crate::mcp::run_tool(&app, &auth, tool, serde_json::json!({ "id": asked.id })) {
        return refused(StatusCode::CONFLICT, &why);
    }
    let number = view.page.map(|number| number.to_string()).unwrap_or_default();
    let chosen = format!("n:{}", asked.id);
    let back = if tool == "retire" {
        address(&space, view.list(), view.sort(), &[("q", &view.q), ("page", &number), ("fait", "jete"), ("jete", &asked.id)])
    } else {
        address(&space, view.list(), view.sort(), &[("q", &view.q), ("page", &number), ("sel", &chosen), ("fait", "restaure")])
    };
    Redirect::to(&back).into_response()
}

#[derive(Deserialize)]
pub(crate) struct MoveFolder {
    #[serde(default)]
    csrf: String,
    id: String,
    #[serde(default, rename = "vers")]
    moved_to: String,
    /// Set by the way back offered after a move; keeps the field name `retour`.
    #[serde(default, rename = "retour")]
    back: String,
}

/// Moves one note to another folder, after the warning of who will read it
/// there; the note keeps its id, its text and its links.
pub(crate) async fn move_folder(
    AxumState(app): AxumState<App>,
    headers: HeaderMap,
    Path(space): Path<String>,
    Query(view): Query<View>,
    Form(asked): Form<MoveFolder>,
) -> Response {
    let language = Language::negotiate(&headers);
    let refused = |status: StatusCode, why: &str| {
        let title = language.text(i18n::XP_NOT_MOVED_AWAY);
        let body = format!(
            "<h1>{title}</h1><p>{}</p><p><a class=\"btn\" href=\"/app/explorer/{}\">{}</a></p>",
            escape(why),
            enc(&space),
            language.text(i18n::EXPLORER)
        );
        let mut response = memory_page(language, title, &body);
        *response.status_mut() = status;
        response
    };
    if !csrf_ok(&headers, &asked.csrf) {
        return refused(StatusCode::FORBIDDEN, language.text(i18n::XP_STALE));
    }
    let Some(account) = current_account(&app, &headers) else {
        return Redirect::to("/").into_response();
    };
    let Some(store) = app.memory(&account) else { return unavailable() };
    let Ok(state) = store.state() else { return unavailable() };
    let tree = TreeData::build(&state, &account);
    if !tree.all().contains(&space) {
        return StatusCode::NOT_FOUND.into_response();
    }
    if asked.moved_to.is_empty() || asked.moved_to == space {
        return refused(StatusCode::BAD_REQUEST, language.text(i18n::XP_MOVE_SAME));
    }
    if !tree.all().contains(&asked.moved_to) {
        return refused(StatusCode::BAD_REQUEST, language.text(i18n::XP_MOVE_GONE));
    }
    let object = objects::parse(&asked.id);
    if object.is_none() && state.note(&account, &space, &asked.id).filter(|note| live_note(note)).is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    drop(store);
    match object {
        Some((kind, id)) => {
            if let Err(why) = objects::move_to(&app, &account, &space, kind, id, &asked.moved_to) {
                return nothing_done(language, &space, &why);
            }
        }
        None => {
            let auth = arcula_core::KeyAuth::local(&account);
            let moved = crate::mcp::run_tool(&app, &auth, "move", serde_json::json!({ "ids": [asked.id], "to_space": asked.moved_to }));
            if let Err(why) = moved {
                return refused(StatusCode::CONFLICT, &why);
            }
        }
    }
    let number = view.page.map(|number| number.to_string()).unwrap_or_default();
    let back = if asked.back.is_empty() {
        address(&space, view.list(), view.sort(), &[("q", &view.q), ("page", &number), ("fait", "deplace"), ("deplace", &asked.id), ("vers", &asked.moved_to)])
    } else {
        let chosen = match object {
            Some((Kind::Folder, _)) => String::new(),
            Some(_) => asked.id.clone(),
            None => format!("n:{}", asked.id),
        };
        address(&asked.moved_to, view.list(), view.sort(), &[("q", &view.q), ("page", &number), ("sel", &chosen), ("fait", "revenu"), ("vers", &asked.moved_to)])
    };
    Redirect::to(&back).into_response()
}

fn render(tree: &TreeData, space: &str, view: &View, mut all: Vec<Item>, switch: &str, edit: Option<&Edit>, folder: Option<&Folder>, bin: &Bin, moving: &MoveView, language: Language) -> String {
    let (list, sort) = (view.list(), view.sort());
    let needle = crate::dedup::fold(view.q.trim());
    if !needle.is_empty() {
        all.retain(|item| crate::dedup::fold(&item.name).contains(&needle));
    }
    let pages = all.len().div_ceil(PAGE).max(1);
    let page = view.page.unwrap_or(1).clamp(1, pages);
    let page_text = if page > 1 { page.to_string() } else { String::new() };
    let here = |picked: &str| address(space, list, sort, &[("q", &view.q), ("page", &page_text), ("sel", picked)]);
    let chosen = all.iter().find(|item| item.key == view.picked);
    let chain = tree.ancestors(space);
    let vault = chain.first().map(String::as_str).unwrap_or(space);

    let vaults: String = tree
        .roots()
        .iter()
        .map(|root| {
            let mark = if root == vault { " aria-current=\"true\"" } else { "" };
            format!(
                "<a href=\"{}\"{mark}>{}<span>{}</span></a>",
                escape(&address(root, list, sort, &[])),
                icon("disk"),
                escape(tree.label(root))
            )
        })
        .collect();
    let mut out = format!("<style>{CSS}</style><div class=\"xp{}\">", if chosen.is_some() { " xp-selected" } else { "" });
    let vaults_label = language.text(i18n::XP_VAULTS);
    out.push_str(&format!(
        "<nav class=\"xp-side\" aria-label=\"{vaults_label}\"><p>{vaults_label}</p>{vaults}</nav>\
         <section class=\"xp-main\"><details class=\"xp-vaults\"><summary>{}<span>{}</span> ▾</summary><nav aria-label=\"{vaults_label}\">{vaults}</nav></details>",
        icon("disk"),
        escape(tree.label(vault)),
    ));
    if let Some((id, csrf, object)) = &bin.undo {
        out.push_str(&format!(
            "<div class=\"xp-done\" role=\"status\"><span>{}</span>{}</div>",
            language.text(if *object { i18n::XP_ITEM_TRASHED } else { i18n::XP_TRASHED }),
            trash_form(&trash_address(space, view), csrf, id, "restaurer", "secondary small", language.text(i18n::XP_RESTORE)),
        ));
    }
    if let Some((id, target)) = &moving.just_moved {
        let place = tree.label(target);
        out.push_str(&format!(
            "<div class=\"xp-done\" role=\"status\"><span>{}</span>{}</div>",
            language.format(if id.contains(':') { i18n::XP_ITEM_MOVED } else { i18n::XP_MOVED }, &[("place", &escape(place))]),
            move_back_form(&move_action(target, view), &moving.csrf, id, space, tree.label(space), language),
        ));
    }

    // What was just done to a folder, or an undone move: no panel is open to say it.
    if chosen.is_none() {
        let said = match view.done.as_str() {
            "annule" => Some(language.text(i18n::XP_RESTORED).to_string()),
            "restaure" => Some(language.text(i18n::XP_ITEM_RESTORED).to_string()),
            "revenu" => Some(language.format(i18n::XP_ITEM_MOVED_BACK, &[("place", &escape(tree.label(space)))])),
            _ => None,
        };
        if let Some(said) = said {
            out.push_str(&format!("<div class=\"xp-done\" role=\"status\"><span>{said}</span></div>"));
        }
        if let Some(folder) = folder.filter(|_| view.done == "renomme" && !view.previous.is_empty()) {
            let undo = format!(
                "<input type=\"hidden\" name=\"titre\" value=\"{}\"><input type=\"hidden\" name=\"annule\" value=\"1\"><button class=\"secondary small\" type=\"submit\">{}</button>",
                escape(&view.previous),
                language.text(i18n::XP_UNDO)
            );
            let action = rename_action(&folder.parent, &View::default());
            out.push_str(&format!(
                "<div class=\"xp-done\" role=\"status\"><span>{}</span>{}</div>",
                language.text(i18n::XP_ITEM_RENAMED),
                object_form(&action, &folder.csrf, &folder.key, &undo)
            ));
        }
    }

    // At a vault root, the title repeats the vault choice on small screens.
    let root = chain.is_empty() && space == vault;
    out.push_str(if root { "<div class=\"xp-bar xp-root\">" } else { "<div class=\"xp-bar\">" });
    if let Some(parent) = chain.last() {
        out.push_str(&format!(
            "<a class=\"xp-up\" href=\"{}\" aria-label=\"{}\">‹</a>",
            escape(&address(parent, list, sort, &[])),
            language.text(i18n::XP_UP)
        ));
    }
    out.push_str("<ol class=\"xp-path\">");
    for step in &chain {
        out.push_str(&format!(
            "<li><a href=\"{}\">{}</a></li>",
            escape(&address(step, list, sort, &[])),
            escape(tree.label(step))
        ));
    }
    out.push_str(&format!("<li><h1>{}</h1></li></ol></div>", escape(tree.label(space))));
    out.push_str(switch);

    let search = language.text(i18n::XP_SEARCH);
    out.push_str(&format!(
        "<div class=\"xp-tools\"><form method=\"get\" action=\"/app/explorer/{}\" role=\"search\">{}{}<input type=\"search\" name=\"q\" value=\"{}\" placeholder=\"{}\" aria-label=\"{search}\"></form><span class=\"xp-seg\">",
        enc(space),
        if list { "<input type=\"hidden\" name=\"v\" value=\"liste\">" } else { "" },
        if sort != "nom" { format!("<input type=\"hidden\" name=\"tri\" value=\"{sort}\">") } else { String::new() },
        escape(view.q.trim()),
        language.text(i18n::XP_SEARCH_HINT),
    ));
    for (as_list, drawn, label) in [(false, "grid", i18n::XP_GRID), (true, "table", i18n::XP_LIST)] {
        out.push_str(&format!(
            "<a href=\"{}\" aria-label=\"{label}\" title=\"{label}\"{}>{}</a>",
            escape(&address(space, as_list, sort, &[("q", &view.q)])),
            if as_list == list { " aria-current=\"true\"" } else { "" },
            icon(drawn),
            label = language.text(label),
        ));
    }
    out.push_str(&format!(
        "</span><a class=\"xp-add\" href=\"/app/files/{}\" aria-label=\"{label}\">{}<span>{label}</span></a></div>",
        enc(space),
        icon("plus"),
        label = language.text(i18n::XP_ADD_FILE)
    ));
    out.push_str(&format!("<p class=\"xp-sort\"><span>{}</span>", language.text(i18n::XP_SORT)));
    for (key, label) in [("nom", i18n::XP_NAME), ("date", i18n::XP_CHANGED), ("taille", i18n::XP_SIZE), ("type", i18n::XP_TYPE)] {
        out.push_str(&format!(
            "<a href=\"{}\"{}>{}{}</a>",
            escape(&address(space, list, key, &[("q", &view.q)])),
            if key == sort { " aria-current=\"true\"" } else { "" },
            language.text(label),
            // The way of the chosen order: names go up, dates and sizes start with the largest.
            match (key == sort, key) {
                (false, _) => "",
                (true, "date" | "taille") => "<span aria-hidden=\"true\">↓</span>",
                (true, _) => "<span aria-hidden=\"true\">↑</span>",
            }
        ));
    }
    if !all.is_empty() {
        out.push_str(&format!("<span class=\"xp-total\">{}</span>", count_label(all.len(), language)));
    }
    out.push_str("</p>");
    if let Some(folder) = folder {
        out.push_str(&folder_block(folder, view, language));
    }

    if all.is_empty() {
        let label = if needle.is_empty() { i18n::XP_EMPTY } else { i18n::XP_NO_MATCH };
        out.push_str(&format!("<div class=\"xp-empty\">{}<p>{}</p></div>", icon("folder"), language.text(label)));
    } else {
        out.push_str(&format!("<ul class=\"{}\">", if list { "xp-rows" } else { "xp-grid" }));
        for item in all.iter().skip((page - 1) * PAGE).take(PAGE) {
            // A folder opens at once; anything else is first shown, then opened.
            let href = if item.class == "folder" { item.href.clone() } else { here(&item.key) };
            let date = item.at.map(|at| page_date(at, language)).unwrap_or_else(|| "—".to_string());
            // In the phone list the kind badge is hidden: a folder with a cover picture would read as an image.
            let detail = match item.class {
                "folder" if view.list() => format!("{} · {}", item.kind, item.size),
                "folder" => item.size.clone(),
                _ => date.clone(),
            };
            out.push_str(&format!(
                "<li><a class=\"k-{}\" href=\"{}\"{}>{}<span class=\"xp-name\" title=\"{name}\">{name}</span><span class=\"xp-kind\">{}</span><span class=\"xp-when\">{}</span><span class=\"xp-size\">{}</span><span class=\"xp-detail\">{}</span></a></li>",
                item.class,
                escape(&href),
                if item.key == view.picked { " aria-current=\"true\"" } else { "" },
                item.visual,
                escape(&item.kind),
                escape(&date),
                escape(&item.size),
                escape(&detail),
                name = escape(&item.name),
            ));
        }
        out.push_str("</ul>");
    }
    if pages > 1 {
        out.push_str("<p class=\"xp-pages\">");
        for (target, label) in [(page - 1, i18n::XP_PREVIOUS), (page + 1, i18n::XP_NEXT)] {
            if (1..=pages).contains(&target) {
                let href = address(space, list, sort, &[("q", &view.q), ("page", &target.to_string())]);
                out.push_str(&format!("<a class=\"chip\" href=\"{}\">{}</a>", escape(&href), language.text(label)));
            }
        }
        out.push_str(&format!("<span>{page} / {pages}</span></p>"));
    }
    if bin.count > 0 {
        out.push_str(&format!(
            "<p class=\"xp-trash-link\"><a href=\"{}\">{} ({})</a></p>",
            escape(&trash_address(space, view)),
            language.text(i18n::XP_TRASH),
            bin.count
        ));
    }
    out.push_str("</section>");

    if let Some(item) = chosen {
        let mut path: Vec<&str> = chain.iter().map(|s| tree.label(s)).collect();
        path.push(tree.label(space));
        let date = item.at.map(|at| page_date(at, language)).unwrap_or_else(|| "—".to_string());
        out.push_str(&format!(
            "<aside class=\"xp-panel\" aria-label=\"{}\"><a class=\"xp-close\" href=\"{}\">‹ {}</a>{}<div class=\"xp-big\">{}</div><h2>{}</h2><p class=\"xp-kind\">{}</p><dl><dt>{}</dt><dd>{}</dd><dt>{}</dt><dd>{}</dd><dt>{}</dt><dd>{}</dd></dl><p><a class=\"btn\" href=\"{}\">{}</a></p>{}</aside>",
            language.text(i18n::XP_PREVIEW),
            escape(&here("")),
            language.text(i18n::XP_CLOSE),
            edit.map(|edit| done_block(edit, language)).unwrap_or_default(),
            item.visual,
            escape(&item.name),
            escape(&item.kind),
            language.text(i18n::XP_PLACE),
            escape(&path.join(" / ")),
            language.text(i18n::XP_CHANGED),
            escape(&date),
            language.text(i18n::XP_SIZE),
            escape(&item.size),
            escape(&item.href),
            language.text(i18n::XP_OPEN),
            edit.map(|edit| format!(
                "{}{}{}",
                rename_block(edit, &item.name, language),
                move_block(edit, &item.name, space, view, moving, language),
                format!("<div class=\"xp-trash\">{}</div>", trash_form(&edit.trash, &edit.csrf, &edit.id, "jeter", "secondary small xp-to-trash", language.text(i18n::XP_TO_TRASH))),
            ))
            .unwrap_or_default(),
        ));
    }
    out.push_str("</div>");
    out
}

/// A post on one object: the token, its key, then what the form shows.
fn object_form(action: &str, csrf: &str, key: &str, inner: &str) -> String {
    format!(
        "<form method=\"post\" action=\"{}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><input type=\"hidden\" name=\"id\" value=\"{}\">{inner}</form>",
        escape(action),
        escape(csrf),
        escape(key),
    )
}

/// Rename, move and trash the folder being looked at.
fn folder_block(folder: &Folder, view: &View, language: Language) -> String {
    let plain = View { mode: view.mode.clone(), sorting: view.sorting.clone(), ..View::default() };
    let number = view.page.map(|number| number.to_string()).unwrap_or_default();
    let back = address(&folder.here, view.list(), view.sort(), &[("q", &view.q), ("page", &number)]);
    let field = format!(
        "<label for=\"xp-folder-name\">{}</label><input id=\"xp-folder-name\" type=\"text\" name=\"titre\" maxlength=\"80\" required value=\"{}\"><button type=\"submit\">{}</button><a class=\"xp-cancel\" href=\"{}\">{}</a>",
        language.text(i18n::XP_NEW_NAME),
        escape(&folder.label),
        language.text(i18n::XP_SAVE),
        escape(&back),
        language.text(i18n::XP_CANCEL)
    );
    let rename = object_form(&rename_action(&folder.parent, &plain), &folder.csrf, &folder.key, &field);
    let moving = if folder.destinations.is_empty() {
        String::new()
    } else {
        let options: String = folder.destinations.iter().map(|(id, label)| format!(r#"<option value="{}">{}</option>"#, escape(id), escape(label))).collect();
        let choice = format!(
            "<label>{}<select name=\"vers\">{options}</select></label><p class=\"hint\">{}</p><button type=\"submit\">{}</button>",
            language.text(i18n::XP_MOVE_TO),
            language.text(i18n::XP_FOLDER_ACCESS),
            language.text(i18n::XP_ITEM_MOVE)
        );
        format!(
            "<details class=\"xp-move\"><summary>{}</summary>{}</details>",
            language.text(i18n::XP_MOVE),
            object_form(&move_action(&folder.parent, &plain), &folder.csrf, &folder.key, &choice)
        )
    };
    let trash = trash_form(&trash_address(&folder.parent, &plain), &folder.csrf, &folder.key, "jeter", "secondary small xp-to-trash", language.text(i18n::XP_TO_TRASH));
    format!(
        "<details class=\"xp-folder\"><summary>{}</summary><div><details class=\"xp-rename\"><summary>{}</summary>{rename}</details>{moving}<div class=\"xp-trash\">{trash}</div></div></details>",
        language.text(i18n::XP_FOLDER_ACTIONS),
        language.text(i18n::XP_RENAME),
    )
}

/// The page that says why nothing was done.
fn nothing_done(language: Language, space: &str, why: &Refusal) -> Response {
    let title = language.text(i18n::XP_NOT_DONE);
    let body = format!(
        "<h1>{title}</h1><p>{}</p><p><a class=\"btn\" href=\"/app/explorer/{}\">{}</a></p>",
        escape(&why.text(language)),
        enc(space),
        language.text(i18n::EXPLORER)
    );
    let mut response = memory_page(language, title, &body);
    *response.status_mut() = StatusCode::CONFLICT;
    response
}

const CSS: &str = r#"
  .xp-folder > summary { cursor: pointer; padding: .65rem 0; line-height: 1.5; }
  .xp-folder > div { display: grid; gap: .25rem; max-width: 22rem; margin-bottom: .75rem; }
  .xp-folder form { margin: 0; }
  .xp-folder button { width: 100%; box-sizing: border-box; }
  .xp-rename summary, .xp-move summary { cursor: pointer; padding: .5rem 0; }
  .xp-move form { display: grid; gap: .4rem; margin-top: .4rem; }
  .xp-move select { width: 100%; box-sizing: border-box; min-height: 44px; }
  .xp-move button { width: 100%; box-sizing: border-box; }
  .xp-move-confirm { display: grid; gap: .35rem; padding: .7rem; margin-top: .5rem; border: 1px solid var(--line); border-radius: 12px; background: var(--bg); }
  .xp-move-confirm form { margin: .3rem 0 0; }
  .xp-move-confirm .xp-cancel { display: block; text-align: center; padding: .5rem 0; }
  .xp-move-error { color: var(--bad); }
  .xp-move .hint, .xp-move-confirm .hint { color: var(--muted); font-size: .85rem; }
  .xp-rename input, .xp-rename button { width: 100%; box-sizing: border-box; margin-top: .5rem; }
  .xp-done { display: flex; flex-wrap: wrap; gap: .5rem; align-items: center; justify-content: space-between; margin-bottom: .5rem; }
  .xp-done form { margin: 0; }
  .xp-trash { margin-top: 1rem; }
  .xp-trash form { margin: 0; }
  .xp-trash-link { margin: 1rem 0 0; }
  .xp-trash-link a { display: inline-flex; align-items: center; min-height: 44px; }
  .xp-bin-help { color: var(--muted); }
  .xp-bin { list-style: none; padding: 0; }
  .xp-bin li { display: flex; flex-wrap: wrap; gap: .5rem; align-items: center; justify-content: space-between; padding: .7rem 0; border-bottom: 1px solid var(--line); }
  .xp-bin li div { display: grid; min-width: 0; overflow-wrap: anywhere; }
  .xp-bin li span { color: var(--muted); font-size: .85rem; }
  .xp-bin form { margin: 0; }
  .xp-rename input[type=text] { text-overflow: ellipsis; }
  .xp-rename .xp-cancel { display: block; text-align: center; padding: .6rem 0; margin-top: .25rem; }
  body:has(.xp) main { max-width: 82rem; padding-top: 1.25rem; }
  .xp { display: grid; grid-template-columns: 12rem minmax(0, 1fr); gap: 1.25rem; align-items: start; }
  .xp.xp-selected { grid-template-columns: 12rem minmax(0, 1fr) 17rem; }
  .xp .ic { width: 1.1rem; height: 1.1rem; flex: none; }
  .xp a { color: var(--ink); text-decoration: none; }
  .xp ul, .xp ol { list-style: none; margin: 0; padding: 0; }
  .xp-side { display: flex; flex-direction: column; gap: .15rem; min-width: 0; }
  .xp-side p { margin: 0 0 .3rem .8rem; font-size: .75rem; font-weight: 700; color: var(--muted); }
  .xp-side a, .xp-vaults nav a { display: flex; align-items: center; gap: .6rem; min-height: 42px; padding: 0 .8rem; border-radius: 999px; overflow: hidden; }
  .xp-side a span, .xp-vaults nav a span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .xp a[aria-current="true"] { background: var(--md-secondary-container); color: var(--md-on-primary-container); font-weight: 650; }
  .xp-vaults { display: none; }
  .xp-main { min-width: 0; }
  .xp-bar { display: flex; align-items: center; gap: .5rem; }
  .xp-up { display: grid; place-items: center; min-width: 44px; min-height: 44px; border-radius: 999px; font-size: 1.5rem; }
  .xp ol.xp-path { display: flex; flex-wrap: wrap; align-items: center; gap: .25rem; flex: 1; min-width: 0; min-height: 44px; padding: 0 .2rem; }
  .xp-path li + li::before { content: "›"; margin-right: .25rem; color: var(--muted); }
  .xp-path li { display: flex; align-items: center; min-width: 0; overflow-wrap: anywhere; }
  .xp-path h1 { font-size: 1rem; margin: 0; }
  .cm-switch { display: inline-flex; flex-wrap: wrap; max-width: 100%; margin-top: .6rem; border: 1px solid var(--line); border-radius: 999px; overflow: hidden; }
  .xp .cm-switch a { display: inline-flex; align-items: center; min-height: 42px; padding: 0 .8rem; font-size: .95rem; }
  .xp .cm-switch a[aria-current] { background: var(--md-secondary-container); color: var(--md-on-primary-container); }
  .xp-tools { display: flex; flex-wrap: wrap; align-items: center; gap: .5rem; margin-top: .6rem; }
  .xp-tools form { flex: 1 1 min(8rem, 30vw); margin: 0; min-width: 0; }
  .xp-tools input[type=search] { width: 100%; box-sizing: border-box; min-height: 44px; margin: 0; }
  .xp-seg { display: flex; border: 1px solid var(--line); border-radius: 999px; overflow: hidden; }
  .xp-seg a { display: grid; place-items: center; min-width: 44px; min-height: 44px; }
  .xp-add { display: flex; align-items: center; justify-content: center; gap: .4rem; min-width: 44px; min-height: 44px; padding: 0 .9rem; border: 1px solid var(--line); border-radius: 999px; white-space: nowrap; font-weight: 600; }
  .xp-sort { display: flex; flex-wrap: wrap; align-items: center; gap: .2rem; margin: .5rem 0; font-size: .85rem; color: var(--muted); }
  .xp-sort > span:first-child { margin-right: .3rem; }
  .xp-sort a { display: inline-flex; gap: .25rem; align-items: center; min-height: 44px; padding: 0 .6rem; border-radius: 999px; }
  .xp-total { flex-basis: 100%; font-size: .85rem; }
  /* Measured in its own text size: large text drops the visible label so the four orders keep one line. */
  .xp-sort { container-type: inline-size; }
  @container (width <= 22em) { .xp .xp-sort > span:first-child { position: absolute; width: 1px; height: 1px; margin: 0; overflow: hidden; clip-path: inset(50%); white-space: nowrap; } }
  .xp ul.xp-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 12rem), 1fr)); gap: .7rem; }
  .xp-grid li { min-width: 0; }
  .xp-grid a { display: flex; flex-direction: column; align-items: stretch; text-align: left; gap: .3rem; height: 100%; box-sizing: border-box; padding: .4rem; border: 1px solid var(--line); border-radius: 14px; background: var(--surface); }
  .xp-grid a[aria-current="true"] { border-color: var(--accent); box-shadow: 0 0 0 1px var(--accent); }
  .xp a:hover .xp-name { text-decoration: underline; text-underline-offset: .15em; }
  .xp .xp-visual { display: block; width: 100%; height: auto; aspect-ratio: 16 / 11; box-sizing: border-box; border-radius: 10px; overflow: hidden; background: var(--soft); }
  .xp img.xp-visual { object-fit: cover; }
  .xp img.xp-visual.obj-top { object-position: top; }
  .xp .xp-icon { display: flex; align-items: center; justify-content: center; color: var(--accent); }
  .xp .xp-icon .ic { width: 45%; height: 60%; stroke-width: 1.3; }
  .xp .xp-ext { font-weight: 700; color: var(--muted); }
  .xp .xp-text { padding: .45rem .55rem; font-size: .75rem; line-height: 1.35; color: var(--muted); overflow-wrap: anywhere; }
  .xp .obj-table { padding: .35rem .5rem; font-size: .6875rem; }
  .xp .xp-text > .ic, .xp .obj-table > .ic { display: none; }
  .xp .obj-row { display: grid; grid-auto-flow: column; grid-auto-columns: minmax(0, 1fr); gap: .4rem; padding: .12rem 0; border-bottom: 1px solid var(--line); }
  .xp .obj-row > span { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .xp .obj-row.head { font-weight: 700; }
  /* Previews show whole lines and whole rows: a row that does not fit goes to a column outside the frame. */
  .xp .xp-grid .obj-table, .xp .xp-panel .obj-table { display: flex; flex-direction: column; flex-wrap: wrap; align-content: flex-start; column-gap: 2rem; }
  .xp .xp-grid .obj-row, .xp .xp-panel .obj-row { width: 100%; }
  .xp .xp-grid .xp-text > span, .xp .xp-panel .xp-text > span { display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 6; overflow: hidden; }
  .xp .xp-panel .xp-text > span { -webkit-line-clamp: 7; }
  .xp-name { font-size: .875rem; font-weight: 650; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  /* In a tile, the name occupies two whole lines rather than a cut line. */
  .xp-grid .xp-name { display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; white-space: normal; overflow-wrap: anywhere; }
  .xp-kind { align-self: flex-start; padding: .05rem .45rem; border-radius: 6px; background: var(--soft); color: var(--muted); font-size: .6875rem; font-weight: 700; }
  .xp-grid .xp-when, .xp-grid .xp-size { display: none; }
  .xp-detail { font-size: .75rem; color: var(--muted); }
  .xp ul.xp-rows li + li { border-top: 1px solid var(--line); }
  .xp-rows a { display: grid; grid-template-columns: 2.6rem minmax(0, 1fr) 8rem 7rem 6rem; gap: .7rem; align-items: center; min-height: 52px; padding: .25rem .5rem; }
  .xp .xp-rows .xp-visual { aspect-ratio: 1; border-radius: 8px; }
  .xp .xp-rows .xp-text, .xp .xp-rows .obj-table { display: flex; align-items: center; justify-content: center; padding: 0; color: var(--accent); }
  .xp .xp-rows .xp-text > *, .xp .xp-rows .obj-table > * { display: none; }
  .xp .xp-rows .xp-text > .ic, .xp .xp-rows .obj-table > .ic { display: block; }
  .xp .xp-rows .xp-ext { font-size: .625rem; }
  .xp-rows .xp-kind { justify-self: start; align-self: center; }
  .xp-rows .xp-when, .xp-rows .xp-size { font-size: .8rem; color: var(--muted); }
  .xp-rows .xp-detail { display: none; }
  .xp-empty { display: flex; flex-direction: column; align-items: center; padding: 3.5rem 1rem; border: 1px dashed var(--line); border-radius: 16px; color: var(--muted); text-align: center; }
  .xp .xp-empty .ic { width: 3rem; height: 3rem; }
  .xp-pages { display: flex; align-items: center; gap: .6rem; }
  .xp-panel { position: sticky; top: 5rem; min-width: 0; padding: .8rem; border: 1px solid var(--line); border-radius: 16px; background: var(--surface); overflow-wrap: anywhere; }
  .xp .xp-panel .xp-visual { aspect-ratio: 4 / 3; }
  .xp .xp-panel img.xp-visual { object-fit: contain; }
  .xp-panel h2 { font-size: 1.05rem; margin: .7rem 0 .4rem; }
  .xp-panel .xp-kind { display: inline-block; margin: 0; }
  .xp-panel dl { display: grid; grid-template-columns: auto 1fr; gap: .3rem .8rem; font-size: .85rem; }
  .xp-panel dt { color: var(--muted); }
  .xp-panel dd { margin: 0; }
  .xp .xp-panel a.btn { color: var(--btn-ink); }
  .xp-close { display: inline-flex; align-items: center; min-height: 44px; margin-bottom: .4rem; }
  @media (width <= 68rem) {
    .xp.xp-selected { grid-template-columns: 12rem minmax(0, 1fr) 14rem; }
    .xp-rows a { grid-template-columns: 2.6rem minmax(0, 1fr) 7rem; }
    .xp-rows .xp-when, .xp-rows .xp-size { display: none; }
  }
  @media (width <= 52rem) {
    .xp, .xp.xp-selected { grid-template-columns: minmax(0, 1fr); }
    .xp-side { display: none; }
    .xp-vaults { display: block; margin-bottom: .6rem; }
    .xp .xp-root { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
    .xp-vaults summary { display: inline-flex; align-items: center; gap: .4rem; min-height: 44px; padding: 0 .9rem; border-radius: 999px; background: var(--md-secondary-container); color: var(--md-on-primary-container); font-weight: 650; list-style: none; cursor: pointer; }
    .xp-vaults nav { margin-top: .4rem; padding: .3rem; border: 1px solid var(--line); border-radius: 16px; background: var(--surface); }
    .xp ul.xp-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
    .xp-add span { display: none; }
    .xp-add { padding: 0; }
    /* Large text: the sort orders and the small previews stop growing where they would wrap or be cut. */
    .xp-sort { gap: 0; font-size: min(.85rem, max(13.6px, 5.2vw)); }
    .xp .xp-sort a { padding: 0 min(.6rem, 8px); }
    .xp .xp-grid .xp-text { padding: 6px 8px; font-size: min(.75rem, 12px); }
    .xp .xp-grid .obj-table { font-size: min(.6875rem, 11px); }
    .xp .xp-grid .obj-row { padding: 1px 0; line-height: 1.35; }
    .xp .xp-grid .obj-row > span:nth-child(n+3) { display: none; }
    .xp .xp-grid .xp-text > span { -webkit-line-clamp: 4; }
    .xp .xp-kind { font-size: min(.6875rem, 11px); white-space: nowrap; }
    .xp-rows a { grid-template-columns: min(2.6rem, 48px) minmax(0, 1fr); row-gap: 0; }
    /* Large text: a long name wraps (three lines at most) instead of being cut to one. */
    .xp-rows .xp-name { display: -webkit-box; -webkit-line-clamp: 3; -webkit-box-orient: vertical; white-space: normal; overflow-wrap: anywhere; }
    .xp .xp-rows .xp-visual { grid-row: 1 / 3; }
    .xp-rows .xp-kind { display: none; }
    .xp-rows .xp-detail { display: block; grid-column: 2; }
    .xp-trash button, .xp-bin button.small, .xp-done button.small { min-height: 44px; }
    .xp-panel { position: fixed; inset: 0; z-index: 40; overflow-y: auto; border: 0; border-radius: 0; background: var(--bg); padding: .8rem 1rem 2rem; }
  }
  /* Large text: one card per row, so names, table headers and the type badge have room. */
  @media (width <= 24rem) { .xp ul.xp-grid { grid-template-columns: minmax(0, 1fr); } }
  @media (width <= 340px) { .xp .xp-grid .xp-text > span { -webkit-line-clamp: 3; } }
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_rename_offers_a_cancel_back_to_the_folder() {
        let folder = Folder { key: "f:1".into(), here: "plans".into(), label: "Plans".into(), parent: "projects".into(), destinations: Vec::new(), csrf: "t".into() };
        let html = folder_block(&folder, &View::default(), Language::English);
        assert!(html.contains(r#"<a class="xp-cancel" href="/app/explorer/plans">Cancel</a>"#), "{html}");
    }

    #[test]
    fn an_empty_folder_does_not_count_like_a_sort() {
        // The count sits on the sort line: with nothing in the folder, it would read as one more order.
        assert_eq!(count_label(0, Language::French), "vide");
        assert!(!count_label(3, Language::French).is_empty());
    }

    #[test]
    fn a_plain_opening_of_a_folder_is_a_landing() {
        assert!(View::default().landing());
        for asked in [r#"{"tri":"nom"}"#, r#"{"q":"a"}"#, r#"{"page":2}"#, r#"{"sel":"b:1"}"#, r#"{"v":"big"}"#] {
            let view: View = serde_json::from_str(asked).unwrap();
            assert!(!view.landing(), "{asked}");
        }
    }
}
