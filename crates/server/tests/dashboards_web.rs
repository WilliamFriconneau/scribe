// SPDX-License-Identifier: AGPL-3.0-only
//! Web pages of dashboards: entry form, all block types, unknown block.
//! Invented data.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

/// Real manifest of the training progress dashboard, kept once
/// in the repository (fixture) and reviewed before any release.
const PROGRESS_MANIFEST: &str = include_str!("fixtures/training-progress.dashboard.json");

/// Real manifest of the training signs dashboard, kept once
/// in the repository (fixture) and reviewed before any release.
const SIGNS_MANIFEST: &str = include_str!("fixtures/training-signs.dashboard.json");

struct Fixture {
    app: axum::Router,
    state: arcula_server::App,
    cookie: String,
    key: String,
    _dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let cookie = format!("arcula_session={}; arcula_csrf=c", store.create_session("alice", 3600).unwrap());
    let key = store.create_key("alice", None).unwrap();
    let state = arcula_server::app_at(store, true, path);
    let app = arcula_server::router_with_app(state.clone());
    Fixture { app, state, cookie, key, _dir: dir }
}

async fn send(f: &Fixture, request: Request<Body>) -> (StatusCode, String, Option<String>) {
    let response = f.app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let location = response.headers().get("location").and_then(|v| v.to_str().ok()).map(str::to_string);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).to_string(), location)
}

async fn get(f: &Fixture, route: &str) -> (StatusCode, String) {
    let (status, html, _) = send(f, Request::get(arcula_server::mem::memory_path(route)).header("cookie", &f.cookie).body(Body::empty()).unwrap()).await;
    (status, html)
}

async fn post(f: &Fixture, route: &str, body: &str, csrf_cookie: bool) -> (StatusCode, String, Option<String>) {
    let cookie = if csrf_cookie { f.cookie.clone() } else { f.cookie.replace("; arcula_csrf=c", "") };
    send(
        f,
        Request::post(route)
            .header("cookie", cookie)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

async fn tool(f: &Fixture, name: &str, arguments: Value) -> Value {
    let (_, body, _) = send(
        f,
        Request::post("/mcp")
            .header("authorization", format!("Bearer {}", f.key))
            .header("content-type", "application/json")
            .body(Body::from(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}}).to_string()))
            .unwrap(),
    )
    .await;
    let value: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(value["result"]["isError"], false, "{name}: {value}");
    serde_json::from_str(value["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

async fn put_manifest(f: &Fixture, space: &str, name: &str, manifest: &Value) -> String {
    let stored = tool(
        f,
        "file_put",
        json!({"space": space, "name": name, "mime": "application/json",
               "base64": base64::engine::general_purpose::STANDARD.encode(manifest.to_string())}),
    )
    .await;
    stored["id"].as_str().unwrap().to_owned()
}

async fn training_base(f: &Fixture) -> String {
    tool(f, "space_create", json!({"name": "sport"})).await;
    let base = tool(
        f,
        "base_create",
        json!({"space": "sport", "name": "Séries", "columns": [
            {"name": "date", "kind": "date", "required": true},
            {"name": "seance", "kind": "text"},
            {"name": "exercice", "kind": "text", "required": true},
            {"name": "serie", "kind": "integer"},
            {"name": "charge", "kind": "number"},
            {"name": "reps", "kind": "integer"},
            {"name": "rpe", "kind": "number"},
            {"name": "remarque", "kind": "text"},
            {"name": "statut", "kind": "text"}
        ]}),
    )
    .await;
    base["id"].as_str().unwrap().to_owned()
}

fn entry_manifest(base: &str) -> Value {
    json!({"version": 2, "title": "Entraînement", "cards": [
        {"type": "entry", "title": "Saisir une série", "base": base, "entry": {
            "columns": ["date", "seance", "exercice", "serie", "charge", "reps", "rpe", "remarque", "statut"],
            "defaults": {"date": "today", "statut": "fait"}, "repeat_last": true}}
    ]})
}

#[tokio::test]
async fn the_entry_block_is_a_real_form_that_writes_to_the_base() {
    let f = fixture();
    let base = training_base(&f).await;
    tool(&f, "base_add", json!({"base": base, "rows": [
        {"values": {"date": "2026-01-02", "seance": "Haut", "exercice": "Tirage", "serie": 1, "charge": 42.5, "reps": 8, "rpe": 7.5, "statut": "fait"}}
    ]})).await;
    let id = put_manifest(&f, "sport", "training.dashboard.json", &entry_manifest(&base)).await;
    let (status, html) = get(&f, &format!("/app/dashboard/sport/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!html.contains("&quot;type&quot;") && !html.contains("<pre>"), "no more raw JSON: {html}");
    assert!(html.contains("<form class=\"entry-form\"") && html.contains("name=\"csrf\""));
    for (field, kind) in [("date", "date"), ("charge", "number"), ("reps", "number"), ("exercice", "text")] {
        assert!(html.contains(&format!("name=\"f_{field}\"")), "field {field}");
        assert!(html.contains(&format!("id=\"f_{field}\"")) && html.contains(&format!("type=\"{kind}\"")), "field type {kind}");
    }
    assert!(html.contains("name=\"f_statut\" value=\"fait\""), "default value: {html}");
    assert!(!html.contains("name=\"f_date\" value=\"\""), "the default date is today");
    assert!(html.contains("Reprendre la dernière série"));
    assert!(html.contains("<details open><summary>"), "formulaire ouvert, repliable");
    // Resume: the fields take the last series, the date remains today's date.
    let (_, again) = get(&f, &format!("/app/dashboard/sport/{id}?reprendre=0")).await;
    assert!(again.contains("name=\"f_charge\" value=\"42.5\"") && again.contains("name=\"f_exercice\" value=\"Tirage\""), "{again}");
    assert!(!again.contains("value=\"2026-01-02\""));
    // Valid entry: written to the base, result visible.
    let (status, _, location) = post(&f, &format!("/app/dashboard/sport/{id}/saisie"), "csrf=c&card=0&f_date=2026-02-03&f_exercice=Squat&f_serie=2&f_charge=60%2C5&f_reps=5&f_statut=fait&f_remarque=", true).await;
    assert!(status.is_redirection(), "{status}");
    let location = location.unwrap();
    assert!(location.contains("?ok=0"), "{location}");
    let (_, done) = get(&f, &location).await;
    assert!(done.contains("Ligne enregistrée."));
    let rows = tool(&f, "base_rows", json!({"base": base})).await;
    let items = rows["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    let new = items.iter().find(|r| r["values"]["exercice"] == "Squat").unwrap();
    assert_eq!(new["values"]["charge"].as_f64(), Some(60.5));
    assert_eq!(new["values"]["reps"], 5);
    assert!(new["values"].get("remarque").is_none_or(Value::is_null), "an empty field is not written");
    // Errors: required field, invalid value, session without token.
    let (status, html, _) = post(&f, &format!("/app/dashboard/sport/{id}/saisie"), "csrf=c&card=0&f_date=2026-02-03&f_exercice=&f_charge=12", true).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(html.contains("banner err") && html.contains("obligatoire") && html.contains("name=\"f_charge\" value=\"12\""), "{html}");
    let (status, html, _) = post(&f, &format!("/app/dashboard/sport/{id}/saisie"), "csrf=c&card=0&f_date=2026-02-03&f_exercice=Dips&f_reps=abc", true).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(html.contains("n'est pas valide"), "{html}");
    let (status, _, _) = post(&f, &format!("/app/dashboard/sport/{id}/saisie"), "csrf=c&card=0&f_exercice=Dips", false).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(tool(&f, "base_rows", json!({"base": base})).await["items"].as_array().unwrap().len(), 2, "nothing written on error");
    // A block that is not an entry form accepts no write.
    let (status, _, _) = post(&f, &format!("/app/dashboard/sport/{id}/saisie"), "csrf=c&card=7&f_exercice=Dips", true).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // The dashboard list also shows those that are files.
    let (_, list) = get(&f, "/app/dashboards").await;
    assert!(list.contains(&format!("/app/dashboard/sport/{id}")) && list.contains("Entraînement"), "{list}");
}

#[tokio::test]
async fn every_block_type_is_drawn_and_an_unknown_one_says_so() {
    let f = fixture();
    let base = training_base(&f).await;
    tool(&f, "base_add", json!({"base": base, "rows": [
        {"values": {"date": "2026-01-01", "exercice": "Tirage", "serie": 1, "charge": 40.0, "reps": 8}},
        {"values": {"date": "2026-01-08", "exercice": "Tirage", "serie": 1, "charge": 42.5, "reps": 8}},
        {"values": {"date": "2026-01-15", "exercice": "Squat", "serie": 1, "charge": 60.0, "reps": 5}}
    ]})).await;
    let manifest = json!({"version": 2, "title": "Tous les blocs", "cards": [
        {"type": "kpi", "title": "Dernière charge", "base": base, "columns": ["charge"], "aggregate": "last", "units": {"charge": "kg"}},
        {"type": "kpi", "title": "Total reps", "base": base, "columns": ["reps"], "aggregate": "sum", "labels": {"reps": "Répétitions"}},
        {"type": "line", "title": "Courbe", "base": base, "x": "date", "y": ["charge"]},
        {"type": "bar", "title": "Barres", "base": base, "x": "date", "y": ["charge", "reps"], "group": "exercice"},
        {"type": "table", "title": "Liste", "base": base, "columns": ["date", "exercice", "charge"], "sort": "-date", "limit": 2},
        {"type": "timeline", "title": "Frise", "base": base, "columns": ["date", "exercice", "reps"]},
        {"type": "entry", "title": "Saisie", "base": base, "entry": {"columns": ["date", "exercice"], "defaults": {"date": "today"}}},
        {"type": "gauge", "title": "Jauge inconnue", "base": base},
        {"type": "kpi", "title": "Somme de texte", "base": base, "columns": ["exercice"], "aggregate": "sum"}
    ]});
    let id = put_manifest(&f, "sport", "tout.dashboard.json", &manifest).await;
    let (status, html) = get(&f, &format!("/app/dashboard/sport/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!html.contains("<pre>") && !html.contains("&quot;type&quot;"), "never raw JSON: {html}");
    assert!(html.contains("<p class=\"kpi\"><strong>60</strong>"), "kpi : {html}");
    assert!(html.contains("Répétitions"), "label");
    assert!(html.matches("<svg class=\"chart\"").count() == 2 && html.contains("<polyline") && html.contains("<rect class=\"bar"), "graphiques");
    assert!(html.contains("<ul class=\"legend\">"), "legend of grouped series");
    assert!(html.contains("<table>") && html.contains("Seules les premières lignes"), "truncated table");
    assert!(html.contains("<ol class=\"timeline\">") && html.contains("15 janv. 2026"));
    assert!(html.contains("<form class=\"entry-form\""));
    assert!(html.contains("Bloc non pris en charge"), "{html}");
    assert!(html.contains("Ce bloc ne peut pas être affiché"), "an error block does not erase the others");
    // Version 1: table, timeline, metric; an unknown type stays clean.
    let v1 = json!({"version": 1, "title": "Ancien", "cards": [
        {"title": "Table", "kind": "table", "base": base, "columns": ["exercice", "charge"]},
        {"title": "Frise", "kind": "timeline", "base": base, "columns": ["date", "exercice"]},
        {"title": "Mesure", "kind": "metric", "base": base, "columns": ["charge"], "limit": 1},
        {"title": "Camembert", "kind": "pie", "base": base, "columns": ["charge"]}
    ]});
    let id = put_manifest(&f, "sport", "ancien.dashboard.json", &v1).await;
    let (status, html) = get(&f, &format!("/app/dashboard/sport/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.matches("<table>").count() == 2 && html.contains("<ol class=\"timeline\">"), "{html}");
    assert!(html.contains("Bloc non pris en charge") && !html.contains("<pre>") && !html.contains("&quot;"));
    // An empty dashboard or one without a readable base does not break the page.
    let empty = json!({"version": 2, "title": "Vide", "cards": [
        {"type": "line", "title": "Rien", "base": base, "x": "date", "y": ["charge"], "filter": {"exercice": "Inconnu"}},
        {"type": "timeline", "title": "Rien non plus", "base": base, "columns": ["date"], "filter": {"exercice": "Inconnu"}}
    ]});
    let id = put_manifest(&f, "sport", "vide.dashboard.json", &empty).await;
    let (status, html) = get(&f, &format!("/app/dashboard/sport/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Aucune donnée à tracer") && html.contains("Aucune ligne"), "{html}");
}

#[tokio::test]
async fn the_server_and_the_web_page_know_the_same_block_types() {
    // Inventory: every type the server computes has a web render (see `render_card`).
    assert_eq!(arcula_server::dashboards::KINDS_V2, ["kpi", "line", "bar", "table", "timeline", "entry", "vega", "kanban"]);
    assert_eq!(arcula_server::dashboards::KINDS_V1, ["table", "timeline", "metric"]);
    let f = fixture();
    let base = training_base(&f).await;
    for kind in arcula_server::dashboards::KINDS_V2 {
        let card = match kind {
            "kpi" => json!({"type": "kpi", "title": "t", "base": base, "columns": ["charge"]}),
            "line" | "bar" => json!({"type": kind, "title": "t", "base": base, "x": "date", "y": ["charge"]}),
            "entry" => json!({"type": "entry", "title": "t", "base": base, "entry": {"columns": ["exercice"]}}),
            "vega" => json!({"type": "vega", "title": "t", "base": base, "columns": ["date", "charge"], "spec": {"mark": "line"}}),
            _ => json!({"type": kind, "title": "t", "base": base, "columns": ["date"]}),
        };
        let id = put_manifest(&f, "sport", &format!("{kind}.dashboard.json"), &json!({"version": 2, "title": "T", "cards": [card]})).await;
        let (_, html) = get(&f, &format!("/app/dashboard/sport/{id}")).await;
        // The inlined chart libraries are code, not card output: check the page before them.
        let shown = html.split("<script").next().unwrap_or_default();
        assert!(!shown.contains("non pris en charge") && !shown.contains("&quot;"), "{kind} : {shown}");
    }
}

#[tokio::test]
async fn a_vega_block_ships_its_data_and_libraries_under_the_page_nonce() {
    let f = fixture();
    let base = training_base(&f).await;
    tool(&f, "base_add", json!({"base": base, "rows": [
        {"values": {"date": "2026-01-01", "exercice": "Tirage", "charge": 40.0, "reps": 8, "remarque": "</script><b>x</b>"}},
        {"values": {"date": "2026-01-08", "exercice": "Tirage", "charge": 42.5, "reps": 6}}
    ]})).await;
    let manifest = json!({"version": 2, "title": "Vega", "cards": [
        {"type": "vega", "title": "Long · sous-titre", "base": base, "sort": "-date",
         "columns": ["date", "charge", "reps"],
         "long": {"id": "date", "series": "serie", "value": "valeur", "fields": {"charge": "Charge", "reps": "Reps"}},
         "legend": [{"label": "Charge", "color": "#4f7fe8"}],
         "spec": {"data": {"url": "https://example.invalid/x.json"}, "mark": "bar",
                  "encoding": {"x": {"field": "date"}, "y": {"field": "valeur"}, "color": {"field": "serie"}}}},
        {"type": "vega", "title": "Large", "base": base, "columns": ["date", "remarque"], "spec": {"mark": "point"}},
        {"type": "vega", "title": "Sans spec", "base": base, "columns": ["date"]}
    ]});
    let id = put_manifest(&f, "sport", "vega.dashboard.json", &manifest).await;
    let (status, html) = get(&f, &format!("/app/dashboard/sport/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(html.matches("<div class=\"vchart\"></div>").count(), 2, "{html}");
    assert!(html.contains("<ul class=\"vlegend\">") && html.contains("background:#4f7fe8"), "legend");
    assert!(html.contains("\"serie\":\"Charge\"") && html.contains("\"valeur\":42.5") && html.contains("\"serie\":\"Reps\""), "long format: {html}");
    assert!(!html.contains("example.invalid"), "data always comes from the server");
    assert!(!html.contains("</script><b>") && html.contains("<\\/script>"), "the JSON does not leave its block");
    assert!(!html.contains("\"reps\":8,\"remarque\""), "only the block columns are sent");
    assert!(!html.contains("<script src"), "inline libraries, no external request");
    assert!(html.contains("vegaEmbed") && html.contains("ast: true"), "rendered without eval");
    assert!(html.contains("Ce bloc ne peut pas être affiché"), "a vega block without spec is reported: {html}");
    // Every executable script carries the page nonce.
    let executable = html.matches("<script").count() - html.matches("<script type=\"application/json\"").count();
    assert_eq!(executable, html.matches("<script nonce=").count(), "scripts without nonce");
}

#[tokio::test]
async fn the_training_progress_manifest_renders_its_vega_cards_with_server_data() {
    // The manifest is the repository fixture; the prod journal base ids
    // (8f4cf9b0..., 2522b04f...) become those of the test bases.
    let f = fixture();
    let notebook = training_base(&f).await;
    let progress_view = tool(
        &f,
        "base_create",
        json!({"space": "sport", "name": "Suivi groupes", "columns": [
            {"name": "date", "kind": "date", "required": true},
            {"name": "groupe", "kind": "text", "required": true},
            {"name": "series_semaine", "kind": "integer"},
            {"name": "objectif_series", "kind": "integer"}
        ]}),
    )
    .await;
    let progress_view = progress_view["id"].as_str().unwrap().to_owned();
    let mut manifest: Value = serde_json::from_str(PROGRESS_MANIFEST).unwrap();
    for card in manifest["cards"].as_array_mut().unwrap() {
        if card["type"] == "vega" {
            let id = card["base"].as_str().unwrap();
            card["base"] = json!(if id.starts_with("2522b04f") { progress_view.clone() } else { notebook.clone() });
        }
    }
    let today = arcula_server::civil::paris_today(arcula_core::now());
    let day = |days_ago| arcula_server::civil::format_date(today - days_ago);
    let snapshot_day = arcula_server::civil::days_from_civil(2026, 1, 15);
    let snapshot_at_noon = snapshot_day * 86_400 + 12 * 3600;
    let snapshot_date = |days_ago| arcula_server::civil::format_date(snapshot_day - days_ago);
    tool(&f, "base_add", json!({"base": notebook, "rows": [
        {"values": {"date": snapshot_date(111), "exercice": "WithinWindow", "charge": 50.0, "reps": 5, "statut": "fait"}},
        {"values": {"date": snapshot_date(112), "exercice": "OutsideWindow", "charge": 50.0, "reps": 5, "statut": "fait"}},
        {"values": {"date": day(14), "exercice": "Squat", "charge": 80.0, "reps": 5, "statut": "fait"}},
        {"values": {"date": day(7), "exercice": "Squat", "charge": 82.5, "reps": 5, "statut": "fait"}},
        {"values": {"date": day(7), "exercice": "Squat", "charge": 60.0, "reps": 8, "statut": "fait"}},
        {"values": {"date": day(2), "exercice": "Squat", "charge": 85.0, "reps": 5, "statut": "fait"}},
        {"values": {"date": day(1), "exercice": "Squat", "charge": 90.0, "reps": 3, "statut": "plane"}}
    ]})).await;
    tool(&f, "base_add", json!({"base": progress_view, "rows": [
        {"values": {"date": day(7), "groupe": "Quadriceps (priorité)", "series_semaine": 4, "objectif_series": 10}},
        {"values": {"date": day(0), "groupe": "Quadriceps (priorité)", "series_semaine": 7, "objectif_series": 10}}
    ]})).await;
    let id = put_manifest(&f, "sport", "training-progress.dashboard.json", &manifest).await;
    let auth = arcula_core::KeyAuth::local("alice");
    let dashboard = arcula_server::dashboards::web_snapshot(&f.state, &auth, &id, snapshot_at_noon).unwrap();
    let rows = dashboard.cards[0]["rows"].as_array().unwrap();
    assert!(rows.iter().any(|row| row["exercice"] == "WithinWindow"), "day 111 must be shown");
    assert!(!rows.iter().any(|row| row["exercice"] == "OutsideWindow"), "day 112 falls outside the window");
    let (status, html) = get(&f, &format!("/app/dashboard/sport/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    let shown = html.split("<script").next().unwrap_or_default();
    assert!(!shown.contains("non pris en charge"), "{shown}");
    assert_eq!(html.matches("<div class=\"vchart\"></div>").count(), 3, "{html}");
    assert!(html.contains("vegaEmbed") && html.contains("ast: true"), "rendered without eval");
    assert!(html.contains("\"exercice\":\"Squat\""), "the base rows go into the spec: {html}");
    assert!(!html.contains("\"plane\""), "the statut=fait filter excludes undone rows: {html}");
    assert!(!html.contains("<script src"), "inline libraries, no external request");
    // Weeks without a session are drawn: one filler row per week, never in `rows`.
    assert_eq!(html.matches("\"_vide\":true").count(), 17, "{html}");
    assert!(html.contains("aucune") && html.contains("séance"), "the label of the empty weeks is in the card");
    assert!(dashboard.cards[1]["rows"].as_array().unwrap().iter().all(|row| row.get("_vide").is_none()));
    // Groups are shown without the suffix, bars are side by side (offset), the axis and legend text is clear.
    assert!(html.contains("replace(datum.groupe, ' (priorité)', '')"));
    assert!(html.contains("\"yOffset\"") && !html.contains("\"stack\""));
    assert!(html.contains("\"labelColor\":\"#c4c0b8\"") && html.contains("\"labelColor\":\"#e0e0ec\""));
    // Every executable script carries the page nonce.
    let executable = html.matches("<script").count() - html.matches("<script type=\"application/json\"").count();
    assert_eq!(executable, html.matches("<script nonce=").count(), "scripts without nonce");
}

async fn signs_bases(f: &Fixture) -> (String, String, String) {
    // The three bases of the Signs dashboard, same columns as the prod bases
    // (health b7c174f5..., symptoms 3cbce291..., mood 7ea6b8dd...).
    tool(f, "space_create", json!({"name": "sport"})).await;
    let health = tool(
        f,
        "base_create",
        json!({"space": "sport", "name": "Santé quotidienne (priorité)", "columns": [
            {"name": "date", "kind": "date", "required": true},
            {"name": "sommeil_total_h", "kind": "number"},
            {"name": "vfc_ms", "kind": "number"},
            {"name": "fc_repos", "kind": "number"}
        ]}),
    )
    .await;
    let symptoms = tool(
        f,
        "base_create",
        json!({"space": "sport", "name": "Symptômes", "columns": [
            {"name": "date", "kind": "date", "required": true},
            {"name": "libelle", "kind": "text"},
            {"name": "intensite", "kind": "text"}
        ]}),
    )
    .await;
    let mood = tool(
        f,
        "base_create",
        json!({"space": "sport", "name": "Humeur (état d'esprit)", "columns": [
            {"name": "date", "kind": "date", "required": true},
            {"name": "heure", "kind": "text"},
            {"name": "valence_libelle", "kind": "text"},
            {"name": "emotions", "kind": "text"}
        ]}),
    )
    .await;
    (
        health["id"].as_str().unwrap().to_owned(),
        symptoms["id"].as_str().unwrap().to_owned(),
        mood["id"].as_str().unwrap().to_owned(),
    )
}

#[tokio::test]
async fn the_training_signs_manifest_renders_its_vega_cards_with_server_data() {
    // The fixture is the prod manifest; the prod journal base ids
    // (health b7c174f5..., symptoms 3cbce291..., mood 7ea6b8dd...) become
    // those of the test bases.
    let f = fixture();
    let (health, symptoms, mood) = signs_bases(&f).await;
    let mut manifest: Value = serde_json::from_str(SIGNS_MANIFEST).unwrap();
    for card in manifest["cards"].as_array_mut().unwrap() {
        let id = card["base"].as_str().unwrap();
        card["base"] = json!(if id.starts_with("b7c174f5") {
            health.clone()
        } else if id.starts_with("3cbce291") {
            symptoms.clone()
        } else {
            mood.clone()
        });
    }
    let today = arcula_server::civil::paris_today(arcula_core::now());
    let days_ago = |days| arcula_server::civil::format_date(today - days);
    tool(&f, "base_add", json!({"base": health, "rows": [
        {"values": {"date": days_ago(12), "sommeil_total_h": 6.9, "vfc_ms": 63.8, "fc_repos": 55.0}},
        {"values": {"date": days_ago(8), "sommeil_total_h": 4.5, "vfc_ms": 51.8, "fc_repos": 61.0}},
        {"values": {"date": days_ago(2), "sommeil_total_h": 6.75, "vfc_ms": 76.8, "fc_repos": 69.0}}
    ]})).await;
    tool(&f, "base_add", json!({"base": symptoms, "rows": [
        {"values": {"date": days_ago(6), "libelle": "Fatigue", "intensite": "modere"}},
        {"values": {"date": days_ago(3), "libelle": "Douleur", "intensite": "leger"}}
    ]})).await;
    tool(&f, "base_add", json!({"base": mood, "rows": [
        {"values": {"date": days_ago(4), "heure": "07:30", "valence_libelle": "Agréable", "emotions": "plaisir"}}
    ]})).await;
    let id = put_manifest(&f, "sport", "training-signs.dashboard.json", &manifest).await;
    let (status, html) = get(&f, &format!("/app/dashboard/sport/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    let shown = html.split("<script").next().unwrap_or_default();
    assert!(!shown.contains("non pris en charge"), "{shown}");
    assert_eq!(html.matches("<div class=\"vchart\"></div>").count(), 2, "{html}");
    assert!(html.contains("vegaEmbed") && html.contains("ast: true"), "rendered without eval");
    assert!(html.contains("\"sommeil_total_h\":6.75"), "the base rows go into the spec: {html}");
    assert!(html.contains("Fatigue") && html.contains("Agréable"), "the symptoms and mood tables show their rows: {html}");
    assert!(!html.contains("<script src"), "inline libraries, no external request");
    // Every executable script carries the page nonce.
    let executable = html.matches("<script").count() - html.matches("<script type=\"application/json\"").count();
    assert_eq!(executable, html.matches("<script nonce=").count(), "scripts without nonce");
}

async fn weather_base(f: &Fixture) -> String {
    tool(f, "space_create", json!({"name": "meteo"})).await;
    let base = tool(
        f,
        "base_create",
        json!({"space": "meteo", "name": "Relevés", "columns": [
            {"name": "id_releve", "kind": "text", "required": true},
            {"name": "date", "kind": "date", "required": true},
            {"name": "instant", "kind": "text", "required": true},
            {"name": "categorie", "kind": "text", "required": true},
            {"name": "niveau", "kind": "text", "required": true},
            {"name": "source", "kind": "text", "required": true}
        ]}),
    )
    .await;
    base["id"].as_str().unwrap().to_owned()
}

fn weather_manifest(base: &str) -> Value {
    let kinds = json!([{"value": "pluie", "label": "Pluie"}, {"value": "vent", "label": "Vent fort"}]);
    let levels = json!([{"value": "faible", "label": "Faible"}, {"value": "fort", "label": "Fort"}]);
    json!({"version": 2, "title": "Météo", "cards": [
        {"type": "timeline", "title": "Derniers relevés", "base": base, "columns": ["date", "categorie", "niveau"],
         "choices": {"categorie": kinds, "niveau": levels}, "exclude": {"categorie": ["masque"]},
         "sort": "-date", "limit": 10, "fold": "closed"},
        {"type": "entry", "title": "Noter un relevé", "base": base, "width": "w12", "fold": "closed",
         "choices": {"categorie": kinds, "niveau": levels},
         "entry": {"columns": ["date", "categorie", "niveau"], "defaults": {"date": "today"},
                   "fixed": {"source": "web"}, "generated": {"id_releve": "uuid", "instant": "date"}}}
    ]})
}

#[tokio::test]
async fn closed_lists_hidden_values_exclusions_and_folds() {
    let f = fixture();
    let base = weather_base(&f).await;
    tool(&f, "base_add", json!({"base": base, "rows": [
        {"values": {"id_releve": "a", "date": "2026-01-02", "instant": "2026-01-02", "categorie": "vent", "niveau": "fort", "source": "test"}},
        {"values": {"id_releve": "b", "date": "2026-01-03", "instant": "2026-01-03", "categorie": "masque", "niveau": "faible", "source": "test"}}
    ]})).await;
    let id = put_manifest(&f, "meteo", "meteo.dashboard.json", &weather_manifest(&base)).await;
    let (status, html) = get(&f, &format!("/app/dashboard/meteo/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    // Closed lists: a select, and the label instead of the stored value.
    assert!(html.contains("<select id=\"f_categorie\" name=\"f_categorie\" required>"), "{html}");
    assert!(html.contains("<option value=\"vent\">Vent fort</option>") && html.contains("<option value=\"fort\">Fort</option>"), "{html}");
    assert!(html.contains("Vent fort</div>") || html.contains("Vent fort ·") || html.contains("> Vent fort"), "label in the strip: {html}");
    // Exclusion: the hidden row does not reach the page.
    assert!(!html.contains("masque") && !html.contains("2026-01-03") && !html.contains("3 janv"), "{html}");
    // Folds: both cards are closed, the entry form takes full width.
    assert_eq!(html.matches("<details><summary>").count(), 2, "{html}");
    assert!(html.contains("class=\"dcard w12\" id=\"carte-1\""), "{html}");
    // Hidden values are not form fields.
    assert!(!html.contains("f_source") && !html.contains("f_id_releve") && !html.contains("f_instant"), "{html}");
    // Entry: a value outside the list is refused, nothing is written, the card stays open.
    let route = format!("/app/dashboard/meteo/{id}/saisie");
    let (status, refused, _) = post(&f, &route, "csrf=c&card=1&f_date=2026-02-03&f_categorie=neige&f_niveau=fort", true).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(refused.contains("Choisissez une valeur de la liste") && refused.contains("<details open><summary>"), "{refused}");
    assert_eq!(tool(&f, "base_rows", json!({"base": base})).await["items"].as_array().unwrap().len(), 2);
    // Valid entry: fixed and computed values complete the row.
    let (status, _, location) = post(&f, &route, "csrf=c&card=1&f_date=2026-02-03&f_categorie=pluie&f_niveau=faible", true).await;
    assert!(status.is_redirection(), "{status}");
    assert!(location.unwrap().contains("?ok=1"));
    let rows = tool(&f, "base_rows", json!({"base": base})).await;
    let new = rows["items"].as_array().unwrap().iter().find(|r| r["values"]["categorie"] == "pluie").unwrap().clone();
    assert_eq!(new["values"]["source"], "web");
    assert_eq!(new["values"]["instant"], "2026-02-03");
    assert_eq!(new["values"]["id_releve"].as_str().unwrap().len(), 32);
}

#[tokio::test]
async fn a_dashboard_with_a_bad_list_fold_or_width_is_refused() {
    let f = fixture();
    let base = weather_base(&f).await;
    for (field, value) in [
        ("choices", json!({"categorie": []})),
        ("choices", json!({"categorie": [{"value": "", "label": "Vide"}]})),
        ("choices", json!({"absente": [{"value": "a", "label": "A"}]})),
        ("fold", json!("moitié")),
        ("width", json!("w5")),
        ("exclude", json!({"categorie": "pas une liste"})),
    ] {
        let mut card = json!({"type": "table", "title": "Relevés", "base": base, "columns": ["date", "categorie"]});
        card[field] = value.clone();
        let manifest = json!({"version": 2, "title": "Météo", "cards": [card]});
        let id = put_manifest(&f, "meteo", &format!("bad-{field}.dashboard.json"), &manifest).await;
        let (_, html) = get(&f, &format!("/app/dashboard/meteo/{id}")).await;
        assert!(html.contains("Ce bloc ne peut pas être affiché"), "{field}={value}: {html}");
    }
    let card = json!({"type": "entry", "title": "Noter", "base": base,
        "entry": {"columns": ["date"], "generated": {"instant": "maintenant"}}});
    let id = put_manifest(&f, "meteo", "bad-generated.dashboard.json", &json!({"version": 2, "title": "Météo", "cards": [card]})).await;
    let (_, html) = get(&f, &format!("/app/dashboard/meteo/{id}")).await;
    assert!(html.contains("Ce bloc ne peut pas être affiché"), "{html}");
}

// ---------------------------------------------------------------------------
// The `kanban` block: the vault's tasks, without a base to declare
// ---------------------------------------------------------------------------

fn kanban_manifest() -> Value {
    json!({"version": 2, "title": "Voyage", "cards": [
        {"type": "kanban", "title": "Tâches du voyage", "width": "w12"}
    ]})
}

async fn get_lang(f: &Fixture, route: &str, language: &str) -> (StatusCode, String) {
    let (status, html, _) = send(
        f,
        Request::get(arcula_server::mem::memory_path(route))
            .header("cookie", &f.cookie)
            .header("accept-language", language)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    (status, html)
}

#[tokio::test]
async fn the_kanban_block_shows_the_tasks_of_its_vault_without_a_base() {
    let f = fixture();
    tool(&f, "space_create", json!({"name": "voyage", "label": "Voyage"})).await;
    tool(&f, "space_create", json!({"name": "copeaux", "label": "Copeaux", "parent": "voyage"})).await;
    tool(&f, "space_create", json!({"name": "ailleurs", "label": "Ailleurs"})).await;
    tool(&f, "card_add", json!({"space": "copeaux", "title": "Raboter la <planche>"})).await;
    let done = tool(&f, "card_add", json!({"space": "voyage", "title": "Vernir le banc"})).await;
    let done = done["ids"][0].as_str().expect("a new card has an identifier").to_owned();
    tool(&f, "card_move", json!({"id": done, "to": "fait", "result": "Verni"})).await;
    tool(&f, "card_add", json!({"space": "ailleurs", "title": "Une carte d'un autre coffre"})).await;
    let id = put_manifest(&f, "voyage", "voyage.dashboard.json", &kanban_manifest()).await;

    let (status, html) = get(&f, &format!("/app/dashboard/voyage/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    for label in ["À faire", "En cours", "À contrôler", "Fait"] {
        assert!(html.contains(label), "column {label}: {html}");
    }
    assert!(html.contains("À faire <span class=\"muted\">1</span>"), "column count: {html}");
    assert!(html.contains("Vernir le banc") && html.contains("<span class=\"muted\">1</span>"), "{html}");
    // A card in a vault folder counts: a vault's "Tasks" board covers its folders.
    assert!(html.contains("Raboter la &lt;planche&gt;"), "the folder card: {html}");
    // A card from another vault must never appear.
    assert!(!html.contains("Une carte d'un autre coffre"), "other vault: {html}");
    // Each card opens its file, and the block links back to the board.
    assert!(html.contains("/app/dashboard/voyage/taches/carte/"), "link to the card sheet: {html}");
    assert!(html.contains("Voir le tableau"), "link to the board: {html}");
    assert!(!html.contains("Bloc non pris en charge") && !html.contains("banner err"), "block rendered: {html}");

    // The same page in English: columns follow the person's language.
    let (status, english) = get_lang(&f, &format!("/app/dashboard/voyage/{id}"), "en").await;
    assert_eq!(status, StatusCode::OK);
    assert!(english.contains("To do") && english.contains("Done"), "{english}");
    assert!(!english.contains("À faire"), "no French in the English page: {english}");

    // And the vault's "Tasks" board is still there, with its two cards.
    let (status, board) = get(&f, "/app/dashboard/voyage/taches").await;
    assert_eq!(status, StatusCode::OK);
    assert!(board.contains("Raboter la &lt;planche&gt;") && board.contains("Vernir le banc"), "{board}");
}

#[tokio::test]
async fn a_kanban_block_refuses_a_width_it_cannot_draw() {
    let f = fixture();
    tool(&f, "space_create", json!({"name": "voyage", "label": "Voyage"})).await;
    let manifest = json!({"version": 2, "title": "Voyage", "cards": [
        {"type": "kanban", "title": "Tâches", "width": "w5"}
    ]});
    let id = put_manifest(&f, "voyage", "voyage.dashboard.json", &manifest).await;
    let (status, html) = get(&f, &format!("/app/dashboard/voyage/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("banner err"), "a refused block says so, it does not break the page: {html}");
    assert!(!html.contains("Bloc non pris en charge"), "the type exists: {html}");
}
