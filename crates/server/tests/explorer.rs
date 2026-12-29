// SPDX-License-Identifier: AGPL-3.0-only
//! The explorer: all the content of a folder, read-only. Invented data.
#[path = "common/scratch.rs"]
mod scratch;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn send(app: &axum::Router, request: Request<Body>) -> (StatusCode, String) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

async fn ok(app: &axum::Router, key: &str, name: &str, args: Value) -> Value {
    let request = Request::post("/mcp")
        .header("authorization", format!("Bearer {key}"))
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }).to_string(),
        ))
        .unwrap();
    let (_, body) = send(app, request).await;
    let value: Value = serde_json::from_str(&body).unwrap();
    assert_ne!(value["result"]["isError"], true, "{name}: {value}");
    let text = value["result"]["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string()))
}

async fn page(app: &axum::Router, cookie: &str, path: &str) -> (StatusCode, String) {
    let request = Request::get(arcula_server::mem::memory_path(path))
        .header("cookie", cookie)
        .header("accept-language", "fr-FR")
        .body(Body::empty())
        .unwrap();
    send(app, request).await
}

/// The names drawn in the folder, in order.
fn names(body: &str) -> Vec<String> {
    body.split("<span class=\"xp-name\" title=\"")
        .skip(1)
        .map(|part| part.split('"').next().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_folder_shows_everything_it_holds_and_nothing_of_others() {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.create_account("bruno", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let session = |name: &str| format!("arcula_session={}; arcula_csrf=c", store.create_session(name, 3600).unwrap());
    let (alice, bruno) = (session("alice"), session("bruno"));
    let (key, _) = store.create_key_full("alice", "poste", "admin", None, None).unwrap();
    let app = scratch::keep(arcula_server::router_at(store, true, path.clone()), guard);

    ok(&app, &key, "space_create", json!({ "name": "chalet", "label": "Chalet" })).await;
    ok(&app, &key, "space_create", json!({ "name": "potager", "label": "Potager", "parent": "chalet" })).await;
    ok(&app, &key, "remember", json!({ "space": "chalet", "text": "Le robinet <dehors> se ferme en hiver." })).await;
    ok(&app, &key, "card_add", json!({ "space": "chalet", "title": "Ramoner" })).await;
    ok(&app, &key, "base_create", json!({ "space": "chalet", "name": "Arrosage", "columns": [{ "name": "plante", "kind": "text" }] })).await;
    let code = |text: &str| base64::engine::general_purpose::STANDARD.encode(text);
    let file = ok(&app, &key, "file_put", json!({ "space": "chalet", "name": "zinc.txt", "mime": "text/plain", "base64": code("abc") })).await;
    ok(&app, &key, "file_put", json!({ "space": "chalet", "name": "meteo.app.html", "mime": "text/html", "base64": code("<p>x</p>") })).await;

    let manifest = r#"{"version":2,"title":"Suivi du potager","cards":[]}"#;
    ok(&app, &key, "file_put", json!({ "space": "chalet", "name": "s1.dashboard.json", "mime": "application/json", "base64": code(manifest) })).await;

    // The root leads to the first vault; the Files tab has become the explorer.
    let (status, _) = page(&app, &alice, "/app/explorer").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (status, body) = page(&app, &alice, "/app/explorer/chalet").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("href=\"/mem/app/explorer\""), "{body}");
    assert!(!body.contains("href=\"/app/files\""), "{body}");
    let listed = names(&body);
    assert_eq!(listed[0], "Potager", "folders first: {listed:?}");
    for name in ["Ramoner", "Arrosage", "Suivi du potager", "zinc.txt", "meteo.app.html"] {
        assert!(listed.iter().any(|n| n == name), "{name}: {listed:?}");
    }
    assert!(listed.iter().any(|n| n.contains("&lt;dehors&gt;")), "{listed:?}");
    assert!(!body.contains("<dehors>"), "{body}");
    assert_eq!(listed.len(), 7, "{listed:?}");

    // A search, a sorted list, an item shown then opened.
    let (_, found) = page(&app, &alice, "/app/explorer/chalet?q=ZINC&v=liste").await;
    assert_eq!(names(&found), ["zinc.txt"], "{found}");
    assert!(found.contains("class=\"xp-rows\""));
    let (_, sorted) = page(&app, &alice, "/app/explorer/chalet?tri=taille").await;
    assert_eq!(names(&sorted)[0], "Potager");
    let id = file["id"].as_str().or_else(|| file["ids"][0].as_str()).unwrap_or_else(|| panic!("{file}"));
    let (_, shown) = page(&app, &alice, &format!("/app/explorer/chalet?sel=f:{id}")).await;
    assert!(shown.contains("class=\"xp-panel\""), "{shown}");
    assert!(shown.contains(&format!("href=\"/app/files/chalet?fichier={id}\"")), "{shown}");
    let (status, files) = page(&app, &alice, &format!("/app/files/chalet?fichier={id}")).await;
    assert_eq!(status, StatusCode::OK);
    // The file alone: its name, its content, Download and Remove; no list, no frame.
    for wanted in ["zinc.txt", "<pre>abc</pre>", &format!("/app/files/chalet/telecharger?fichier={id}"), &format!("?fichier={id}&amp;retirer=1")] {
        assert!(files.contains(wanted), "{wanted}: {files}");
    }
    assert!(!files.contains("<iframe") && !files.contains("meteo.app.html"), "{files}");
    let (status, got) = page(&app, &alice, &format!("/app/files/chalet/telecharger?fichier={id}")).await;
    assert_eq!((status, got.as_str()), (StatusCode::OK, "abc"));
    let (status, got) = page(&app, &bruno, &format!("/app/files/chalet/telecharger?fichier={id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{got}");
    // Removal asks first, and the request is refused without the token of the session.
    let (_, asked) = page(&app, &alice, &format!("/app/files/chalet?fichier={id}&retirer=1")).await;
    assert!(asked.contains("/app/files/chalet/retirer") && asked.contains("name=\"csrf\"") && asked.contains("pas effacé du serveur") | asked.contains("not erased from the server"), "{asked}");
    let remove = |session: String, token: &str| {
        axum::http::Request::post("/app/files/chalet/retirer")
            .header("cookie", session)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(axum::body::Body::from(format!("csrf={token}&fichier={id}")))
            .unwrap()
    };
    let refused = app.clone().oneshot(remove(alice.clone(), "x")).await.unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let done = app.clone().oneshot(remove(alice.clone(), "c")).await.unwrap();
    assert_eq!(done.status(), StatusCode::SEE_OTHER);
    let (_, after) = page(&app, &alice, "/app/explorer/chalet").await;
    assert!(!after.contains("zinc.txt"), "{after}");
    let (_, odd) = page(&app, &alice, "/app/files/chalet?fichier=%22%3E%3Cb").await;
    assert!(!odd.contains("\"><b"), "{odd}");

    // Another account sees nothing of this vault.
    let (status, other) = page(&app, &bruno, "/app/explorer/chalet").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!other.contains("zinc.txt"));
    let (status, _) = page(&app, &alice, "/app/explorer/inconnu").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = page(&app, "", "/app/explorer/chalet").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn a_project_folder_shows_the_render_of_its_cover_not_a_folder_icon() {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let alice = format!("arcula_session={}; arcula_csrf=c", store.create_session("alice", 3600).unwrap());
    let (key, _) = store.create_key_full("alice", "poste", "admin", None, None).unwrap();
    let app = scratch::keep(arcula_server::router_at(store, true, path.clone()), guard);

    ok(&app, &key, "space_create", json!({ "name": "projets", "label": "Projets" })).await;
    ok(&app, &key, "space_create", json!({ "name": "cellier", "label": "Cellier", "parent": "projets" })).await;
    ok(&app, &key, "space_create", json!({ "name": "brouillons", "label": "Brouillons", "parent": "projets" })).await;
    let code = |text: &str| base64::engine::general_purpose::STANDARD.encode(text);
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAEUlEQVR4nGP4z8DAAMIMMAYAKegD/QE6Y34AAAAASUVORK5CYII=";
    let model = ok(&app, &key, "file_put", json!({ "space": "cellier", "name": "z-rendu.glb", "mime": "model/gltf-binary", "base64": code("gltf"), "preview": png })).await;
    let model_id = model["id"].as_str().unwrap_or_else(|| panic!("{model}"));
    let doc = ok(&app, &key, "file_put", json!({ "space": "cellier", "name": "a-notice.pdf", "mime": "application/pdf", "base64": code("%PDF-1.4\n") })).await;
    let doc_id = doc["id"].as_str().unwrap_or_else(|| panic!("{doc}"));
    ok(&app, &key, "file_put", json!({ "space": "cellier", "name": "lisez-moi.txt", "mime": "text/plain", "base64": code("notes") })).await;

    let (status, body) = page(&app, &alice, "/app/explorer/projets").await;
    assert_eq!(status, StatusCode::OK);
    let tile = |slug: &str| {
        let marker = format!("href=\"/app/explorer/{slug}\"");
        body.split(&marker).nth(1).unwrap_or_else(|| panic!("{slug}: {body}")).split("</a>").next().unwrap().to_string()
    };
    let pantry = tile("cellier");
    assert!(pantry.contains(&format!("/app/thumb/{model_id}?v=")), "the folder shows the render of its cover: {pantry}");
    assert!(!pantry.contains("xp-icon"), "not the folder icon: {pantry}");
    assert!(!pantry.contains(&format!("/app/thumb/{doc_id}?v=")), "a PDF does not come before the render: {pantry}");
    let empty = tile("brouillons");
    assert!(empty.contains("xp-icon"), "a folder without a render keeps its icon: {empty}");
}

#[tokio::test]
async fn an_stl_part_opens_in_a_viewer_served_by_scribe_and_stays_intact() {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let alice = format!("arcula_session={}; arcula_csrf=c", store.create_session("alice", 3600).unwrap());
    let (key, _) = store.create_key_full("alice", "poste", "admin", None, None).unwrap();
    let app = scratch::keep(arcula_server::router_at(store, true, path.clone()), guard);
    ok(&app, &key, "space_create", json!({ "name": "bench", "label": "Bench" })).await;
    let part = "solid cale\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid cale\n";
    let code = base64::engine::general_purpose::STANDARD.encode(part);
    let file = ok(&app, &key, "file_put", json!({ "space": "bench", "name": "cale.STL", "mime": "model/stl", "base64": code })).await;
    let id = file["id"].as_str().or_else(|| file["ids"][0].as_str()).unwrap_or_else(|| panic!("{file}"));

    let request = Request::get(arcula_server::mem::memory_path(format!("/app/files/bench?fichier={id}")))
        .header("cookie", &alice)
        .header("accept-language", "fr-FR")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let policy = response.headers()["content-security-policy"].to_str().unwrap().to_string();
    let body = String::from_utf8(response.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    let source = format!("data-stl=\"/app/files/bench/telecharger?fichier={id}\"");
    assert_eq!(body.matches(&source).count(), 1, "one file per view: {body}");
    assert_eq!(body.matches("data-stl=").count(), 1, "{body}");
    // The viewer carries the nonce of the page, and the page may only call Scribe.
    let nonce = policy.split("'nonce-").nth(1).unwrap().split('\'').next().unwrap();
    assert!(body.contains(&format!("<script nonce=\"{nonce}\">// STL and 3MF viewer")), "{body}");
    assert!(policy.contains("default-src 'none'") && policy.contains("connect-src 'self'"), "{policy}");
    let script = body.split("// STL and 3MF viewer").nth(1).unwrap().split("</script>").next().unwrap();
    assert!(!script.contains("//cdn") && !script.contains("http") && !script.contains("import"), "no other site");
    assert!(body.contains("Télécharger") && !body.contains("Pas d’aperçu pour ce type"), "{body}");
    let (status, got) = page(&app, &alice, &format!("/app/files/bench/telecharger?fichier={id}")).await;
    assert_eq!((status, got.as_str()), (StatusCode::OK, part), "the original is unchanged");
}

#[tokio::test]
async fn an_html_report_opens_alone_without_reaching_scribe_or_the_network() {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.create_account("bruno", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let alice = format!("arcula_session={}; arcula_csrf=c", store.create_session("alice", 3600).unwrap());
    let bruno = format!("arcula_session={}; arcula_csrf=c", store.create_session("bruno", 3600).unwrap());
    let (key, _) = store.create_key_full("alice", "poste", "admin", None, None).unwrap();
    let app = scratch::keep(arcula_server::router_at(store, true, path.clone()), guard);
    ok(&app, &key, "space_create", json!({ "name": "plans", "label": "Plans" })).await;
    let report = "<!doctype html><title>Compte rendu</title><p>Total 42</p><script>fetch('/mcp')</script>";
    let code = base64::engine::general_purpose::STANDARD.encode(report);
    let file = ok(&app, &key, "file_put", json!({ "space": "plans", "name": "Compte rendu du mois.html", "mime": "text/html", "base64": code })).await;
    let id = file["id"].as_str().or_else(|| file["ids"][0].as_str()).unwrap_or_else(|| panic!("{file}")).to_string();

    // In the folder, a report names itself and links to its file-only page.
    let (_, folder) = page(&app, &alice, "/app/explorer/plans").await;
    assert!(folder.contains("Rapport") && folder.contains("Compte rendu du mois.html"), "{folder}");
    let (_, shown) = page(&app, &alice, &format!("/app/explorer/plans?sel=f:{id}")).await;
    assert!(shown.contains("class=\"xp-panel\"") && shown.contains(&format!("href=\"/app/files/plans?fichier={id}\"")), "{shown}");

    // The file opens alone, in an isolated frame: no bridge to Scribe.
    let (status, body) = page(&app, &alice, &format!("/app/files/plans?fichier={id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains(&format!("src=\"/app/files/plans/rapport?fichier={id}\"")), "{body}");
    assert!(body.contains("sandbox=\"allow-scripts\"") && body.contains("referrerpolicy=\"no-referrer\""), "{body}");
    assert!(!body.contains("data-api=") && !body.contains("arcula.call"), "no bridge: {body}");

    // The report comes out as is, under a rule that lets no call out.
    let request = Request::get(arcula_server::mem::memory_path(format!("/app/files/plans/rapport?fichier={id}")))
        .header("cookie", &alice)
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let policy = response.headers()["content-security-policy"].to_str().unwrap().to_string();
    assert!(policy.contains("default-src 'none'") && policy.contains("form-action 'none'"), "{policy}");
    assert!(!policy.contains("connect-src") && !policy.contains("allow-same-origin"), "nothing to connect: {policy}");
    assert_eq!(response.headers()["content-disposition"], "inline");
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    let got = String::from_utf8(response.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert_eq!(got, report, "the original is not modified");

    // Another account reads neither the report nor its page.
    let (status, _) = page(&app, &bruno, &format!("/app/files/plans/rapport?fichier={id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = page(&app, &bruno, &format!("/app/files/plans?fichier={id}")).await;
    assert_ne!(status, StatusCode::OK);

    // The original remains downloadable, byte for byte.
    let (status, download) = page(&app, &alice, &format!("/app/files/plans/telecharger?fichier={id}")).await;
    assert_eq!((status, download.as_str()), (StatusCode::OK, report));
}

#[test]
fn a_report_is_html_under_the_limit_and_never_an_application_page() {
    use arcula_server::apps::{is_report, REPORT_MAX};
    assert!(is_report("Compte rendu du mois.html", 1));
    assert!(is_report("BILAN.HTM", REPORT_MAX));
    assert!(!is_report("seance.app.html", 1_000), "an application page keeps its bridge");
    assert!(!is_report("Compte rendu du mois.html", REPORT_MAX + 1), "too large to open in place");
    assert!(!is_report("notes.txt", 100));
}

/// Renaming a note keeps its identifier and text, can be undone, and stays with its account.
#[tokio::test]
async fn a_note_is_renamed_then_the_rename_is_undone() {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.create_account("bruno", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let session = |name: &str| format!("arcula_session={}; arcula_csrf=c", store.create_session(name, 3600).unwrap());
    let (alice, bruno) = (session("alice"), session("bruno"));
    let (key, _) = store.create_key_full("alice", "poste", "admin", None, None).unwrap();
    let app = scratch::keep(arcula_server::router_at(store, true, path.clone()), guard);
    ok(&app, &key, "space_create", json!({ "name": "chalet", "label": "Chalet" })).await;
    ok(&app, &key, "remember", json!({ "space": "chalet", "text": "Le robinet se ferme en hiver." })).await;

    let (_, body) = page(&app, &alice, "/app/explorer/chalet").await;
    let before = names(&body);
    let id = body.split("sel=n%3A").nth(1).or_else(|| body.split("sel=n:").nth(1)).unwrap().split('"').next().unwrap().to_string();
    let (_, shown) = page(&app, &alice, &format!("/app/explorer/chalet?sel=n:{id}")).await;
    assert!(shown.contains("action=\"/app/explorer/chalet/renommer\""), "{shown}");
    assert!(!shown.contains("class=\"xp-done\""), "{shown}");

    let post = |cookie: &str, token: &str, title: &str| {
        Request::post("/app/explorer/chalet/renommer")
            .header("cookie", cookie)
            .header("accept-language", "fr-FR")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(format!("csrf={token}&id={id}&titre={title}")))
            .unwrap()
    };
    let (status, _) = send(&app, post(&alice, "faux", "Vol")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(&app, post(&bruno, "c", "Vol")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(&app, post(&alice, "c", &"a".repeat(301))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(names(&page(&app, &alice, "/app/explorer/chalet").await.1), before);

    let (status, _) = send(&app, post(&alice, "c", "Robinet+du+jardin")).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (_, renamed) = page(&app, &alice, &format!("/app/explorer/chalet?sel=n:{id}&fait=renomme")).await;
    assert_eq!(names(&renamed), ["Robinet du jardin"]);
    assert!(renamed.contains("class=\"xp-done\""), "{renamed}");
    let (_, note) = page(&app, &alice, &format!("/app/note/chalet/{id}")).await;
    assert!(note.contains("se ferme en hiver"), "{note}");

    // Undo returns the previous title, empty here: the name goes back to the one derived from the text.
    let undo = renamed.split("class=\"xp-done\"").nth(1).unwrap();
    let previous = undo.split("name=\"titre\" value=\"").nth(1).unwrap().split('"').next().unwrap().replace(' ', "+");
    let (status, _) = send(&app, post(&alice, "c", &previous)).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(names(&page(&app, &alice, "/app/explorer/chalet").await.1), before);

    // Undo says so, without announcing a rename.
    let request = post(&alice, "c", "Cave&annule=1");
    let response = app.clone().oneshot(request).await.unwrap();
    let back = response.headers()["location"].to_str().unwrap().to_string();
    assert!(back.ends_with("&fait=annule"), "{back}");
    let (_, restored) = page(&app, &alice, &format!("/app/explorer/chalet?sel=n:{id}&fait=annule")).await;
    assert!(restored.contains("Ancien nom rétabli.") && !restored.contains("Note renommée."), "{restored}");

    // The chosen list and sort remain after a rename.
    let (_, shown) = page(&app, &alice, &format!("/app/explorer/chalet?v=liste&tri=date&sel=n:{id}")).await;
    assert!(shown.contains("action=\"/app/explorer/chalet/renommer?v=liste&amp;tri=date\""), "{shown}");
    let request = Request::post("/app/explorer/chalet/renommer?v=liste&tri=date")
        .header("cookie", &alice)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(format!("csrf=c&id={id}&titre=Cave")))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let back = response.headers()["location"].to_str().unwrap().to_string();
    assert!(back.starts_with("/app/explorer/chalet?v=liste&tri=date&sel=n"), "{back}");
}

#[tokio::test]
async fn a_note_goes_to_the_trash_and_comes_back_intact() {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.create_account("bruno", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let session = |name: &str| format!("arcula_session={}; arcula_csrf=c", store.create_session(name, 3600).unwrap());
    let (alice, bruno) = (session("alice"), session("bruno"));
    let (key, _) = store.create_key_full("alice", "poste", "admin", None, None).unwrap();
    let app = scratch::keep(arcula_server::router_at(store, true, path.clone()), guard);
    ok(&app, &key, "space_create", json!({ "name": "chalet", "label": "Chalet" })).await;
    ok(&app, &key, "remember", json!({ "space": "chalet", "text": "Le robinet se ferme en hiver." })).await;

    let (_, body) = page(&app, &alice, "/app/explorer/chalet").await;
    let before = names(&body);
    assert!(!body.contains("class=\"xp-trash-link\""), "{body}");
    let id = body.split("sel=n%3A").nth(1).or_else(|| body.split("sel=n:").nth(1)).unwrap().split('"').next().unwrap().to_string();

    let post = |cookie: &str, token: &str, gesture: &str| {
        Request::post("/app/explorer/chalet/corbeille?v=liste")
            .header("cookie", cookie)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(format!("csrf={token}&id={id}&geste={gesture}")))
            .unwrap()
    };
    let (status, _) = send(&app, post(&alice, "faux", "jeter")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(&app, post(&bruno, "c", "jeter")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(names(&page(&app, &alice, "/app/explorer/chalet").await.1), before);

    let response = app.clone().oneshot(post(&alice, "c", "jeter")).await.unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let back = response.headers()["location"].to_str().unwrap().to_string();
    assert!(back.starts_with("/app/explorer/chalet?v=liste&fait=jete&jete="), "{back}");
    let (_, gone) = page(&app, &alice, &back).await;
    assert!(names(&gone).is_empty(), "{gone}");
    assert!(gone.contains("class=\"xp-done\"") && gone.contains("class=\"xp-trash-link\""), "{gone}");
    let (_, bin) = page(&app, &alice, "/app/explorer/chalet/corbeille").await;
    assert!(bin.contains("Le robinet se ferme en hiver."), "{bin}");
    let (_, other) = page(&app, &bruno, "/app/explorer/chalet/corbeille").await;
    assert!(!other.contains("Le robinet"), "{other}");

    let (status, _) = send(&app, post(&alice, "c", "restaurer")).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(names(&page(&app, &alice, "/app/explorer/chalet").await.1), before);
    let (_, note) = page(&app, &alice, &format!("/app/note/chalet/{id}")).await;
    assert!(note.contains("se ferme en hiver"), "{note}");
    // Restoring twice does nothing more.
    let (status, _) = send(&app, post(&alice, "c", "restaurer")).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

/// Moving a note to another folder says who will be able to read it afterwards,
/// keeps its identifier and text, then comes back by the reverse path.
#[tokio::test]
async fn a_note_moves_to_another_folder_with_its_readers_then_comes_back() {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.create_account("bruno", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let session = |name: &str| format!("arcula_session={}; arcula_csrf=c", store.create_session(name, 3600).unwrap());
    let (alice, bruno) = (session("alice"), session("bruno"));
    let (key, _) = store.create_key_full("alice", "poste", "admin", None, None).unwrap();
    store.create_key_full("alice", "cle-chalet", "memory", None, Some("chalet:read")).unwrap();
    store.create_key_full("alice", "cle-cave", "memory", None, Some("cave:read")).unwrap();
    store.create_key_full("alice", "depot-cave", "memory", None, Some("cave:deposit")).unwrap();
    let client = store.oauth_add_client("Assistant", &["http://127.0.0.1:9/callback".to_string()], None).unwrap();
    store.oauth_issue_token(&client, "alice", "read", "access", 3600).unwrap();
    let app = scratch::keep(arcula_server::router_at(store, true, path.clone()), guard);
    ok(&app, &key, "space_create", json!({ "name": "chalet", "label": "Chalet" })).await;
    ok(&app, &key, "space_create", json!({ "name": "cave", "label": "Cave" })).await;
    ok(&app, &key, "remember", json!({ "space": "chalet", "text": "Le robinet se ferme en hiver." })).await;

    let (_, body) = page(&app, &alice, "/app/explorer/chalet").await;
    let id = body.split("sel=n%3A").nth(1).or_else(|| body.split("sel=n:").nth(1)).unwrap().split('"').next().unwrap().to_string();
    let (_, shown) = page(&app, &alice, &format!("/app/explorer/chalet?sel=n:{id}")).await;
    assert!(shown.contains("Déplacer…"), "missing Move menu: {shown}");
    assert!(shown.contains(r#"<option value="cave">Cave</option>"#), "{shown}");

    // The confirmation names the readers before and after, without the deposit-only key.
    let (_, confirm) = page(&app, &alice, &format!("/app/explorer/chalet?sel=n:{id}&aller=cave")).await;
    assert!(confirm.contains("Les lecteurs changent"), "{confirm}");
    assert!(confirm.contains("Aujourd’hui : vous, poste, cle-chalet et Assistant."), "{confirm}");
    assert!(confirm.contains("Après le déplacement : vous, poste, cle-cave et Assistant."), "{confirm}");
    let request = Request::get(arcula_server::mem::memory_path(format!("/app/explorer/chalet?sel=n:{id}&aller=cave")))
        .header("cookie", &alice)
        .header("accept-language", "en-US")
        .body(Body::empty())
        .unwrap();
    let (_, english) = send(&app, request).await;
    assert!(english.contains("Now: you, poste, cle-chalet and Assistant."), "{english}");
    assert!(english.contains("After the move: you, poste, cle-cave and Assistant."), "{english}");
    assert!(!confirm.contains("depot-cave"), "a deposit key does not read: {confirm}");
    assert!(confirm.contains("Liens et alias inchangés."), "{confirm}");
    assert!(confirm.contains("Déplacer et partager"), "{confirm}");
    assert!(confirm.contains("action=\"/app/explorer/chalet/deplacer\""), "{confirm}");
    assert!(confirm.contains("name=\"vers\" value=\"cave\""), "{confirm}");

    let (_, same) = page(&app, &alice, &format!("/app/explorer/chalet?sel=n:{id}&aller=chalet")).await;
    assert!(same.contains("Choisissez un autre dossier que celui-ci."), "{same}");
    let (_, gone) = page(&app, &alice, &format!("/app/explorer/chalet?sel=n:{id}&aller=inconnu")).await;
    assert!(gone.contains("Ce dossier n’existe plus."), "{gone}");

    let post = |cookie: &str, token: &str, to: &str, back: &str, space: &str| {
        Request::post(format!("/app/explorer/{space}/deplacer"))
            .header("cookie", cookie)
            .header("accept-language", "fr-FR")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(format!("csrf={token}&id={id}&vers={to}&retour={back}")))
            .unwrap()
    };
    let (status, _) = send(&app, post(&alice, "faux", "cave", "", "chalet")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(&app, post(&bruno, "c", "cave", "", "chalet")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!names(&page(&app, &alice, "/app/explorer/cave").await.1).iter().any(|n| n == "Le robinet se ferme en hiver."));

    let response = app.clone().oneshot(post(&alice, "c", "cave", "", "chalet")).await.unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let back = response.headers()["location"].to_str().unwrap().to_string();
    assert!(back.starts_with("/app/explorer/chalet?") && back.contains("fait=deplace") && back.contains(&format!("deplace={id}")) && back.ends_with("vers=cave"), "{back}");
    let (_, source) = page(&app, &alice, &back).await;
    assert!(source.contains("Note déplacée vers Cave."), "{source}");
    assert!(source.contains("action=\"/app/explorer/cave/deplacer\""), "{source}");
    assert!(source.contains("Remettre dans Chalet"), "{source}");
    assert!(names(&source).is_empty(), "{source}");
    let cave = names(&page(&app, &alice, "/app/explorer/cave").await.1);
    assert!(cave.iter().any(|n| n == "Le robinet se ferme en hiver."), "{cave:?}");
    let (status, note) = page(&app, &alice, &format!("/app/note/cave/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(note.contains("Le robinet se ferme en hiver."), "{note}");

    // The way back keeps the list view and sort of the source folder.
    let (_, listed) = page(&app, &alice, &format!("/app/explorer/chalet?v=liste&tri=taille&fait=deplace&deplace={id}&vers=cave")).await;
    assert!(listed.contains("action=\"/app/explorer/cave/deplacer?v=liste&amp;tri=taille\""), "the way back loses the view: {listed}");

    // The reverse path puts the note back in its folder, with its identifier.
    let response = app.clone().oneshot(post(&alice, "c", "chalet", "1", "cave")).await.unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let back = response.headers()["location"].to_str().unwrap().to_string();
    assert!(back.starts_with("/app/explorer/chalet?") && back.contains(&format!("sel=n%3A{id}")) && back.contains("fait=revenu"), "{back}");
    let (_, restored) = page(&app, &alice, &back).await;
    assert!(restored.contains("Note remise dans Chalet."), "{restored}");
    let chalet = names(&page(&app, &alice, "/app/explorer/chalet").await.1);
    assert!(chalet.iter().any(|n| n == "Le robinet se ferme en hiver."), "{chalet:?}");
    assert!(names(&page(&app, &alice, "/app/explorer/cave").await.1).is_empty());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A minimal ZIP archive with stored entries, for a real 3MF in the trial.
fn zip_stored(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let len = data.len() as u32;
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[tokio::test]
async fn a_3mf_part_opens_with_colors_and_pieces_and_stays_intact() {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let alice = format!("arcula_session={}; arcula_csrf=c", store.create_session("alice", 3600).unwrap());
    let (key, _) = store.create_key_full("alice", "poste", "admin", None, None).unwrap();
    let app = scratch::keep(arcula_server::router_at(store, true, path.clone()), guard);
    ok(&app, &key, "space_create", json!({ "name": "bench", "label": "Bench" })).await;
    let xml = r##"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06">
  <resources>
    <object id="2" type="model"><components><component objectid="1" p:path="/3D/Objects/object_1.model"/></components></object>
    <object id="3" type="model"><components><component objectid="1" p:path="/3D/Objects/object_2.model"/></components></object>
  </resources>
  <build><item objectid="2"/><item objectid="3" transform="1 0 0 0 1 0 0 0 1 0 0 12"/></build>
</model>"##;
    let part_one = r##"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
  <resources>
    <object id="1" type="model"><mesh><vertices>
      <vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/>
    </vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object>
  </resources>
</model>"##;
    let part_two = r##"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
  <resources>
    <object id="1" type="model"><mesh><vertices>
      <vertex x="0" y="0" z="0"/><vertex x="0" y="10" z="0"/><vertex x="0" y="0" z="10"/>
    </vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object>
  </resources>
</model>"##;
    let settings = r##"<config><object id="2"><metadata key="extruder" value="1"/></object><object id="3"><metadata key="extruder" value="2"/></object></config>"##;
    let archive = zip_stored(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("3D/3dmodel.model", xml.as_bytes()),
        ("3D/Objects/object_1.model", part_one.as_bytes()),
        ("3D/Objects/object_2.model", part_two.as_bytes()),
        ("Metadata/model_settings.config", settings.as_bytes()),
        ("Metadata/project_settings.config", br##"{"filament_colour":["#D04040","#4060D0"]}"##),
        ("Metadata/plate_1.gcode", b"G1 X0\n"),
    ]);
    let code = base64::engine::general_purpose::STANDARD.encode(&archive);
    let file = ok(&app, &key, "file_put", json!({ "space": "bench", "name": "pieces.3MF", "mime": "model/3mf", "base64": code })).await;
    let id = file["id"].as_str().or_else(|| file["ids"][0].as_str()).unwrap_or_else(|| panic!("{file}"));

    let request = Request::get(arcula_server::mem::memory_path(format!("/app/files/bench?fichier={id}")))
        .header("cookie", &alice)
        .header("accept-language", "fr-FR")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = String::from_utf8(response.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert!(body.contains("fx-view fx-3d"), "{body}");
    assert!(body.contains(&format!("data-stl=\"/app/files/bench/telecharger?fichier={id}\"")), "{body}");
    assert_eq!(body.matches("data-stl=").count(), 1, "{body}");
    assert!(body.contains("parse3mf") && body.contains("DecompressionStream") && body.contains("p:path"), "the 3MF reader is served: {body}");
    assert!(body.contains("teinteAffichage") && body.contains("PLANCHER_CLARTE"), "dark 3MF colours keep visible shading: {body}");
    assert!(body.contains("model_settings.config") && body.contains("project_settings.config"), "the Bambu colours are read: {body}");
    assert!(body.contains("data-state=\"heavy\"") && body.contains("Fichier trop lourd pour l’aperçu."), "the too-heavy sentence is served: {body}");
    assert!(body.contains("Le fichier semble abîmé ou incomplet."), "the refusal sentence is served: {body}");
    assert!(body.contains("Télécharger") && !body.contains("Pas d’aperçu pour ce type"), "{body}");
    let download = Request::get(arcula_server::mem::memory_path(format!("/app/files/bench/telecharger?fichier={id}")))
        .header("cookie", &alice)
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(download).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let got = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(got.as_ref(), archive.as_slice(), "the original archive is unchanged");
}

#[tokio::test]
async fn the_explorer_controls_are_tall_enough_to_touch() {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let alice = format!("arcula_session={}; arcula_csrf=c", store.create_session("alice", 3600).unwrap());
    let (key, _) = store.create_key_full("alice", "poste", "admin", None, None).unwrap();
    let app = scratch::keep(arcula_server::router_at(store, true, path.clone()), guard);
    ok(&app, &key, "space_create", json!({ "name": "chalet", "label": "Chalet" })).await;
    let (status, body) = page(&app, &alice, "/app/explorer/chalet").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains(".xp-seg a { display: grid; place-items: center; min-width: 44px; min-height: 44px; }"),
        "the grid/list switch reaches 44 px on a phone: {body}"
    );
    assert!(
        body.contains(".xp-sort a { display: inline-flex; gap: .25rem; align-items: center; min-height: 44px; padding: 0 .6rem; border-radius: 999px; }"),
        "the sort links reach 44 px on a phone: {body}"
    );
}
