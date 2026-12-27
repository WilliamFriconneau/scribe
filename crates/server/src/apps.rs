// SPDX-License-Identifier: AGPL-3.0-only
//! Pages applicatives : un fichier `*.app.html` rangé dans un espace, affiché dans un
//! cadre isolé. La page n'a ni cookie ni réseau : elle demande ses données à la page
//! Scribe qui l'entoure, qui ne les sert que pour l'espace du fichier, avec les droits du
//! compte connecté et les mêmes règles d'écriture que les assistants.

use base64::Engine as _;
use arcula_core::{Base, FileRecord, FileStatus, KeyAuth, RowStatus};
use axum::extract::{Path, RawQuery, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Json;
use serde_json::{json, Value};

use crate::i18n::{self, Language};
use crate::site::{csrf_ok, csrf_token, current_account, escape};
use crate::App;

pub const SUFFIX: &str = ".app.html";
const MAX_BYTES: u64 = 1024 * 1024;
const MAX_UPLOAD: usize = 8_000_000;
/// Corps d'une requête de page : un fichier de 8 Mo en base64, et son enveloppe.
pub const MAX_BODY: usize = 12_000_000;
/// Refus d'un dépôt, traduits pour la personne ; le nom du fichier reste au journal.
const REFUSED_TOO_BIG: &str = "refus:depot-trop-gros";
const REFUSED_KIND: &str = "refus:genre-refuse";
const FILE_KINDS: &[&str] = &["pdf", "csv", "tsv", "txt", "ofx", "qif", "png", "jpg", "jpeg", "webp", "heic", "xlsx", "ods", "json"];
const FILES: &str = include_str!("files.html");
/// The viewer of one STL part: part of the page, so it calls nothing outside Scribe.
const STL_SCRIPT: &str = concat!("<script>", include_str!("stl_view.js"), "</script>");

/// Marque une réponse qui garde sa propre politique de sécurité (contenu isolé).
#[derive(Clone, Copy)]
pub struct Isolated;

/// Pas de réseau, pas de formulaire envoyé, origine opaque : la page ne peut rien sortir.
pub const ISOLATED_CSP: &str = "sandbox allow-scripts allow-forms; default-src 'none'; \
     script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; \
     webrtc 'block'; form-action 'none'; base-uri 'none'; frame-ancestors 'self'";

/// Le dépôt de fichiers, écrit par Scribe, peut en plus faire télécharger un fichier.
#[derive(Clone, Copy)]
pub struct Downloads;

pub fn downloads_csp() -> String {
    ISOLATED_CSP.replacen("allow-forms", "allow-forms allow-downloads", 1)
}

/// Petit client injecté dans chaque page : `await arcula.call(op, arguments)`.
const CLIENT: &str = "<script>(()=>{let n=0;const w=new Map();addEventListener('message',e=>{if(e.source!==parent)return;const p=w.get(e.data&&e.data.id);if(!p)return;w.delete(e.data.id);e.data.ok?p.ok(e.data.data):p.ko(new Error(e.data.error))});window.arcula={call(op,args){return new Promise((ok,ko)=>{const id=++n;w.set(id,{ok,ko});parent.postMessage({id,op,args:args||{}},'*')})}}})()</script>";

const BRIDGE: &str = "<script>(()=>{const f=document.getElementById('page-app');addEventListener('message',async e=>{if(e.source!==f.contentWindow)return;const m=e.data||{};let out;try{const r=await fetch(f.dataset.api,{method:'POST',credentials:'same-origin',headers:{'content-type':'application/json'},body:JSON.stringify({csrf:(document.cookie.match(/(?:^|;\\s*)arcula_csrf=([^;]+)/)||[])[1]||f.dataset.csrf,op:m.op,args:m.args})});const b=await r.json();out=r.ok?{id:m.id,ok:true,data:b}:{id:m.id,ok:false,error:b.error}}catch(_){out={id:m.id,ok:false,error:document.documentElement.lang==='en'?'Connection interrupted. Try again.':'Connexion interrompue. Réessayez.'}}f.contentWindow.postMessage(out,'*')})})()</script>";

pub struct Page {
    pub id: String,
    pub space: String,
    pub title: String,
}

fn read_title(html: &str, name: &str) -> String {
    html.split_once("<title>")
        .and_then(|(_, rest)| rest.split_once("</title>"))
        .map(|(title, _)| title.trim().to_string())
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| crate::words::label(&name.trim_end_matches(SUFFIX).replace('-', " ")))
}

fn find(app: &App, account: &str, id: &str) -> Option<(Page, String)> {
    let state = app.memory(account)?.state().ok()?;
    let file = state.files.values().find(|f| {
        f.account == account && f.id == id && f.status == FileStatus::Active && f.name.ends_with(SUFFIX) && f.size <= MAX_BYTES && !state.is_retired(account, &f.space)
    })?;
    let html = String::from_utf8(crate::files::read_blob(app, account, &file.sha256).ok()?).ok()?;
    let page = Page { id: file.id.clone(), space: file.space.clone(), title: read_title(&html, &file.name) };
    Some((page, html))
}

/// Les pages du compte, pour l'accueil des tableaux de bord.
pub fn listing(app: &App, account: &str) -> Vec<Page> {
    let ids: Vec<String> = {
        let Some(store) = app.memory(account) else { return Vec::new() };
        let Ok(state) = store.state() else { return Vec::new() };
        state.files.values().filter(|f| f.account == account && f.status == FileStatus::Active && f.name.ends_with(SUFFIX)).map(|f| f.id.clone()).collect()
    };
    let mut pages: Vec<Page> = ids.iter().filter_map(|id| find(app, account, id).map(|(page, _)| page)).collect();
    pages.sort_by(|a, b| a.title.cmp(&b.title));
    pages
}

/// La vue tableur d'une base : la même page isolée et le même pont qu'une page applicative.
const TABLE: &str = include_str!("table.html");

fn host(language: Language, title: &str, back: (&str, &str), extra: &str, content: &str, api: &str, csrf: &str) -> Response {
    let (shown, back_url, back_label) = (escape(title), back.0, back.1);
    let body = format!(
        "<p class=\"crumbs page-bar\"><a href=\"{back_url}\">‹ {back_label}</a> <span>{shown}</span>{extra}</p><iframe id=\"page-app\" class=\"page-app\" title=\"{shown}\" sandbox=\"allow-scripts allow-forms allow-downloads\" src=\"{content}\" data-api=\"{api}\" data-csrf=\"{}\"></iframe>{BRIDGE}",
        escape(csrf)
    );
    crate::site::localized_page(language, title, &body, false)
}

fn isolated(html: String) -> Response {
    let mut response = ([(header::CACHE_CONTROL, "no-store")], Html(html)).into_response();
    response.extensions_mut().insert(Isolated);
    response
}

fn live_base(app: &App, account: &str, space: &str, id: &str, language: Language) -> Option<Base> {
    let store = app.memory(account)?;
    let state = store.state().ok()?;
    let found = state.live_bases(account).find(|b| b.space == space && b.id == id && !state.is_retired(account, space)).cloned();
    found.or_else(|| {
        let tasks = crate::card_table::tables(&store, &state, account, |_| true, language).ok()?;
        tasks.into_iter().find(|b| b.space == space && b.id == id)
    })
}

fn no_base(language: Language) -> Response {
    let title = language.text(i18n::TABLE_NOT_FOUND_TITLE);
    let detail = language.text(i18n::TABLE_NOT_FOUND_DETAIL);
    let backlink = language.text(i18n::BACK_TO_TABLES);
    let body = format!("<h1>{title}</h1><p>{detail}</p><p><a href=\"/app/bases\">{backlink}</a></p>");
    (StatusCode::NOT_FOUND, crate::site::memory_page(language, title, &body)).into_response()
}

pub async fn table_page(State(app): State<App>, headers: HeaderMap, Path((space, id)): Path<(String, String)>) -> Response {
    let language = Language::negotiate(&headers);
    let Some(account) = current_account(&app, &headers) else { return Redirect::to("/").into_response() };
    let Some(base) = live_base(&app, &account, &space, &id, language) else { return no_base(language) };
    let url = format!("/app/base/{}/{}", escape(&base.space), escape(&base.id));
    let export_label = language.text(i18n::TABLE_EXPORT_CSV);
    let export = format!(" <a href=\"{url}/export.csv\" download>{export_label}</a>");
    let board = if base.is_view {
        format!(" <a href=\"/app/dashboard/{}/taches\">{}</a>", escape(&base.space), language.text(i18n::TASKS_BOARD_LINK))
    } else {
        String::new()
    };
    host(language, &base.name, ("/app/bases", language.text(i18n::TABLES)), &format!("{board}{export}"), &format!("{url}/grille"), &format!("{url}/api"), &csrf_token(&headers))
}

pub async fn table_content(State(app): State<App>, headers: HeaderMap, Path((space, id)): Path<(String, String)>) -> Response {
    let language = Language::negotiate(&headers);
    let Some(account) = current_account(&app, &headers) else { return no_base(language) };
    let Some(base) = live_base(&app, &account, &space, &id, language) else { return no_base(language) };
    let columns: Vec<Value> = base.columns.iter().map(|c| json!({ "name": c.name, "label": crate::words::label(&c.name), "kind": c.kind, "required": c.required })).collect();
    // « < » échappé : un nom de colonne ne peut pas fermer la balise script.
    let meta = json!({ "columns": columns, "readonly": base.is_view }).to_string().replace('<', "\\u003c");
    // Page isolée : la police de l'app voyage avec elle, aucune requête possible.
    let font = base64::engine::general_purpose::STANDARD.encode(include_bytes!("../assets/geist.woff2"));
    let html = TABLE.replace("@@lang@@", language.code()).replace("@@font@@", &font);
    let mut response = isolated(html.replacen("<head>", &format!("<head>{CLIENT}<script>const TABLE={meta}</script>"), 1));
    language.set_headers(response.headers_mut());
    response
}

pub async fn table_api(State(app): State<App>, headers: HeaderMap, Path((space, id)): Path<(String, String)>, Json(mut request): Json<Value>) -> Response {
    let language = Language::negotiate(&headers);
    let refuse = |status: StatusCode, text: &str| (status, Json(json!({ "error": text }))).into_response();
    if !csrf_ok(&headers, request["csrf"].as_str().unwrap_or("")) {
        eprintln!("apps: refus table_api /app/{space}/{id} : csrf absent ou different");
        return refuse(StatusCode::FORBIDDEN, language.text(i18n::TABLE_SESSION_EXPIRED));
    }
    let Some(account) = current_account(&app, &headers) else {
        eprintln!("apps: refus table_api /app/{space}/{id} : session inconnue");
        return refuse(StatusCode::FORBIDDEN, language.text(i18n::TABLE_SESSION_EXPIRED))
    };
    let Some(base) = live_base(&app, &account, &space, &id, language) else { return refuse(StatusCode::NOT_FOUND, language.text(i18n::TABLE_NOT_FOUND)) };
    let op = request["op"].as_str().unwrap_or("").to_string();
    let mut args = request["args"].take();
    if !args.is_object() || !["rows", "add", "update", "retire", "files", "file"].contains(&op.as_str()) {
        return refuse(StatusCode::BAD_REQUEST, language.text(i18n::TABLE_UNKNOWN_OPERATION));
    }
    // La grille n'agit que sur sa base.
    args["base"] = json!(base.id);
    // Une table calculée se lit d'un coup et ne s'écrit pas.
    if base.is_view {
        if op != "rows" {
            return refuse(StatusCode::BAD_REQUEST, language.text(i18n::TABLE_UNKNOWN_OPERATION));
        }
        let items: Vec<_> = base.active_rows().collect();
        return Json(json!({ "items": items, "next_cursor": null })).into_response();
    }
    if (op == "update" || op == "retire") && !base.active_rows().any(|row| args["row"] == json!(row.id)) {
        return refuse(StatusCode::BAD_REQUEST, language.text(i18n::TABLE_ROW_CHANGED));
    }
    // Ce que la personne saisit est signé de son compte.
    let mut auth = KeyAuth::local(&account);
    auth.name = account.clone();
    answer(language, operate(&app, &auth, &space, &op, &args))
}

fn csv_field(text: &str) -> String {
    format!("\"{}\"", arcula_core::csv_safe_cell(text).replace('"', "\"\""))
}

pub async fn table_export(State(app): State<App>, headers: HeaderMap, Path((space, id)): Path<(String, String)>) -> Response {
    let language = Language::negotiate(&headers);
    let Some(account) = current_account(&app, &headers) else { return Redirect::to("/").into_response() };
    let Some(base) = live_base(&app, &account, &space, &id, language) else { return no_base(language) };
    let line = |cells: Vec<String>| cells.iter().map(|c| csv_field(c)).collect::<Vec<_>>().join(";") + "\r\n";
    let mut csv = String::from("\u{feff}") + &line(base.columns.iter().map(|c| c.name.clone()).collect());
    for row in base.active_rows() {
        csv += &line(base.columns.iter().map(|c| row.values.get(&c.name).map_or_else(String::new, arcula_core::cell_text)).collect());
    }
    let name: String = base.name.chars().map(|c| if c == 'â' { 'a' } else if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    ([(header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()), (header::CACHE_CONTROL, "no-store".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}.csv\""))], csv).into_response()
}

fn answer(language: Language, done: Result<Value, String>) -> Response {
    match done {
        Ok(done) => Json(done).into_response(),
        Err(detail) => {
            eprintln!("arcula: page, opération refusée : {detail}");
            // Un dépôt refusé dit pourquoi : le fichier est trop gros, ou son genre n'est pas
            // accepté. Le détail technique (le nom du fichier) reste au journal.
            let error = if detail.starts_with(REFUSED_TOO_BIG) {
                language.text(i18n::FILE_TOO_BIG)
            } else if detail.starts_with(REFUSED_KIND) {
                language.text(i18n::FILE_KIND_REFUSED)
            } else {
                language.text(i18n::TABLE_SAVE_FAILED)
            };
            (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response()
        }
    }
}

/// Les pages et tableaux de bord ne sont pas des fichiers déposés : on ne les retire pas d'ici.
fn is_page(name: &str) -> bool {
    name.ends_with(SUFFIX) || name.ends_with(".dashboard.json")
}

fn live_space(app: &App, account: &str, space: &str) -> bool {
    let Some(state) = app.memory(account).and_then(|s| s.state().ok()) else { return false };
    state.spaces.contains_key(&(account.to_string(), space.to_string())) && !state.is_retired(account, space)
}

fn no_space(language: Language) -> Response {
    let title = language.text(i18n::FILES_SPACE_NOT_FOUND);
    let back = language.text(i18n::FILES_BACK);
    let body = format!("<h1>{title}</h1><p><a href=\"/app/files\">{back}</a></p>");
    (
        StatusCode::NOT_FOUND,
        crate::site::localized_page(language, title, &body, true),
    )
        .into_response()
}

pub async fn files_list(State(app): State<App>, headers: HeaderMap) -> Response {
    let language = Language::negotiate(&headers);
    let Some(account) = current_account(&app, &headers) else {
        return Redirect::to("/").into_response();
    };
    let Some(state) = app.memory(&account).and_then(|store| store.state().ok()) else {
        return no_space(language);
    };
    let title = language.text(i18n::FILES);
    let intro = language.text(i18n::FILES_INTRO);
    let mut body = format!("<h1>{title}</h1><p class=\"muted\">{intro}</p><ul>");
    for (_, space) in state
        .spaces
        .keys()
        .filter(|(owner, space)| owner == &account && !state.is_retired(&account, space))
    {
        let count = state
            .files
            .values()
            .filter(|file| {
                file.account == account
                    && &file.space == space
                    && file.status == FileStatus::Active
                    && !is_page(&file.name)
            })
            .count();
        let label = match language {
            Language::French if count <= 1 => i18n::FILE_COUNT,
            Language::English if count == 1 => i18n::FILE_COUNT,
            _ => i18n::FILE_COUNT_PLURAL,
        };
        let count_label = language.format(label, &[("count", &count.to_string())]);
        body += &format!(
            "<li><a href=\"/app/files/{}\">{}</a> <span class=\"muted\">{count_label}</span></li>",
            escape(space),
            escape(&crate::words::label(space)),
        );
    }
    body += "</ul>";
    crate::site::localized_page(language, title, &body, true)
}

pub async fn files_page(
    State(app): State<App>,
    headers: HeaderMap,
    Path(space): Path<String>,
    axum::extract::Query(wanted): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    let language = Language::negotiate(&headers);
    let Some(account) = current_account(&app, &headers) else {
        return Redirect::to("/").into_response();
    };
    if !live_space(&app, &account, &space) {
        return no_space(language);
    }
    let url = format!("/app/files/{}", escape(&space));
    // One file asked for: it is shown alone, on an ordinary Scribe page.
    if let Some(file) = wanted.get("fichier").and_then(|id| one_file(&app, &account, &space, id)) {
        let confirm = wanted.contains_key("retirer");
        let table = wanted.get("vue").is_some_and(|view| view == "table");
        return file_alone(&app, &account, &file, confirm, table, &csrf_token(&headers), language);
    }
    host(
        language,
        &crate::words::label(&space),
        (&format!("/app/explorer/{}", crate::ui::enc(&space)), language.text(i18n::EXPLORER)),
        "",
        &format!("{url}/depot"),
        &format!("{url}/api"),
        &csrf_token(&headers),
    )
}

/// An active file of this folder, never an application page.
fn one_file(app: &App, account: &str, space: &str, id: &str) -> Option<FileRecord> {
    let state = app.memory(account)?.state().ok()?;
    let file = state.files.values().find(|file| file.id == id)?;
    (file.account == account && file.space == space && file.status == FileStatus::Active && !is_page(&file.name))
        .then(|| file.clone())
}

fn extension_of(name: &str) -> String {
    name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_uppercase()).unwrap_or_default()
}

/// Image types a browser can show from the original without running anything.
fn inline_image(extension: &str) -> Option<&'static str> {
    match extension {
        "PNG" => Some("image/png"),
        "JPG" | "JPEG" => Some("image/jpeg"),
        "WEBP" => Some("image/webp"),
        "GIF" => Some("image/gif"),
        _ => None,
    }
}

/// Largest text file read into the page, and the number of its lines shown.
const TEXT_PREVIEW: u64 = 200_000;
const TEXT_LINES: usize = 200;

/// Largest JSON file opened as a tree or a table, and the bounds of what is drawn.
const JSON_MAX: u64 = 2 * 1024 * 1024;
const JSON_NODES: usize = 1_500;
const JSON_DEPTH: usize = 8;
const JSON_TEXT: usize = 160;
const JSON_ROWS: usize = 200;
const JSON_COLUMNS: usize = 8;

fn is_json_view(name: &str, size: u64) -> bool {
    extension_of(name) == "JSON" && size <= JSON_MAX
}

/// Largest report opened in place: above it the original stays whole and downloadable.
pub const REPORT_MAX: u64 = 20 * 1024 * 1024;

/// An HTML file by its name, whether or not it is an application page.
fn is_html_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".html") || lower.ends_with(".htm")
}

/// A report: an HTML file that is not an application page, under the limit.
pub fn is_report(name: &str, size: u64) -> bool {
    is_html_name(name) && !name.to_ascii_lowercase().ends_with(SUFFIX) && size <= REPORT_MAX
}

const FILE_CSS: &str = r#"<style>
  .fx-back { display: inline-flex; align-items: center; min-height: 44px; }
  .fx h1 { overflow-wrap: anywhere; margin: .2rem 0; }
  .fx-view { display: flex; justify-content: center; margin: 1rem 0; padding: .75rem; border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); }
  .fx-view img { display: block; max-width: 100%; max-height: 70vh; height: auto; width: auto; }
  .fx-view pre { width: 100%; max-height: 70vh; overflow: auto; margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; }
  .fx-view p { margin: 2rem 0; color: var(--muted); text-align: center; }
  .fx-view.fx-report { display: block; padding: 0; overflow: hidden; }
  .fx-report iframe { display: block; width: 100%; height: clamp(20rem, 45vh, 30rem); margin: 0; border: 0; background: var(--surface); }
  .fx-acts { display: flex; flex-wrap: wrap; gap: .6rem; align-items: center; }
  .fx-acts .btn, .fx-acts button { min-height: 44px; margin: 0; display: inline-flex; align-items: center; }
  .fx-acts form { margin: 0; }
  .fx-view.fx-3d { display: block; padding: 0; overflow: hidden; --part: #8c7fc4; }
  @media (prefers-color-scheme: dark) { .fx-view.fx-3d { --part: #b7a6ee; } }
  .fx-3d [hidden], .fx-3d [data-state][hidden] { display: none; }
  .fx-3d canvas { display: block; width: 100%; height: min(56vh, 30rem); min-height: 16rem; touch-action: none; cursor: grab; }
  .fx-3d canvas:focus-visible { outline: 2px solid var(--accent); outline-offset: -3px; }
  .fx-3d [data-state], .fx-3d noscript p { display: flex; flex-direction: column; align-items: center; justify-content: center; gap: .6rem; min-height: min(56vh, 30rem); margin: 0; padding: 1.25rem; text-align: center; }
  .fx-3d [data-state] p { margin: 0; max-width: 28rem; }
  .fx-3d progress { appearance: none; -webkit-appearance: none; width: min(14rem, 100%); height: .5rem; border: 0; border-radius: 999px; overflow: hidden; background: color-mix(in srgb, var(--accent) 22%, transparent); }
  .fx-3d progress::-webkit-progress-bar { background: transparent; }
  .fx-3d progress::-webkit-progress-value { background: var(--accent); }
  .fx-3d progress::-moz-progress-bar { background: var(--accent); }
  .fx-tools { display: flex; flex-wrap: wrap; gap: .5rem; align-items: center; padding: .6rem; border-top: 1px solid var(--line); }
  .fx-tools button { min-width: 44px; min-height: 44px; margin: 0; }
  .fx-tools span { margin-left: auto; color: var(--muted); font-size: .875rem; }
  .fx-view.fx-3d.fx-full { position: fixed; inset: 0; z-index: 1000; max-width: none; margin: 0; border: 0; border-radius: 0; }
  .fx-full [data-stl] { display: flex; flex-direction: column; height: 100%; padding-bottom: env(safe-area-inset-bottom); box-sizing: border-box; }
  .fx-full canvas { flex: 1; height: auto; min-height: 0; }
  .fx-view.fx-json { display: block; padding: .8rem; }
  .fx-json-tabs { display: inline-flex; flex-wrap: wrap; margin: 0 0 .7rem; border: 1px solid var(--line); border-radius: 999px; overflow: hidden; }
  .fx-json-tabs a { display: inline-flex; align-items: center; min-height: 40px; padding: 0 .9rem; color: var(--ink); text-decoration: none; }
  .fx-json-tabs a[aria-current="page"] { background: var(--md-secondary-container); color: var(--md-on-primary-container); font-weight: 650; }
  .fx-json-tree, .fx-json-tree ul { list-style: none; margin: 0; padding-left: 1.1rem; }
  .fx-json-tree { padding-left: 0; }
  .fx-json-tree li { padding: .18rem 0; overflow-wrap: anywhere; }
  .fx-json-tree details { margin: 0; }
  .fx-json-tree summary { cursor: pointer; min-height: 28px; overflow-wrap: anywhere; }
  .fx-json-key { font-weight: 650; }
  .fx-json-key::after { content: " : "; font-weight: 400; color: var(--muted); }
  .fx-json-cal { color: var(--muted); font-size: .875rem; }
  .fx-json-val { overflow-wrap: anywhere; }
  .fx-json-val.num { font-variant-numeric: tabular-nums; }
  .fx-json-val.str { color: var(--muted); }
  .fx-view .fx-json-more, .fx-view .fx-json-path { margin: 0 0 .5rem; color: var(--muted); font-size: .875rem; text-align: left; overflow-wrap: anywhere; }
  .fx-view .fx-json-table .fx-json-more { margin-top: .4rem; }
  .fx-json-table { width: 100%; }
  .fx-json-table table { width: 100%; border-collapse: collapse; table-layout: fixed; }
  .fx-json-table th, .fx-json-table td { padding: .45rem .5rem; border-bottom: 1px solid var(--line); text-align: left; vertical-align: top; overflow-wrap: anywhere; word-break: break-word; }
  .fx-json-table th { color: var(--muted); font-weight: 650; }
  .fx-json-table th.num, .fx-json-table td.num { text-align: right; font-variant-numeric: tabular-nums; }
  .fx-json-table td.fx-json-empty { color: var(--muted); }
  @media (width <= 40rem) {
    .fx-json-table table, .fx-json-table tbody, .fx-json-table tr, .fx-json-table td { display: block; width: 100%; box-sizing: border-box; }
    .fx-json-table thead { display: none; }
    .fx-json-table tr { margin: 0 0 .6rem; padding: .4rem .6rem; border: 1px solid var(--line); border-radius: 10px; }
    .fx-json-table td { display: grid; grid-template-columns: minmax(5rem, 35%) minmax(0, 1fr); gap: .5rem; border: 0; padding: .2rem 0; text-align: left; }
    .fx-json-table td::before { content: attr(data-label); color: var(--muted); font-weight: 650; overflow-wrap: anywhere; }
    .fx-json-table td.num { text-align: left; }
    .fx-json-table td.fx-json-empty { display: none; }
  }
</style>"#;

fn file_alone(app: &App, account: &str, file: &FileRecord, confirm: bool, table: bool, token: &str, language: Language) -> Response {
    let say = |french: &'static str, english: &'static str| match language {
        Language::French => french,
        Language::English => english,
    };
    let base = format!("/app/files/{}", crate::ui::enc(&file.space));
    let id = crate::ui::enc(&file.id);
    let extension = extension_of(&file.name);
    let name = escape(&file.name);
    let solid = matches!(extension.as_str(), "STL" | "3MF");
    let report = is_report(&file.name, file.size);
    let json = extension == "JSON";
    let preview = if solid {
        stl_view(&format!("{base}/telecharger?fichier={id}"), file.size, language)
    } else if report {
        // Cadre isolé, sans pont : ni cookie, ni donnée de Scribe, ni réseau.
        format!(
            "<iframe class=\"fx-report\" title=\"{name}\" sandbox=\"allow-scripts\" referrerpolicy=\"no-referrer\" loading=\"lazy\" src=\"{base}/rapport?fichier={id}\"></iframe>"
        )
    } else if json {
        json_view(file, app, account, table, &base, &id, language)
    } else if inline_image(&extension).is_some() {
        format!("<img src=\"{base}/telecharger?fichier={id}&amp;voir=1\" alt=\"{name}\">")
    } else if let Some(picture) = crate::derive::picture(file, &extension) {
        picture
    } else if let Some(text) = ["TXT", "MD", "CSV", "TSV", "OFX", "QIF"]
        .contains(&extension.as_str())
        .then_some(())
        .filter(|_| file.size <= TEXT_PREVIEW)
        .and_then(|_| crate::files::read_blob(app, account, &file.sha256).ok())
    {
        let text = String::from_utf8_lossy(&text);
        let lines: Vec<&str> = text.lines().take(TEXT_LINES).collect();
        format!("<pre>{}</pre>", escape(&lines.join("\n")))
    } else if is_html_name(&file.name) {
        format!(
            "<p>{}</p>",
            say(
                "Rapport trop lourd pour l’aperçu (20 Mo au plus)\u{a0}: téléchargez-le.",
                "Report too large for the preview (20 MB at most): download it.",
            )
        )
    } else {
        format!("<p>{}</p>", say("Pas d’aperçu pour ce type\u{a0}: téléchargez-le.", "No preview for this type: download it."))
    };
    let actions = if confirm {
        format!(
            "<p><strong>{}</strong><br>{}</p><div class=\"fx-acts\"><form method=\"post\" action=\"{base}/retirer\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><input type=\"hidden\" name=\"fichier\" value=\"{}\"><button class=\"danger\">{}</button></form><a class=\"btn quiet\" href=\"{base}?fichier={id}\">{}</a></div>",
            say("Retirer ce fichier\u{a0}?", "Remove this file?"),
            say(
                "Il disparaîtra de Scribe et vous ne pourrez pas le faire revenir vous-même. Il n’est pas effacé du serveur.",
                "It will disappear from Scribe and you cannot bring it back yourself. It is not erased from the server.",
            ),
            escape(token),
            escape(&file.id),
            say("Confirmer le retrait", "Confirm removal"),
            say("Annuler", "Cancel"),
        )
    } else {
        format!(
            "<div class=\"fx-acts\"><a class=\"btn\" href=\"{base}/telecharger?fichier={id}\" download>{}</a><a class=\"btn quiet\" href=\"{base}?fichier={id}&amp;retirer=1\">{}</a></div>",
            say("Télécharger", "Download"),
            say("Retirer", "Remove"),
        )
    };
    let body = format!(
        "{FILE_CSS}<div class=\"fx\"><a class=\"fx-back\" href=\"/app/explorer/{}\">‹ {}</a><h1>{name}</h1><p class=\"muted\">{} · {} · {}</p><div class=\"fx-view{}\">{preview}</div>{actions}</div>{}",
        crate::ui::enc(&file.space),
        escape(language.text(i18n::EXPLORER)),
        escape(&crate::words::label(&file.space)),
        crate::explorer::bytes_label(file.size, language),
        crate::site::page_date(file.created_at, language),
        if solid { " fx-3d" } else if report { " fx-report" } else if json { " fx-json" } else { "" },
        if solid { STL_SCRIPT } else { "" },
    );
    let mut response = crate::site::localized_page(language, &file.name, &body, true);
    response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response
}

/// A JSON file read as an escaped tree, or as the first array of objects found in it.
/// Nothing in the file is executed; an unreadable or too-heavy file keeps its original.
fn json_view(file: &FileRecord, app: &App, account: &str, table: bool, base: &str, id: &str, language: Language) -> String {
    let say = |french: &'static str, english: &'static str| match language {
        Language::French => french,
        Language::English => english,
    };
    if !is_json_view(&file.name, file.size) {
        return format!(
            "<p>{}</p>",
            say(
                "JSON trop lourd pour l’aperçu (2 Mo au plus)\u{a0}: téléchargez-le.",
                "JSON too large for the preview (2 MB at most): download it.",
            )
        );
    }
    let parsed = crate::files::read_blob(app, account, &file.sha256).ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let Some(value) = parsed else {
        return format!(
            "<p>{}</p>",
            say(
                "Ce fichier n’est pas un JSON lisible. L’original n’a pas été modifié\u{a0}: vous pouvez le télécharger.",
                "This file is not readable JSON. The original was not changed: you can download it.",
            )
        );
    };
    let tree_href = format!("{base}?fichier={id}");
    let table_href = format!("{base}?fichier={id}&vue=table");
    let tab = |label: &str, href: &str, active: bool| {
        format!(
            r#"<a href="{}"{}>{}</a>"#,
            escape(href),
            if active { r#" aria-current="page""# } else { "" },
            escape(label),
        )
    };
    let tabs = format!(
        r#"<nav class="fx-json-tabs" aria-label="{}">{}{}</nav>"#,
        escape(say("Vue du fichier JSON", "JSON file view")),
        tab(say("Arbre", "Tree"), &tree_href, !table),
        tab(say("Table", "Table"), &table_href, table),
    );
    if table {
        match json_first_table(&value) {
            Some((path, rows)) => format!("{tabs}{}", json_table(&path, rows, language)),
            None => format!(
                "{tabs}<p>{}</p>",
                say(
                    "Ce JSON ne contient pas de tableau d’objets à afficher. L’arbre montre tout le fichier.",
                    "This JSON has no array of objects to show. The tree shows the whole file.",
                )
            ),
        }
    } else {
        let mut html = String::new();
        let mut nodes = 0usize;
        let mut limited = false;
        match &value {
            Value::Object(map) if !map.is_empty() => {
                html.push_str(r#"<ul class="fx-json-tree">"#);
                for (key, child) in map {
                    json_node(Some(key), child, 1, &mut nodes, &mut limited, language, &mut html);
                }
                html.push_str("</ul>");
            }
            Value::Array(items) if !items.is_empty() => {
                html.push_str(r#"<ul class="fx-json-tree">"#);
                for (index, child) in items.iter().enumerate() {
                    json_node(Some(&index.to_string()), child, 1, &mut nodes, &mut limited, language, &mut html);
                }
                html.push_str("</ul>");
            }
            _ => {
                html.push_str(&format!(r#"<p class="fx-json-val {}">{}</p>"#, json_class(&value), escape(&json_scalar(&value, language, true))));
            }
        }
        if limited {
            html.push_str(&format!(
                r#"<p class="fx-json-more">{}</p>"#,
                escape(say(
                    "Aperçu tronqué ; l’original reste téléchargeable.",
                    "Preview shortened; the original stays downloadable.",
                )),
            ));
        }
        format!("{tabs}{html}")
    }
}

fn json_scalar(value: &Value, language: Language, quoted: bool) -> String {
    let short = |text: &str| {
        let mut taken: String = text.chars().take(JSON_TEXT).collect();
        if text.chars().count() > JSON_TEXT {
            taken.push('…');
        }
        taken
    };
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => if quoted { format!("\"{}\"", short(text)) } else { short(text) },
        Value::Array(items) => json_count(language, items.len(), "élément", "éléments", "item", "items"),
        Value::Object(map) => json_count(language, map.len(), "champ", "champs", "field", "fields"),
    }
}

fn json_class(value: &Value) -> &'static str {
    match value {
        Value::Number(_) => "num",
        Value::String(_) => "str",
        _ => "other",
    }
}

fn json_count(language: Language, count: usize, fr_one: &str, fr_many: &str, en_one: &str, en_many: &str) -> String {
    match language {
        Language::French if count <= 1 => format!("{count} {fr_one}"),
        Language::French => format!("{count} {fr_many}"),
        Language::English if count == 1 => format!("{count} {en_one}"),
        Language::English => format!("{count} {en_many}"),
    }
}

fn json_summary(value: &Value, language: Language) -> String {
    match value {
        Value::Array(items) => json_count(language, items.len(), "élément", "éléments", "item", "items"),
        Value::Object(map) => json_count(language, map.len(), "champ", "champs", "field", "fields"),
        _ => String::new(),
    }
}

fn json_node(
    key: Option<&str>,
    value: &Value,
    depth: usize,
    nodes: &mut usize,
    limited: &mut bool,
    language: Language,
    html: &mut String,
) {
    if *nodes >= JSON_NODES {
        *limited = true;
        return;
    }
    *nodes += 1;
    let label = key.map(|key| format!(r#"<span class="fx-json-key">{}</span>"#, escape(key))).unwrap_or_default();
    let container = match value {
        Value::Object(map) if !map.is_empty() => Some(map.len()),
        Value::Array(items) if !items.is_empty() => Some(items.len()),
        _ => None,
    };
    if let Some(size) = container {
        if depth > JSON_DEPTH {
            *limited = true;
            html.push_str(&format!(
                r#"<li>{label}<span class="fx-json-cal">{}</span></li>"#,
                escape(&json_count(language, size, "élément", "éléments", "item", "items")),
            ));
            return;
        }
        let open = if depth <= 2 { " open" } else { "" };
        html.push_str(&format!(
            r#"<li><details{open}><summary>{label}<span class="fx-json-cal">{}</span></summary><ul>"#,
            escape(&json_summary(value, language)),
        ));
        match value {
            Value::Object(map) => {
                for (child_key, child) in map {
                    json_node(Some(child_key), child, depth + 1, nodes, limited, language, html);
                    if *limited && *nodes >= JSON_NODES { break; }
                }
            }
            Value::Array(items) => {
                for (index, child) in items.iter().enumerate() {
                    json_node(Some(&index.to_string()), child, depth + 1, nodes, limited, language, html);
                    if *limited && *nodes >= JSON_NODES { break; }
                }
            }
            _ => {}
        }
        html.push_str("</ul></details></li>");
    } else {
        let text = match value {
            Value::Object(_) => "{}".to_string(),
            Value::Array(_) => "[]".to_string(),
            other => json_scalar(other, language, true),
        };
        html.push_str(&format!(
            r#"<li>{label}<span class="fx-json-val {}">{}</span></li>"#,
            json_class(value),
            escape(&text),
        ));
    }
}

/// The first non-empty array whose elements are all objects.
fn json_first_table(value: &Value) -> Option<(Vec<String>, &Vec<Value>)> {
    fn walk<'a>(value: &'a Value, path: &mut Vec<String>) -> Option<(Vec<String>, &'a Vec<Value>)> {
        match value {
            Value::Array(items) if !items.is_empty() && items.iter().all(Value::is_object) => {
                Some((path.clone(), items))
            }
            Value::Object(map) => {
                for (key, child) in map {
                    path.push(key.clone());
                    if let Some(found) = walk(child, path) { return Some(found); }
                    path.pop();
                }
                None
            }
            Value::Array(items) => {
                for (index, child) in items.iter().enumerate() {
                    path.push(index.to_string());
                    if let Some(found) = walk(child, path) { return Some(found); }
                    path.pop();
                }
                None
            }
            _ => None,
        }
    }
    walk(value, &mut Vec::new())
}

fn json_table(path: &[String], rows: &[Value], language: Language) -> String {
    let mut all_columns: Vec<String> = Vec::new();
    for row in rows {
        if let Some(map) = row.as_object() {
            for key in map.keys() {
                if !all_columns.contains(key) {
                    all_columns.push(key.clone());
                }
            }
        }
    }
    let columns: Vec<&String> = all_columns.iter().take(JSON_COLUMNS).collect();
    let mut html = String::from(r#"<div class="fx-json-table">"#);
    if !path.is_empty() {
        html.push_str(&format!(
            r#"<p class="fx-json-path">{}</p>"#,
            escape(&path.join(" › ")),
        ));
    }
    html.push_str("<table><thead><tr>");
    for column in &columns {
        let numeric = rows.iter().filter_map(|row| row.as_object()?.get(column.as_str())).any(|value| value.is_number());
        html.push_str(&format!(
            r#"<th{}>{}</th>"#,
            if numeric { r#" class="num""# } else { "" },
            escape(column),
        ));
    }
    html.push_str("</tr></thead><tbody>");
    for row in rows.iter().take(JSON_ROWS) {
        let Some(map) = row.as_object() else { continue };
        html.push_str("<tr>");
        for column in &columns {
            match map.get(column.as_str()) {
                Some(value) => {
                    let numeric = if value.is_number() { r#" class="num""# } else { "" };
                    html.push_str(&format!(
                        r#"<td data-label="{}"{}>{}</td>"#,
                        escape(column),
                        numeric,
                        escape(&json_scalar(value, language, false)),
                    ));
                }
                None => html.push_str(&format!(
                    r#"<td data-label="{}" class="fx-json-empty">—</td>"#,
                    escape(column),
                )),
            }
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table>");
    if rows.len() > JSON_ROWS {
        html.push_str(&format!(
            r#"<p class="fx-json-more">{}</p>"#,
            escape(&match language {
                Language::French => format!("{} premières lignes sur {}.", JSON_ROWS, rows.len()),
                Language::English => format!("First {} rows of {}.", JSON_ROWS, rows.len()),
            }),
        ));
    }
    if all_columns.len() > columns.len() {
        html.push_str(&format!(
            r#"<p class="fx-json-more">{}</p>"#,
            escape(&match language {
                Language::French => format!("{} premières colonnes sur {}.", columns.len(), all_columns.len()),
                Language::English => format!("First {} columns of {}.", columns.len(), all_columns.len()),
            }),
        ));
    }
    html.push_str("</div>");
    html
}

/// The frame of the 3D view: every sentence is written here, the script only chooses which to show.
fn stl_view(source: &str, size: u64, language: Language) -> String {
    let say = |french: &'static str, english: &'static str| match language {
        Language::French => french,
        Language::English => english,
    };
    // Le nombre et son unité restent sur la même ligne.
    let weight = crate::explorer::bytes_label(size, language).replace(' ', "\u{a0}");
    format!(
        concat!(
            "<div data-stl=\"{source}\" data-size=\"{size}\">",
            "<div data-state=\"loading\" role=\"status\" hidden><p><strong>{opening}</strong></p><progress max=\"1\" value=\"0\" aria-label=\"{opening}\"></progress><p class=\"muted fx-amount\"></p></div>",
            "<div data-state=\"large\" hidden><p><strong>{large}</strong></p><p>{slow}</p><button type=\"button\" class=\"secondary\" data-anyway>{anyway}</button></div>",
            "<div data-state=\"heavy\" role=\"alert\" hidden><p><strong>{heavy}</strong></p><p>{kept}</p></div>",
            "<div data-state=\"unreadable\" role=\"alert\" hidden><p><strong>{cannot}</strong></p><p>{broken}</p></div>",
            "<div data-state=\"network\" role=\"alert\" hidden><p><strong>{cannot}</strong></p><p>{lost}</p><button type=\"button\" class=\"secondary\" data-again>{again}</button></div>",
            "<div data-state=\"webgl\" role=\"alert\" hidden><p><strong>{cannot}</strong></p><p>{nowebgl}</p></div>",
            "<canvas tabindex=\"0\" role=\"img\" aria-label=\"{label}\" hidden></canvas>",
            "<div class=\"fx-tools\" hidden><button type=\"button\" class=\"secondary\" data-act=\"-\" aria-label=\"{out}\">−</button><button type=\"button\" class=\"secondary\" data-act=\"+\" aria-label=\"{closer}\">+</button><button type=\"button\" class=\"secondary\" data-act=\"reset\">{reset}</button><button type=\"button\" class=\"secondary\" data-full=\"{full}\" data-leave=\"{leave}\">{full}</button><span>{drag}</span></div>",
            "<noscript><p>{noscript}</p></noscript></div>",
        ),
        source = source,
        size = size,
        opening = say("Ouverture de la pièce…", "Opening the part…"),
        large = match language {
            Language::French => format!("Grosse pièce\u{a0}: {weight}."),
            Language::English => format!("Large part: {weight}."),
        },
        slow = say("L’afficher peut ralentir cet appareil et consommer des données.", "Showing it may slow this device down and use data."),
        anyway = say("Afficher quand même", "Show it anyway"),
        heavy = say("Fichier trop lourd pour l’aperçu.", "File too heavy for the preview."),
        kept = say("Il n’a pas été modifié\u{a0}: vous pouvez le télécharger.", "It was not changed: you can download it."),
        cannot = say("Impossible d’afficher cette pièce.", "This part cannot be shown."),
        broken = say("Le fichier semble abîmé ou incomplet. Il n’a pas été modifié\u{a0}: vous pouvez le télécharger.", "The file looks damaged or incomplete. It was not changed: you can download it."),
        lost = say("Le chargement s’est interrompu.", "Loading stopped before the end."),
        again = say("Réessayer", "Try again"),
        nowebgl = say("Ce navigateur ne sait pas dessiner en 3D. Téléchargez le fichier.", "This browser cannot draw in 3D. Download the file."),
        label = say("Pièce en 3D. Flèches pour tourner, plus et moins pour zoomer.", "3D part. Arrow keys to turn, plus and minus to zoom."),
        out = say("Éloigner", "Zoom out"),
        closer = say("Rapprocher", "Zoom in"),
        reset = say("Recentrer", "Reset view"),
        drag = say("Glisser pour tourner", "Drag to turn"),
        full = say("Plein écran", "Full screen"),
        leave = say("Quitter le plein écran", "Exit full screen"),
        noscript = say("Pas d’aperçu 3D sans JavaScript\u{a0}: téléchargez le fichier.", "No 3D preview without JavaScript: download the file."),
    )
}

/// The file itself: saved as a download, or shown in place for the few image types.
pub async fn files_download(
    State(app): State<App>,
    headers: HeaderMap,
    Path(space): Path<String>,
    axum::extract::Query(wanted): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    let language = Language::negotiate(&headers);
    let Some(account) = current_account(&app, &headers) else {
        return Redirect::to("/").into_response();
    };
    let found = live_space(&app, &account, &space)
        .then(|| wanted.get("fichier").and_then(|id| one_file(&app, &account, &space, id)))
        .flatten();
    let Some(file) = found else { return no_space(language) };
    let Ok(bytes) = crate::files::read_blob(&app, &account, &file.sha256) else { return no_space(language) };
    let shown = wanted.get("voir").and_then(|_| inline_image(&extension_of(&file.name)));
    let (kind, disposition) = match shown {
        Some(kind) => (kind, "inline".to_string()),
        None => ("application/octet-stream", format!("attachment; filename*=UTF-8''{}", crate::ui::enc(&file.name))),
    };
    (
        [
            (header::CONTENT_TYPE, kind.to_string()),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CACHE_CONTROL, "private, no-store".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        bytes,
    )
        .into_response()
}

/// Removal asked from the page of one file, after its confirmation.
/// Le rapport lui-même : les octets d'origine, servis isolés (ni réseau, ni pont, ni cookie).
pub async fn files_report(
    State(app): State<App>,
    headers: HeaderMap,
    Path(space): Path<String>,
    axum::extract::Query(wanted): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    let Some(account) = current_account(&app, &headers) else {
        return Redirect::to("/").into_response();
    };
    let Some(file) = wanted.get("fichier").and_then(|id| one_file(&app, &account, &space, id)) else {
        return not_found();
    };
    if !is_report(&file.name, file.size) {
        return not_found();
    }
    let Ok(bytes) = crate::files::read_blob(&app, &account, &file.sha256) else { return not_found() };
    let Ok(html) = String::from_utf8(bytes) else { return not_found() };
    let mut response = isolated(html);
    response.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
    response.headers_mut().insert(header::CONTENT_DISPOSITION, header::HeaderValue::from_static("inline"));
    response
}

pub async fn files_remove(
    State(app): State<App>,
    headers: HeaderMap,
    Path(space): Path<String>,
    axum::Form(form): axum::Form<std::collections::HashMap<String, String>>,
) -> Response {
    let language = Language::negotiate(&headers);
    let refuse = |status: StatusCode| (status, language.text(i18n::TABLE_SESSION_EXPIRED)).into_response();
    if !csrf_ok(&headers, form.get("csrf").map_or("", String::as_str)) {
        return refuse(StatusCode::FORBIDDEN);
    }
    let Some(account) = current_account(&app, &headers) else {
        return refuse(StatusCode::FORBIDDEN);
    };
    let found = live_space(&app, &account, &space)
        .then(|| form.get("fichier").and_then(|id| one_file(&app, &account, &space, id)))
        .flatten();
    let Some(file) = found else { return no_space(language) };
    let mut auth = KeyAuth::local(&account);
    auth.name = account.clone();
    match operate(&app, &auth, &space, "retire_file", &json!({ "id": file.id })) {
        Ok(_) => Redirect::to(&format!("/app/explorer/{}", crate::ui::enc(&space))).into_response(),
        Err(reason) => (StatusCode::BAD_REQUEST, reason).into_response(),
    }
}

pub async fn files_content(
    State(app): State<App>,
    headers: HeaderMap,
    Path(space): Path<String>,
) -> Response {
    let language = Language::negotiate(&headers);
    let Some(account) = current_account(&app, &headers) else {
        return no_space(language);
    };
    if !live_space(&app, &account, &space) {
        return no_space(language);
    }
    let html = FILES.replace("@@lang@@", language.code());
    let mut response = isolated(html.replacen("<head>", &format!("<head>{CLIENT}"), 1));
    response.extensions_mut().insert(Downloads);
    language.set_headers(response.headers_mut());
    response
}

pub async fn files_api(
    State(app): State<App>,
    headers: HeaderMap,
    Path(space): Path<String>,
    Json(request): Json<Value>,
) -> Response {
    let language = Language::negotiate(&headers);
    let refuse = |status: StatusCode, label| {
        (status, Json(json!({ "error": language.text(label) }))).into_response()
    };
    if !csrf_ok(&headers, request["csrf"].as_str().unwrap_or("")) {
        eprintln!("apps: refus files_api /fichiers/{space} : csrf absent ou different");
        return refuse(StatusCode::FORBIDDEN, i18n::TABLE_SESSION_EXPIRED);
    }
    let Some(account) = current_account(&app, &headers) else {
        eprintln!("apps: refus files_api /fichiers/{space} : session inconnue");
        return refuse(StatusCode::FORBIDDEN, i18n::TABLE_SESSION_EXPIRED);
    };
    let op = request["op"].as_str().unwrap_or("");
    if !live_space(&app, &account, &space)
        || !["files", "file", "put_file", "retire_file"].contains(&op)
    {
        return refuse(StatusCode::BAD_REQUEST, i18n::TABLE_UNKNOWN_OPERATION);
    }
    let mut auth = KeyAuth::local(&account);
    auth.name = account.clone();
    answer(language, operate(&app, &auth, &space, op, &request["args"]))
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, crate::site::page("Page introuvable", "<h1>Page introuvable</h1><p>Cette page n'existe pas ou a été retirée.</p><p><a href=\"/app/dashboards\">Retour aux tableaux de bord</a></p>")).into_response()
}

/// Short addresses of application pages, from the `ARCULA_APP_ROUTES` setting:
/// `name=space/file.app.html`, entries separated by `;`. The file is found by
/// name, so a new version of the page keeps the same address.
pub fn app_route(routes: &str, slug: &str) -> Option<(String, String)> {
    routes.split(';').find_map(|entry| {
        let (name, target) = entry.trim().split_once('=')?;
        let (space, file) = target.trim().split_once('/')?;
        let valid = |text: &str| !text.is_empty() && !text.contains(['/', '?', '#', '"', '<', '>']);
        (name.trim() == slug && valid(space) && valid(file) && file.ends_with(SUFFIX))
            .then(|| (space.to_string(), file.to_string()))
    })
}

/// `/apps/{name}/` : the configured application page of the signed-in account,
/// full screen without the Scribe frame, with the same sign-in as `/app`; keeps the query string.
pub async fn short_page(
    State(app): State<App>,
    headers: HeaderMap,
    Path(slug): Path<String>,
    RawQuery(query): RawQuery,
) -> Response {
    let routes = std::env::var("ARCULA_APP_ROUTES").unwrap_or_default();
    let Some((space, file)) = app_route(&routes, &slug) else { return not_found() };
    let Some(account) = current_account(&app, &headers) else {
        // Back to this page after the sign-in, query string included.
        let mut target = format!("/apps/{slug}/");
        if let Some(query) = query.as_deref().filter(|q| !q.is_empty()) {
            target.push('?');
            target.push_str(query);
        }
        return Redirect::to(&format!("/?next={}", crate::loculus::encode(&target))).into_response();
    };
    let id = {
        let Some(state) = app.memory(&account).and_then(|store| store.state().ok()) else { return not_found() };
        let latest = state
            .files
            .values()
            .filter(|f| f.account == account && f.space == space && f.name == file && f.status == FileStatus::Active && !state.is_retired(&account, &f.space))
            .max_by_key(|f| (f.created_at, f.seq))
            .map(|f| f.id.clone());
        match latest {
            Some(id) => id,
            None => return not_found(),
        }
    };
    let Some((found, html)) = find(&app, &account, &id) else { return not_found() };
    // Plein écran : la page seule, sans le cadre de Scribe, pour un usage comme une application.
    let background = theme_color(&html).map(|c| format!("background:{c};")).unwrap_or_default();
    let body = frame(&found, &csrf_token(&headers), query);
    let title = escape(&found.title);
    let theme = theme_color(&html).map(|c| format!("<meta name=\"theme-color\" content=\"{c}\">")).unwrap_or_default();
    let html = format!(
        "<!doctype html><html lang=\"fr\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1,viewport-fit=cover\">{theme}<title>{title}</title><style>html,body{{margin:0;height:100%;overflow:hidden;{background}}}#page-app{{position:fixed;top:env(safe-area-inset-top);right:env(safe-area-inset-right);bottom:env(safe-area-inset-bottom);left:env(safe-area-inset-left);width:calc(100% - env(safe-area-inset-left) - env(safe-area-inset-right));height:calc(100% - env(safe-area-inset-top) - env(safe-area-inset-bottom));border:0;display:block}}</style></head><body>{body}</body></html>"
    );
    ([(header::CACHE_CONTROL, "no-store")], Html(html)).into_response()
}

/// Couleur de fond annoncée par la page (`<meta name="theme-color">`), seulement si c'est un code couleur.
fn theme_color(html: &str) -> Option<String> {
    let head = html.find("</head>").map_or(html, |end| &html[..end]);
    let at = head.find("name=\"theme-color\"")?;
    let tag = &head[head[..at].rfind('<')?..];
    let tag = &tag[..tag.find('>')?];
    let value = tag.split_once("content=\"")?.1.split('"').next()?;
    let hex = value.strip_prefix('#')?;
    (matches!(hex.len(), 3 | 4 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| value.to_string())
}

/// Le cadre isolé d'une page et son relais vers l'API, communs à la page encadrée et au plein écran.
fn frame(found: &Page, csrf: &str, query: Option<String>) -> String {
    let (space, id, title) = (escape(&found.space), escape(&found.id), escape(&found.title));
    // The page query (e.g. a demo flag) reaches the sandboxed content, which reads its own URL.
    let query = query.filter(|q| !q.is_empty()).map(|q| format!("?{}", escape(&q))).unwrap_or_default();
    format!(
        "<iframe id=\"page-app\" class=\"page-app\" title=\"{title}\" sandbox=\"allow-scripts allow-forms allow-downloads\" allow=\"clipboard-write\" src=\"/app/page/{space}/{id}/contenu{query}\" data-api=\"/app/page/{space}/{id}/api\" data-csrf=\"{}\"></iframe>{BRIDGE}",
        escape(csrf)
    )
}

pub async fn page(
    State(app): State<App>,
    headers: HeaderMap,
    Path((space, id)): Path<(String, String)>,
    RawQuery(query): RawQuery,
) -> Response {
    let Some(account) = current_account(&app, &headers) else { return Redirect::to("/").into_response() };
    let Some((found, _)) = find(&app, &account, &id).filter(|(p, _)| p.space == space) else { return not_found() };
    let title = escape(&found.title);
    let body = format!(
        "<p class=\"crumbs page-bar\"><a href=\"/app/dashboards\">‹ Tableaux de bord</a> <span>{title}</span></p>{}",
        frame(&found, &csrf_token(&headers), query)
    );
    crate::site::page_public(&found.title, &body).into_response()
}

pub async fn content(State(app): State<App>, headers: HeaderMap, Path((space, id)): Path<(String, String)>) -> Response {
    let Some(account) = current_account(&app, &headers) else { return not_found() };
    let Some((_, html)) = find(&app, &account, &id).filter(|(p, _)| p.space == space) else { return not_found() };
    let html = match html.find("<head>") {
        Some(at) => format!("{}{CLIENT}{}", &html[..at + 6], &html[at + 6..]),
        None => format!("<!doctype html><meta charset=\"utf-8\">{CLIENT}{html}"),
    };
    let mut response = ([(header::CACHE_CONTROL, "no-store")], Html(html)).into_response();
    response.extensions_mut().insert(Isolated);
    response.extensions_mut().insert(Downloads);
    response
}

/// Les seules opérations offertes à une page, toutes bornées à son espace.
fn operate(app: &App, auth: &KeyAuth, space: &str, op: &str, args: &Value) -> Result<Value, String> {
    let run = |name: &str, args: Value| crate::mcp::run_tool(app, auth, name, args);
    let text = |field: &str| args[field].as_str().unwrap_or("").to_string();
    let outside = || "Cette donnée n'appartient pas à l'espace de la page.".to_string();
    // Identifiants complets seulement : ni préfixe ni nom, pour rester dans l'espace.
    let base_here = |wanted: &str| -> Result<(), String> {
        let state = app.memory(&auth.account).and_then(|s| s.state().ok()).ok_or_else(outside)?;
        let found = state.bases.values().any(|b| b.account == auth.account && b.space == space && b.id == wanted);
        found.then_some(()).ok_or_else(outside)
    };
    let row_here = |wanted: &str| -> Result<(), String> {
        let state = app.memory(&auth.account).and_then(|s| s.state().ok()).ok_or_else(outside)?;
        let found = state.bases.values().any(|b| b.account == auth.account && b.space == space && b.row_log.iter().any(|r| r.id == wanted && r.status == RowStatus::Active));
        found.then_some(()).ok_or_else(outside)
    };
    // Les pages applicatives et les tableaux de bord eux-mêmes restent hors de portée.
    let file_here = |wanted: &str| -> Result<(), String> {
        let state = app.memory(&auth.account).and_then(|s| s.state().ok()).ok_or_else(outside)?;
        let found = state.files.values().any(|f| f.account == auth.account && f.space == space && f.id == wanted && f.status == FileStatus::Active && !is_page(&f.name));
        found.then_some(()).ok_or_else(outside)
    };
    match op {
        "bases" => run("base_list", json!({ "space": space })),
        "rows" => {
            base_here(&text("base"))?;
            let mut wanted = json!({ "base": text("base") });
            for field in ["filters", "limit", "cursor", "oldest_first"] {
                if !args[field].is_null() {
                    wanted[field] = args[field].clone();
                }
            }
            run("base_rows", wanted)
        }
        "add" => {
            base_here(&text("base"))?;
            let mut row = json!({ "values": args["values"] });
            // Une origine rend l'envoi rejouable sans doublon.
            if args["origin"].is_array() {
                row["origin"] = args["origin"].clone();
            }
            run("base_add", json!({ "base": text("base"), "rows": [row] }))
        }
        "update" => {
            row_here(&text("row"))?;
            run("base_update", json!({ "row": text("row"), "values": args["values"], "reason": "Modifié depuis une page" }))
        }
        "retire" => {
            row_here(&text("row"))?;
            run("base_retire", json!({ "row": text("row"), "reason": "Retiré depuis une page" }))
        }
        // Les fichiers déposés dans l'espace : lus et rendus en base64, jamais servis tels quels.
        "files" => {
            let mut wanted = json!({ "space": space });
            if args["cursor"].is_string() {
                wanted["cursor"] = args["cursor"].clone();
            }
            let mut found = run("file_list", wanted)?;
            if let Some(items) = found["items"].as_array_mut() {
                items.retain(|f| !f["name"].as_str().is_some_and(is_page));
            }
            Ok(found)
        }
        "file" => {
            file_here(&text("id"))?;
            run("file_get", json!({ "id": text("id") }))
        }
        "put_file" => {
            let name = text("name");
            let kind = name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default();
            // Une page applicative (.html) ne se dépose jamais par ici : elle s'exécuterait.
            if !FILE_KINDS.contains(&kind.as_str()) {
                return Err(format!("{REFUSED_KIND} ({name})"));
            }
            if text("base64").len() > MAX_UPLOAD / 3 * 4 + 4 {
                return Err(format!("{REFUSED_TOO_BIG} ({name})"));
            }
            run("file_put", json!({ "space": space, "name": name, "mime": text("mime"), "base64": text("base64"), "if_absent": true }))
        }
        "retire_file" => {
            file_here(&text("id"))?;
            run("file_retire", json!({ "id": text("id"), "reason": "Retiré depuis une page" }))
        }
        _ => Err("Opération inconnue.".to_string()),
    }
}

pub async fn api(State(app): State<App>, headers: HeaderMap, Path((space, id)): Path<(String, String)>, Json(request): Json<Value>) -> Response {
    let refuse = |status: StatusCode, text: &str| (status, Json(json!({ "error": text }))).into_response();
    if !csrf_ok(&headers, request["csrf"].as_str().unwrap_or("")) {
        eprintln!("apps: refus api /app/{space}/{id} : csrf absent ou different");
        return refuse(StatusCode::FORBIDDEN, "Session expirée. Rechargez la page.");
    }
    let Some(account) = current_account(&app, &headers) else {
        eprintln!("apps: refus api /app/{space}/{id} : session inconnue");
        return refuse(StatusCode::FORBIDDEN, "Session expirée. Rechargez la page.")
    };
    if find(&app, &account, &id).filter(|(p, _)| p.space == space).is_none() {
        return refuse(StatusCode::NOT_FOUND, "Page introuvable.");
    }
    let auth = KeyAuth::local(&account);
    answer(Language::French, operate(&app, &auth, &space, request["op"].as_str().unwrap_or(""), &request["args"]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_json_preview_stays_within_its_size_limit() {
        assert!(is_json_view("B.json", 2));
        assert!(is_json_view("B.JSON", JSON_MAX));
        assert!(!is_json_view("B.json", JSON_MAX + 1));
        assert!(!is_json_view("notes.txt", 2));
    }
}
