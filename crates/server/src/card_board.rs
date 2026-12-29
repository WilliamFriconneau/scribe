// SPDX-License-Identifier: AGPL-3.0-only
//! The Tasks board of a vault: a built-in kanban in the dashboards, without a file.
//! The person adds cards there ("+ Task") and moves them (drag, "Move to" menu,
//! done chip); agents go through the `card_*` tools. On a phone, one column at a
//! time, chosen by tab; without JavaScript they stay one under the other.

use std::collections::{BTreeMap, BTreeSet};

use arcula_core::{Card, CardState, NewCard, State, Store, Writer};
use axum::extract::{Form, Path, Query, State as Ctx};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;

use crate::i18n::{self, Language};
use crate::site::{csrf_ok, csrf_token, current_account, escape, memory_page};
use crate::ui::{enc, icon};
use crate::{words, App};

/// The identifier of the built-in board in the address; no file has a name like that.
pub(crate) const BOARD_ID: &str = "taches";

/// The drag behavior; without it, the menu and the chip work through forms.
const SCRIPT: &str = concat!("<script>", include_str!("card_board.js"), "</script>");

/// Length of the title field: even with accented letters, it fits the storage limit.
const TITLE_LENGTH: usize = 150;

/// The done cards shown, most recent first.
const DONE_SHOWN: usize = 30;

pub(crate) fn name_of(state: &State, account: &str, space: &str) -> String {
    state
        .spaces
        .get(&(account.to_string(), space.to_string()))
        .and_then(|info| info.label.clone())
        .filter(|label| !label.trim().is_empty())
        .unwrap_or_else(|| words::label(space))
}

/// The vaults: spaces without a parent, not removed.
pub(crate) fn vaults(state: &State, account: &str) -> BTreeSet<String> {
    state
        .spaces
        .values()
        .filter(|info| info.account == account && info.parent.is_none() && !state.is_retired(account, &info.space))
        .map(|info| info.space.clone())
        .collect()
}

/// A space and its non-removed folders.
pub(crate) fn tree(state: &State, account: &str, root: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::from([root.to_string()]);
    loop {
        let before = found.len();
        for info in state.spaces.values().filter(|info| info.account == account) {
            if info.parent.as_deref().is_some_and(|parent| found.contains(parent))
                && !state.is_retired(account, &info.space)
            {
                found.insert(info.space.clone());
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

pub(crate) fn column_label(state: CardState) -> i18n::Label {
    match state {
        CardState::Todo => i18n::TASKS_TO_DO,
        CardState::InProgress => i18n::TASKS_DOING,
        CardState::ToCheck => i18n::TASKS_TO_CHECK,
        CardState::Done => i18n::TASKS_DONE,
    }
}

pub(crate) const COLUMNS: [CardState; 4] = [CardState::Todo, CardState::InProgress, CardState::ToCheck, CardState::Done];

/// One tile per vault, for the header of the dashboards page.
pub(crate) fn tiles(store: &Store, state: &State, account: &str, language: Language) -> String {
    let Ok(cards) = store.cards(account, None, arcula_core::now()) else {
        return String::new();
    };
    let mut out = String::new();
    for vault in vaults(state, account) {
        let spaces = tree(state, account, &vault);
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for card in cards.iter().filter(|card| spaces.contains(&card.space)) {
            *counts.entry(card.state.as_str()).or_default() += 1;
        }
        let summary = COLUMNS
            .iter()
            .filter_map(|column| {
                let count = counts.get(column.as_str())?;
                Some(format!("{} : {count}", language.text(column_label(*column))))
            })
            .collect::<Vec<_>>()
            .join(" · ");
        let summary = if summary.is_empty() { language.text(i18n::TASKS_NONE).to_string() } else { summary };
        out.push_str(&format!(
            "<a class=\"dtile tasks\" href=\"/app/dashboard/{}/{BOARD_ID}\"><span class=\"dtile-head\">{}<strong>{} · {}</strong></span><span class=\"when\">{}</span></a>",
            enc(&vault),
            icon("tasks"),
            language.text(i18n::TASKS),
            escape(&name_of(state, account, &vault)),
            escape(&summary),
        ));
    }
    out
}

/// The folder chosen on the board, kept from one address to the next.
#[derive(Deserialize)]
pub(crate) struct Folder {
    /// Internal field: keeps the query parameter name `dossier`.
    #[serde(default, rename = "dossier")]
    folder: Option<String>,
    /// Internal field: keeps the query parameter name `vue` (`liste` for the list view).
    #[serde(default, rename = "vue")]
    view: Option<String>,
    /// Internal field: keeps the query parameter name `etat` (the state shown in the list).
    #[serde(default, rename = "etat")]
    only: Option<String>,
}

/// How the board is shown: the kanban (default) or a list, optionally of one state.
#[derive(Clone, Copy, Default)]
pub(crate) struct View {
    pub list: bool,
    pub only: Option<CardState>,
}

impl View {
    pub(crate) fn parse(view: Option<&str>, only: Option<&str>) -> Self {
        View { list: view == Some("liste"), only: only.and_then(CardState::parse) }
    }
    /// Query parameters that keep the view from one address to the next.
    fn params(self) -> Vec<String> {
        let mut out = Vec::new();
        if self.list {
            out.push("vue=liste".to_string());
        }
        if let (true, Some(only)) = (self.list, self.only) {
            out.push(format!("etat={}", only.as_str()));
        }
        out
    }
}

/// `?a=1&b=2` from the parts that exist, or nothing.
fn query_of(parts: Vec<String>) -> String {
    if parts.is_empty() { String::new() } else { format!("?{}", parts.join("&")) }
}

impl Folder {
    fn view(&self) -> View {
        View::parse(self.view.as_deref(), self.only.as_deref())
    }
    /// The parameters to keep after an action, to append to a query that already has one.
    fn kept(&self, folder: Option<&str>) -> String {
        let mut parts: Vec<String> = folder.map(|f| format!("dossier={}", enc(f))).into_iter().collect();
        parts.extend(self.view().params());
        parts.iter().map(|part| format!("&{part}")).collect()
    }
}

/// What a chosen folder shows: itself and its subfolders; the board space, its cards without folder.
fn covered(state: &State, account: &str, root: &str, folder: &str) -> BTreeSet<String> {
    if folder == root {
        BTreeSet::from([root.to_string()])
    } else {
        tree(state, account, folder)
    }
}

/// The chips "All", "No folder" and one per folder that has cards; nothing when no folder is filled.
fn folder_chips(state: &State, account: &str, root: &str, spaces: &BTreeSet<String>, cards: &[Card], folder: Option<&str>, view: View, language: Language) -> String {
    let count = |held: &BTreeSet<String>| cards.iter().filter(|card| held.contains(&card.space)).count();
    let mut folders: Vec<(String, &str, usize)> = spaces
        .iter()
        .filter(|space| *space != root)
        .map(|space| (name_of(state, account, space), space.as_str(), count(&covered(state, account, root, space))))
        .filter(|(_, space, held)| *held > 0 || folder == Some(*space))
        .collect();
    if folders.is_empty() {
        return String::new();
    }
    folders.sort();
    let base = format!("/app/dashboard/{}/{BOARD_ID}", enc(root));
    let chip = |name: &str, space: Option<&str>, held: usize| {
        let mut parts: Vec<String> = space.map(|space| format!("dossier={}", enc(space))).into_iter().collect();
        parts.extend(view.params());
        let query = query_of(parts);
        let current = if folder == space { " aria-current=\"true\"" } else { "" };
        format!("<a class=\"chip\" href=\"{base}{query}\"{current}>{}<span class=\"chip-count\">{held}</span></a>", escape(name))
    };
    let mut out = format!("<nav class=\"chips kfolders\" aria-label=\"{}\">", language.text(i18n::TASKS_COL_FOLDER));
    out.push_str(&chip(language.text(i18n::TASKS_ALL), None, cards.len()));
    let alone = count(&covered(state, account, root, root));
    if alone > 0 || folder == Some(root) {
        out.push_str(&chip(language.text(i18n::TASKS_NO_FOLDER), Some(root), alone));
    }
    for (name, space, held) in folders {
        out.push_str(&chip(&name, Some(space), held));
    }
    out.push_str("</nav>");
    out
}

/// "+ Task": a collapsed form; the folder can only be chosen if there are some.
fn add_form(state: &State, account: &str, root: &str, spaces: &BTreeSet<String>, folder_shown: Option<&str>, view: View, csrf: &str, language: Language) -> String {
    let folder = if spaces.len() < 2 {
        String::new()
    } else {
        let mut folders: Vec<(String, &String)> =
            spaces.iter().filter(|space| *space != root).map(|space| (name_of(state, account, space), space)).collect();
        folders.sort();
        let options: String = std::iter::once((name_of(state, account, root), root))
            .chain(folders.iter().map(|(name, space)| (name.clone(), space.as_str())))
            .map(|(name, space)| {
                let selected = if folder_shown == Some(space) { " selected" } else { "" };
                format!("<option value=\"{}\"{selected}>{}</option>", escape(space), escape(&name))
            })
            .collect();
        format!("<label>{}<select name=\"folder\">{options}</select></label>", language.text(i18n::TASKS_COL_FOLDER))
    };
    format!(
        "<details class=\"kadd\"><summary class=\"btn\">+ {}</summary><form method=\"post\" action=\"/app/dashboard/{}/{BOARD_ID}/ajouter{query}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><label>{}<input type=\"text\" name=\"title\" required maxlength=\"{TITLE_LENGTH}\" autocomplete=\"off\"></label>{folder}<button>{}</button></form></details>",
        language.text(i18n::TASKS_ONE),
        enc(root),
        escape(csrf),
        language.text(i18n::TASKS_COL_TITLE),
        language.text(i18n::TASKS_ADD),
        query = query_of(folder_shown.map(|space| format!("dossier={}", enc(space))).into_iter().chain(view.params()).collect()),
    )
}

/// Where the card can go: the columns shown, except its own.
fn controls(card: &Card, shown: &[CardState], language: Language) -> (String, String) {
    let title = escape(&card.title);
    let done = card.state == CardState::Done;
    let next = if done { CardState::Todo } else { CardState::Done };
    let check = format!(
        "<button class=\"kcheck\" name=\"to\" value=\"{}\" aria-pressed=\"{done}\" aria-label=\"{} : {title}\"><i></i></button>",
        next.as_str(),
        language.text(i18n::TASKS_DONE),
    );
    let choices: String = shown
        .iter()
        .filter(|column| **column != card.state)
        .map(|column| {
            format!("<button name=\"to\" value=\"{}\">{}</button>", column.as_str(), language.text(column_label(*column)))
        })
        .collect();
    let menu = format!(
        "<details class=\"kmove\"><summary aria-label=\"{} : {title}\" title=\"{}\">{}</summary><div class=\"kmenu\"><p>{}</p>{choices}</div></details>",
        language.text(i18n::TASKS_MOVE),
        language.text(i18n::TASKS_MOVE),
        icon("grip"),
        language.text(i18n::TASKS_MOVE_TO),
    );
    (check, menu)
}

/// Folder, person holding it, due date: already escaped.
pub(crate) fn meta(state: &State, account: &str, root: &str, card: &Card, language: Language) -> Vec<String> {
    let mut meta = Vec::new();
    if card.space != root {
        meta.push(escape(&name_of(state, account, &card.space)));
    }
    if let Some(who) = card.holder.as_ref().map(|holder| &holder.agent).or(card.assignee.as_ref()) {
        meta.push(escape(who));
    }
    if let Some(due) = &card.due {
        meta.push(escape(&words::localized_date(due, language, false)));
    }
    meta
}

/// The label of a repeat rate, or nothing if the value is unknown (old data, typo).
fn every(repeat: &str) -> Option<i18n::Label> {
    match repeat {
        "day" => Some(i18n::TASKS_EVERY_DAY),
        "week" => Some(i18n::TASKS_EVERY_WEEK),
        "month" => Some(i18n::TASKS_EVERY_MONTH),
        _ => None,
    }
}

pub(crate) fn badges(store: &Store, account: &str, card: &Card, language: Language) -> String {
    let mut badges = String::new();
    if card.priority > 0 {
        badges.push_str(&format!("<span class=\"kbadge\">{}</span>", language.text(i18n::TASKS_PRIORITY)));
    }
    // A done card is not blocked; the reason stays in its history and shows again if it reopens.
    if let Some(reason) = card.blocked_reason.as_ref().filter(|_| card.state != CardState::Done) {
        // A line of its own, not a pill: the reason may be long. One clamped line on the board
        // (the full text is the tooltip), the whole text in the detail page.
        badges.push_str(&format!(
            "<p class=\"kblock\" title=\"{full}\"><svg viewBox=\"0 0 24 24\" width=\"14\" height=\"14\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.8\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"M6 11h12v9H6z\"/><path d=\"M8.5 11V8a3.5 3.5 0 0 1 7 0v3\"/></svg><span>{} : {}</span></p>",
            language.text(i18n::TASKS_BLOCKED),
            escape(reason),
            full = escape(reason),
        ));
    }
    // A task that comes back says so, otherwise nobody understands why it reappears.
    if let Some(label) = card.repeats.as_deref().and_then(every) {
        badges.push_str(&format!("<span class=\"kbadge\">{}</span>", language.text(label)));
    }
    if card.state != CardState::Done && store.card_waiting_on(account, &card.id).is_ok_and(|ids| !ids.is_empty()) {
        badges.push_str(&format!("<span class=\"kbadge\">{}</span>", language.text(i18n::TASKS_WAITING)));
    }
    badges
}

#[allow(clippy::too_many_arguments)]
fn card_html(store: &Store, state: &State, account: &str, root: &str, card: &Card, shown: &[CardState], query: &str, csrf: &str, language: Language) -> String {
    let mut meta = meta(state, account, root, card, language);
    // What the card sheet contains, shown on the card.
    if card.result.is_some() {
        meta.push(language.text(i18n::TASKS_RESULT).to_string());
    }
    let comments = store.card_comments(account, &card.id).map_or(0, |comments| comments.len());
    if comments > 0 {
        let word = if comments > 1 { i18n::TASKS_COMMENTS } else { i18n::TASKS_ONE_COMMENT };
        meta.push(format!("{comments} {}", language.text(word).to_lowercase()));
    }
    let badges = badges(store, account, card, language);
    let title = escape(&card.title);
    let head = format!(
        "<a class=\"ktitle\" draggable=\"false\" title=\"{title}\" href=\"/app/dashboard/{}/{BOARD_ID}/carte/{}\"><span>{title}</span></a>",
        enc(root),
        enc(&card.id)
    );
    let (check, menu) = controls(card, shown, language);
    format!(
        "<li class=\"kcard\" id=\"c-{id}\" data-state=\"{}\"><form method=\"post\" action=\"/app/dashboard/{}/{BOARD_ID}/deplacer{query}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><input type=\"hidden\" name=\"card\" value=\"{id}\">{check}<div class=\"kbody\">{head}<p class=\"kmeta\">{}</p>{badges}</div>{menu}</form></li>",
        card.state.as_str(),
        enc(root),
        escape(csrf),
        meta.join(" · "),
        id = escape(&card.id),
    )
}

/// Kanban | List, in the switch shared with the rest of the interface.
fn view_toggle(root: &str, folder: Option<&str>, view: View, language: Language) -> String {
    let base = format!("/app/dashboard/{}/{BOARD_ID}", enc(root));
    let folder_part: Vec<String> = folder.map(|f| format!("dossier={}", enc(f))).into_iter().collect();
    let kanban = query_of(folder_part.clone());
    let list = query_of(folder_part.into_iter().chain(["vue=liste".to_string()]).collect());
    let mark = |on: bool| if on { " aria-current=\"page\"" } else { "" };
    format!(
        "<nav class=\"switch kview\" aria-label=\"{}\"><a class=\"switch-link\" href=\"{base}{kanban}\"{}>{}</a><a class=\"switch-link\" href=\"{base}{list}\"{}>{}</a></nav>",
        language.text(i18n::TASKS_VIEW),
        mark(!view.list),
        language.text(i18n::TASKS_KANBAN),
        mark(view.list),
        language.text(i18n::TASKS_LIST),
    )
}

/// The same cards as one list, with a filter by state.
#[allow(clippy::too_many_arguments)]
fn list_page(store: &Store, state: &State, account: &str, space: &str, cards: &[Card], shown: &[CardState], folder: Option<&str>, view: View, chips: &str, query: &str, csrf: &str, title: &str, moved: Option<&str>, added: bool, language: Language) -> Response {
    let base = format!("/app/dashboard/{}/{BOARD_ID}", enc(space));
    let state_link = |only: Option<CardState>, count: usize, label: &str| {
        let mut parts: Vec<String> = folder.map(|f| format!("dossier={}", enc(f))).into_iter().collect();
        parts.push("vue=liste".to_string());
        if let Some(only) = only {
            parts.push(format!("etat={}", only.as_str()));
        }
        let current = if view.only == only { " aria-current=\"true\"" } else { "" };
        format!("<a class=\"chip\" href=\"{base}{}\"{current}>{label}<span class=\"chip-count\">{count}</span></a>", query_of(parts))
    };
    let mut filters = format!("<nav class=\"chips kstates\" aria-label=\"{}\">", language.text(i18n::TASKS_STATE_FILTER));
    filters.push_str(&state_link(None, cards.len(), language.text(i18n::TASKS_ALL)));
    for &column in shown {
        let count = cards.iter().filter(|card| card.state == column).count();
        filters.push_str(&state_link(Some(column), count, language.text(column_label(column))));
    }
    filters.push_str("</nav>");
    let mut held: Vec<&Card> = cards.iter().filter(|card| view.only.is_none_or(|only| card.state == only)).collect();
    held.sort_by_key(|card| {
        let order = shown.iter().position(|column| *column == card.state).unwrap_or(usize::MAX);
        (order, std::cmp::Reverse(card.priority), card.created_at, card.rank)
    });
    let mut body = format!(
        "<p class=\"crumbs\"><a href=\"/app/dashboards\">{}</a> › {title}</p><div class=\"khead\"><h1>{title}</h1>{}</div>{}{chips}{filters}<ul class=\"klist\">",
        language.text(i18n::DASHBOARDS),
        add_form_for_list(state, account, space, folder, view, csrf, language),
        view_toggle(space, folder, view, language),
        title = escape(title)
    );
    for card in &held {
        let html = card_html(store, state, account, space, card, shown, query, csrf, language);
        let label = escape(language.text(column_label(card.state)));
        body.push_str(&html.replacen("<p class=\"kmeta\">", &format!("<p class=\"kmeta\"><strong>{label}</strong> · "), 1));
    }
    if held.is_empty() {
        body.push_str(&format!("<li class=\"muted\">{}</li>", language.text(i18n::TASKS_NONE)));
    }
    body.push_str("</ul>");
    if let Some(card) = moved.and_then(|id| cards.iter().find(|card| card.id == id)) {
        body.push_str(&format!(
            "<p class=\"ksaid\" role=\"status\">{} : {} → {}</p>",
            language.text(if added { i18n::TASKS_ADDED } else { i18n::TASKS_MOVED }),
            escape(&card.title),
            language.text(column_label(card.state))
        ));
    }
    memory_page(language, title, &body).into_response()
}

/// The "+ Task" form of the list: in the board space, or the folder shown.
fn add_form_for_list(state: &State, account: &str, root: &str, folder: Option<&str>, view: View, csrf: &str, language: Language) -> String {
    let spaces = tree(state, account, root);
    add_form(state, account, root, &spaces, folder, view, csrf, language)
}

/// The board page of a vault or a folder. `None`: this space does not exist.
pub(crate) fn page(store: &Store, account: &str, space: &str, headers: &HeaderMap, moved: Option<&str>, added: bool, folder: Option<&str>, view: View) -> Option<Response> {
    let state = store.state().ok()?;
    if !state.spaces.contains_key(&(account.to_string(), space.to_string())) || state.is_retired(account, space) {
        return None;
    }
    let language = Language::negotiate(headers);
    let spaces = tree(&state, account, space);
    let cards: Vec<Card> = store
        .cards(account, None, arcula_core::now())
        .ok()?
        .into_iter()
        .filter(|card| spaces.contains(&card.space))
        .collect();
    let title = format!("{} · {}", language.text(i18n::TASKS), name_of(&state, account, space));
    // "To check" is only used by apps: the column appears only if it has a card.
    let shown: Vec<CardState> = COLUMNS
        .into_iter()
        .filter(|column| *column != CardState::ToCheck || cards.iter().any(|card| card.state == *column))
        .collect();
    // An unknown folder, removed or from another vault: show everything.
    let folder = folder.filter(|space| spaces.contains(*space));
    let chips = folder_chips(&state, account, space, &spaces, &cards, folder, view, language);
    let query = query_of(folder.map(|space| format!("dossier={}", enc(space))).into_iter().chain(view.params()).collect());
    let cards: Vec<Card> = match folder {
        Some(folder) => {
            let held = covered(&state, account, space, folder);
            cards.into_iter().filter(|card| held.contains(&card.space)).collect()
        }
        None => cards,
    };
    let csrf = csrf_token(headers);
    if view.list {
        return Some(list_page(store, &state, account, space, &cards, &shown, folder, view, &chips, &query, &csrf, &title, moved, added, language));
    }
    let moved = moved.and_then(|id| cards.iter().find(|card| card.id == id));
    // The tab open on the phone: the column of the card just touched, otherwise the first.
    let current = moved.map_or(CardState::Todo, |card| card.state);
    let mut body = format!(
        "<p class=\"crumbs\"><a href=\"/app/dashboards\">{}</a> › {title}</p><div class=\"khead\"><h1>{title}</h1>{}</div>{toggle}{chips}<div class=\"dgrid kanban\"><div class=\"kpick\" role=\"group\" aria-label=\"{}\">",
        language.text(i18n::DASHBOARDS),
        add_form(&state, account, space, &spaces, folder, view, &csrf, language),
        language.text(i18n::TASKS_COLUMN),
        title = escape(&title),
        toggle = view_toggle(space, folder, view, language),
    );
    for &column in &shown {
        body.push_str(&format!(
            "<button type=\"button\" data-state=\"{}\" aria-pressed=\"{}\">{} <span>{}</span></button>",
            column.as_str(),
            column == current,
            language.text(column_label(column)),
            cards.iter().filter(|card| card.state == column).count(),
        ));
    }
    body.push_str("</div>");
    for &column in &shown {
        let mut held: Vec<&Card> = cards.iter().filter(|card| card.state == column).collect();
        if column == CardState::Done {
            held.sort_by_key(|card| std::cmp::Reverse(card.updated_at));
        } else {
            held.sort_by_key(|card| (std::cmp::Reverse(card.priority), card.created_at, card.rank));
        }
        let total = held.len();
        if column == CardState::Done {
            held.truncate(DONE_SHOWN);
        }
        body.push_str(&format!(
            "<section class=\"kcol{}\" data-state=\"{}\"><h2>{} <span class=\"muted\">{total}</span></h2><ul>",
            if column == current { " on" } else { "" },
            column.as_str(),
            language.text(column_label(column))
        ));
        for card in held {
            body.push_str(&card_html(store, &state, account, space, card, &shown, &query, &csrf, language));
        }
        if total == 0 {
            body.push_str(&format!("<li class=\"muted\">{}</li>", language.text(i18n::TASKS_NONE)));
        }
        body.push_str("</ul></section>");
    }
    body.push_str("</div>");
    if let Some(card) = moved {
        body.push_str(&format!(
            "<p class=\"ksaid\" role=\"status\">{} : {} → {}</p>",
            language.text(if added { i18n::TASKS_ADDED } else { i18n::TASKS_MOVED }),
            escape(&card.title),
            language.text(column_label(card.state))
        ));
    }
    body.push_str(SCRIPT);
    Some(memory_page(language, &title, &body).into_response())
}

#[derive(Deserialize)]
pub struct MoveForm {
    #[serde(default)]
    csrf: String,
    card: String,
    to: String,
}

/// Manual move of a card on the board, by the account person: allowed even if an
/// agent holds the card, which then loses its claim.
pub(crate) async fn move_card(
    Ctx(app): Ctx<App>,
    headers: HeaderMap,
    Path((space, id)): Path<(String, String)>,
    Query(filter): Query<Folder>,
    Form(form): Form<MoveForm>,
) -> Response {
    if !csrf_ok(&headers, &form.csrf) {
        return (StatusCode::FORBIDDEN, "Session expirée : rechargez la page.").into_response();
    }
    let Some(account) = current_account(&app, &headers) else {
        return Redirect::to("/").into_response();
    };
    let Some(to) = CardState::parse(&form.to).filter(|_| id == BOARD_ID) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(store) = app.memory(&account) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let now = arcula_core::now();
    let Ok(state) = store.state() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    // The card must belong to this board: the address space or one of its folders.
    let known = state.spaces.contains_key(&(account.clone(), space.clone())) && !state.is_retired(&account, &space);
    let card = match store.card(&account, &form.card, now) {
        Ok(Some(card)) if known && tree(&state, &account, &space).contains(&card.space) => card,
        Ok(_) => return StatusCode::NOT_FOUND.into_response(),
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    if store.card_move(&account, &card.id, to, Writer::Person(&account), now).is_err() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    // The task comes back: the next one appears, with the same instruction and an advanced deadline.
    if to == CardState::Done {
        crate::card_repeat::after_done(&store, &account, &card.id, now);
    }
    let card_id = enc(&card.id);
    let kept = filter.kept(filter.folder.as_deref());
    Redirect::to(&format!("/app/dashboard/{}/{BOARD_ID}?carte={card_id}{kept}#c-{card_id}", enc(&space))).into_response()
}

#[derive(Deserialize)]
pub struct AddForm {
    #[serde(default)]
    csrf: String,
    title: String,
    #[serde(default)]
    folder: String,
}

/// A card added manually from the board, in its space or one of its folders.
pub(crate) async fn add_card(
    Ctx(app): Ctx<App>,
    headers: HeaderMap,
    Path((space, id)): Path<(String, String)>,
    Query(filter): Query<Folder>,
    Form(form): Form<AddForm>,
) -> Response {
    if !csrf_ok(&headers, &form.csrf) {
        return (StatusCode::FORBIDDEN, "Session expirée : rechargez la page.").into_response();
    }
    let Some(account) = current_account(&app, &headers) else {
        return Redirect::to("/").into_response();
    };
    if id != BOARD_ID {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(store) = app.memory(&account) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Ok(state) = store.state() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let known = state.spaces.contains_key(&(account.clone(), space.clone())) && !state.is_retired(&account, &space);
    let folder = if form.folder.is_empty() { &space } else { &form.folder };
    if !known || !tree(&state, &account, &space).contains(folder) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let new = NewCard { space: folder, title: &form.title, ..NewCard::default() };
    match store.card_add(&account, &new, &account, arcula_core::now()) {
        Ok(card) => {
            let card = enc(&card);
            // The added card stays visible: the filter follows its folder.
            let kept = filter.kept(filter.folder.as_ref().map(|_| folder.as_str()));
            Redirect::to(&format!("/app/dashboard/{}/{BOARD_ID}?carte={card}&ajoutee=1{kept}#c-{card}", enc(&space))).into_response()
        }
        Err(arcula_core::Error::Invalid(_)) => {
            (StatusCode::BAD_REQUEST, Language::negotiate(&headers).text(i18n::TASKS_BAD_TITLE)).into_response()
        }
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}
