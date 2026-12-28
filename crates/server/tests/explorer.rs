// SPDX-License-Identifier: AGPL-3.0-only
//! L'explorateur : tout le contenu d'un dossier, en lecture seule. Données inventées.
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
    let request = Request::get(path)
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
    ok(&app, &key, "space_create", json!({ "name": "verger", "label": "Verger" })).await;
    ok(&app, &key, "remember", json!({ "space": "chalet", "text": "Le robinet <dehors> se ferme en hiver." })).await;
    let task = ok(&app, &key, "card_add", json!({ "space": "chalet", "title": "Ramoner", "body": "Sortir les feuilles mortes." })).await;
    ok(&app, &key, "card_block", json!({ "id": task["ids"][0], "reason": "Attendre l’échelle du voisin." })).await;
    ok(&app, &key, "card_comment", json!({ "id": task["ids"][0], "text": "Prévoir la peinture bleue." })).await;
    let base = ok(&app, &key, "base_create", json!({ "space": "chalet", "name": "Arrosage", "columns": [{ "name": "plante", "kind": "text" }] })).await;
    ok(&app, &key, "base_add", json!({ "base": base["id"], "rows": [{ "values": { "plante": "Tournesol" } }] })).await;
    let code = |text: &str| base64::engine::general_purpose::STANDARD.encode(text);
    let file = ok(&app, &key, "file_put", json!({ "space": "chalet", "name": "zinc.txt", "mime": "text/plain", "base64": code("abc") })).await;
    ok(&app, &key, "file_put", json!({ "space": "chalet", "name": "meteo.app.html", "mime": "text/html", "base64": code("<p>x</p>") })).await;

    let manifest = r#"{"version":2,"title":"Suivi du potager","cards":[{"type":"kpi","title":"Goutte à goutte","aggregate":"count"}]}"#;
    let manifest_file = ok(&app, &key, "file_put", json!({ "space": "chalet", "name": "s1.dashboard.json", "mime": "application/json", "base64": code(manifest) })).await;

    // La racine mène au premier coffre ; l'onglet Fichiers est devenu l'explorateur.
    let (status, _) = page(&app, &alice, "/app/explorer").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (status, body) = page(&app, &alice, "/app/explorer/chalet").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("href=\"/app/explorer\""), "{body}");
    assert!(!body.contains("href=\"/app/files\""), "{body}");
    let listed = names(&body);
    assert_eq!(listed[0], "Potager", "folders first: {listed:?}");
    for name in ["Ramoner", "Arrosage", "Suivi du potager", "zinc.txt", "meteo.app.html"] {
        assert!(listed.iter().any(|n| n == name), "{name}: {listed:?}");
    }
    assert!(listed.iter().any(|n| n.contains("&lt;dehors&gt;")), "{listed:?}");
    assert!(!body.contains("<dehors>"), "{body}");
    assert_eq!(listed.len(), 7, "{listed:?}");

    // Une recherche, une liste triée, un élément montré puis ouvert.
    let (_, found) = page(&app, &alice, "/app/explorer/chalet?q=ZINC&v=liste").await;
    assert_eq!(names(&found), ["zinc.txt"], "{found}");
    assert!(found.contains("class=\"xp-rows\""));
    let (_, sorted) = page(&app, &alice, "/app/explorer/chalet?tri=taille").await;
    assert_eq!(names(&sorted)[0], "Potager");
    ok(&app, &key, "remember", json!({ "space": "chalet", "text": "# Hiver\nLa chaudière fuit.", "tags": ["brouillard"] })).await;
    let (_, body_search) = page(&app, &alice, "/app/explorer/chalet?q=chaudiere&v=liste").await;
    assert_eq!(names(&body_search), ["Hiver"], "la recherche du dossier lit le corps des notes: {body_search}");
    let (_, tag_search) = page(&app, &alice, "/app/explorer/chalet?q=brouillard&v=liste").await;
    assert_eq!(names(&tag_search), ["Hiver"], "la recherche du dossier lit les étiquettes des notes: {tag_search}");
    let (_, table_search) = page(&app, &alice, "/app/explorer/chalet?q=tournesol&v=liste").await;
    assert_eq!(names(&table_search), ["Arrosage"], "la recherche du dossier lit les valeurs des tableaux: {table_search}");
    let (_, table_page) = page(&app, &alice, "/app/search?q=tournesol").await;
    assert!(table_page.contains("Arrosage") && table_page.contains("Tournesol"), "la page de recherche lit les valeurs des tableaux: {table_page}");
    let weather = ok(&app, &key, "base_create", json!({ "space": "chalet", "name": "Météo", "columns": [{ "name": "bulletin", "kind": "text" }] })).await;
    let long_value = format!("{} Tsunami sur la côte.", "x".repeat(200));
    ok(&app, &key, "base_add", json!({ "base": weather["id"], "rows": [{ "values": { "bulletin": long_value } }] })).await;
    let (_, table_excerpt) = page(&app, &alice, "/app/search?q=tsunami").await;
    assert!(table_excerpt.contains("Tsunami sur la côte"), "l’extrait d’un tableau se place autour du mot trouvé: {table_excerpt}");
    let (_, dash_search) = page(&app, &alice, "/app/explorer/chalet?q=goutte&v=liste").await;
    assert_eq!(names(&dash_search), ["Suivi du potager"], "la recherche du dossier lit le contenu d’un tableau de bord: {dash_search}");
    ok(&app, &key, "remember", json!({ "space": "chalet", "text": "Panne du serveur ce matin." })).await;
    let (_, pair_page) = page(&app, &alice, "/app/search?q=panne%20serveur").await;
    assert!(pair_page.contains("Panne du serveur ce matin"), "la recherche accepte des mots séparés: {pair_page}");
    let (_, pair_folder) = page(&app, &alice, "/app/explorer/chalet?q=panne%20serveur&v=liste").await;
    assert!(names(&pair_folder).iter().any(|n| n.contains("Panne du serveur")), "la recherche du dossier accepte des mots séparés: {pair_folder}");
    ok(&app, &key, "remember", json!({ "space": "chalet", "text": "# Grelotte\nPaysage de givre." })).await;
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    ok(&app, &key, "remember", json!({ "space": "chalet", "text": "# Froid\nIl grelotte ce matin." })).await;
    let (_, rank_page) = page(&app, &alice, "/app/search?q=grelotte").await;
    let title_hit = rank_page.find("<span class=\"nt\">Grelotte</span>").expect("note de titre");
    let body_hit = rank_page.find("<span class=\"nt\">Froid</span>").expect("note de corps");
    assert!(title_hit < body_hit, "le titre trouvé passe avant le corps: {rank_page}");
    ok(&app, &key, "file_put", json!({ "space": "chalet", "name": "notes.md", "mime": "text/markdown", "base64": code("# Titre\n\nUn **granite** et [lien](https://exemple.test/granite) <b>gras</b>.\n") })).await;
    let image = ok(&app, &key, "file_put", json!({ "space": "chalet", "name": "vitrail.png", "mime": "image/png", "base64": "iVBORw0KGgo=", "note": "Verrière du grenier." })).await;
    let (_, image_page) = page(&app, &alice, "/app/search?q=verriere").await;
    let image_link = format!("/app/files/chalet?fichier={}", image["id"].as_str().unwrap());
    assert!(image_page.contains(&image_link), "la page de recherche trouve une image par sa note: {image_page}");
    let (_, md_page) = page(&app, &alice, "/app/search?q=granite").await;
    assert!(md_page.contains("granite") && !md_page.contains("https://exemple.test") && !md_page.contains("**granite**") && !md_page.contains("&lt;b&gt;"), "la recherche d’un fichier Markdown montre le texte sans balises: {md_page}");
    ok(&app, &key, "remember", json!({ "space": "chalet", "text": "# Écurie\nLes chevaux du pré. Les travaux du matin." })).await;
    for word in ["cheval", "travail"] {
        let (_, plural_page) = page(&app, &alice, &format!("/app/search?q={word}")).await;
        assert!(plural_page.contains("Écurie"), "le pluriel en -aux se retrouve par le singulier ({word}): {plural_page}");
    }
    let (_, horses_folder) = page(&app, &alice, "/app/explorer/chalet?q=cheval&v=liste").await;
    assert_eq!(names(&horses_folder), ["Écurie"], "la recherche du dossier replie aussi -al en -aux: {horses_folder}");
    ok(&app, &key, "remember", json!({ "space": "chalet", "text": "La porte d’ardoise du cœur." })).await;
    let (_, apostrophe_page) = page(&app, &alice, "/app/search?q=d%27ardoise%20coeur").await;
    assert!(apostrophe_page.contains("La porte d’ardoise du cœur."), "la recherche ignore le type d’apostrophe et la ligature: {apostrophe_page}");
    let (_, apostrophe_folder) = page(&app, &alice, "/app/explorer/chalet?q=d%27ardoise%20coeur&v=liste").await;
    assert!(names(&apostrophe_folder).iter().any(|n| n.contains("porte")), "la recherche du dossier ignore le type d’apostrophe et la ligature: {apostrophe_folder}");
    let (_, task_folder) = page(&app, &alice, "/app/explorer/chalet?q=feuilles&v=liste").await;
    assert_eq!(names(&task_folder), ["Ramoner"], "la recherche du dossier lit le corps d’une tâche: {task_folder}");
    let (_, reason_folder) = page(&app, &alice, "/app/explorer/chalet?q=echelle&v=liste").await;
    assert_eq!(names(&reason_folder), ["Ramoner"], "la recherche du dossier lit la raison d’une tâche bloquée: {reason_folder}");
    let (_, task_page) = page(&app, &alice, "/app/search?q=echelle").await;
    assert!(task_page.contains("Ramoner") && task_page.contains("Attendre l’échelle"), "la page de recherche trouve une tâche par sa raison de blocage: {task_page}");
    let (_, comment_folder) = page(&app, &alice, "/app/explorer/chalet?q=peinture&v=liste").await;
    assert_eq!(names(&comment_folder), ["Ramoner"], "la recherche du dossier lit les commentaires d’une tâche: {comment_folder}");
    let (_, comment_page) = page(&app, &alice, "/app/search?q=peinture").await;
    assert!(comment_page.contains("Ramoner") && comment_page.contains("peinture bleue"), "la page de recherche trouve une tâche par son commentaire: {comment_page}");
    let (_, task_page) = page(&app, &alice, "/app/search?q=feuilles").await;
    assert!(task_page.contains("Ramoner") && task_page.contains("/carte/"), "la page de recherche trouve une tâche par son corps: {task_page}");
    let (_, dash_page) = page(&app, &alice, "/app/search?q=goutte").await;
    let dash_href = format!("/app/dashboard/chalet/{}", manifest_file["id"].as_str().unwrap());
    assert!(dash_page.contains("Suivi du potager") && dash_page.contains(&dash_href), "la page de recherche montre le tableau de bord: {dash_page}");
    assert!(!dash_page.contains("s1.dashboard.json"), "le manifeste reste caché sous son tableau de bord: {dash_page}");
    let code_html = base64::engine::general_purpose::STANDARD.encode(&format!("<div class=\"secret\"><p>{}</p><p>Étage du cellier</p></div><script>var mot = brique;</script>", "x".repeat(200)));
    ok(&app, &key, "file_put", json!({ "space": "chalet", "name": "recette.html", "mime": "text/html", "base64": code_html })).await;
    let (_, searched) = page(&app, &alice, "/app/search?q=cellier").await;
    assert!(searched.contains("recette.html") && searched.contains("Étage du cellier"), "{searched}");
    assert!(!searched.contains("var mot") && !searched.contains("class=\"secret\""), "{searched}");
    let (_, folder_page) = page(&app, &alice, "/app/search?q=verger").await;
    assert!(folder_page.contains("/app/explorer/verger") && folder_page.contains(">Verger</a>"), "la page de recherche trouve un dossier par son nom: {folder_page}");
    let (_, unaccented) = page(&app, &alice, "/app/search?q=etage").await;
    assert!(unaccented.contains("recette.html") && unaccented.contains("Étage du cellier"), "sans accent: {unaccented}");
    let long_note = format!("Journal\n{} Boussole du grenier.", "x".repeat(200));
    ok(&app, &key, "remember", json!({ "space": "chalet", "text": long_note })).await;
    let (_, note_page) = page(&app, &alice, "/app/search?q=boussole").await;
    assert!(note_page.contains("Boussole du grenier"), "la page de recherche montre l’extrait autour du mot de la note: {note_page}");
    let (_, note_folder) = page(&app, &alice, "/app/explorer/chalet?q=boussole&v=liste").await;
    assert!(names(&note_folder).iter().any(|n| n == "Journal") && note_folder.contains("Boussole du grenier"), "le dossier montre l’extrait autour du mot de la note: {note_folder}");
    let (_, script) = page(&app, &alice, "/app/search?q=brique").await;
    assert!(!script.contains("recette.html"), "le texte des balises script ne doit pas être trouvé: {script}");
    let (_, inside) = page(&app, &alice, "/app/explorer/chalet?q=cellier&v=liste").await;
    assert_eq!(names(&inside), ["recette.html"], "la recherche du dossier lit le texte extrait: {inside}");
    let (_, inside_unaccented) = page(&app, &alice, "/app/explorer/chalet?q=etage&v=liste").await;
    assert_eq!(names(&inside_unaccented), ["recette.html"], "sans accent dans le dossier: {inside_unaccented}");
    let (_, hidden) = page(&app, &alice, "/app/explorer/chalet?q=brique&v=liste").await;
    assert!(!names(&hidden).iter().any(|n| n == "recette.html"), "le script reste invisible dans le dossier: {hidden}");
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

    ok(&app, &key, "file_put", json!({ "space": "chalet", "name": "souche.txt", "base64": "YmV0", "note": "facture ardoise" })).await;
    let (_, by_note) = page(&app, &alice, "/app/search?q=ardoise").await;
    assert!(by_note.contains("souche.txt") && by_note.contains("facture ardoise"), "la recherche lit la note du fichier: {by_note}");
    let (_, folder_by_note) = page(&app, &alice, "/app/explorer/chalet?q=ardoise&v=liste").await;
    assert!(names(&folder_by_note).iter().any(|name| name == "souche.txt"), "la recherche du dossier lit la note du fichier: {folder_by_note}");
    for index in 0..51 {
        ok(&app, &key, "file_put", json!({ "space": "chalet", "name": format!("vague-{index:02}.txt"), "base64": "bWVy" })).await;
    }
    let (_, capped) = page(&app, &alice, "/app/search?q=vague").await;
    assert!(capped.contains("Seuls les 50 fichiers"), "le plafond des fichiers est dit: {capped}");
    assert_eq!(capped.matches("vague-").count(), 50, "{capped}");

    // Un autre compte ne voit rien de ce coffre.
    let (status, other) = page(&app, &bruno, "/app/explorer/chalet").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!other.contains("zinc.txt"));
    let (status, _) = page(&app, &alice, "/app/explorer/inconnu").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = page(&app, "", "/app/explorer/chalet").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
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

    let request = Request::get(format!("/app/files/bench?fichier={id}"))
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
    assert!(body.contains(&format!("<script nonce=\"{nonce}\">// Visionneuse STL")), "{body}");
    assert!(policy.contains("default-src 'none'") && policy.contains("connect-src 'self'"), "{policy}");
    let script = body.split("// Visionneuse STL").nth(1).unwrap().split("</script>").next().unwrap();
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

    // Dans le dossier, un rapport se nomme et renvoie à sa page de fichier seul.
    let (_, folder) = page(&app, &alice, "/app/explorer/plans").await;
    assert!(folder.contains("Rapport") && folder.contains("Compte rendu du mois.html"), "{folder}");
    let (_, shown) = page(&app, &alice, &format!("/app/explorer/plans?sel=f:{id}")).await;
    assert!(shown.contains("class=\"xp-panel\"") && shown.contains(&format!("href=\"/app/files/plans?fichier={id}\"")), "{shown}");

    // Le fichier s'ouvre seul, dans un cadre isolé : aucun pont vers Scribe.
    let (status, body) = page(&app, &alice, &format!("/app/files/plans?fichier={id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains(&format!("src=\"/app/files/plans/rapport?fichier={id}\"")), "{body}");
    assert!(body.contains("sandbox=\"allow-scripts\"") && body.contains("referrerpolicy=\"no-referrer\""), "{body}");
    assert!(!body.contains("data-api=") && !body.contains("arcula.call"), "aucun pont : {body}");

    // Le rapport sort tel quel, sous une règle qui ne laisse sortir aucun appel.
    let request = Request::get(format!("/app/files/plans/rapport?fichier={id}"))
        .header("cookie", &alice)
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let policy = response.headers()["content-security-policy"].to_str().unwrap().to_string();
    assert!(policy.contains("default-src 'none'") && policy.contains("form-action 'none'"), "{policy}");
    assert!(!policy.contains("connect-src") && !policy.contains("allow-same-origin"), "rien à joindre : {policy}");
    assert_eq!(response.headers()["content-disposition"], "inline");
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    let got = String::from_utf8(response.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert_eq!(got, report, "l'original n'est pas retouché");

    // Un autre compte ne lit ni le rapport ni sa page.
    let (status, _) = page(&app, &bruno, &format!("/app/files/plans/rapport?fichier={id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = page(&app, &bruno, &format!("/app/files/plans?fichier={id}")).await;
    assert_ne!(status, StatusCode::OK);

    // L'original reste téléchargeable, octet pour octet.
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

/// Renommer une note garde son identifiant et son texte, s'annule, et reste chez son compte.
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

    // L'annulation renvoie le titre d'avant, ici vide : le nom retrouve celui tiré du texte.
    let undo = renamed.split("class=\"xp-done\"").nth(1).unwrap();
    let previous = undo.split("name=\"titre\" value=\"").nth(1).unwrap().split('"').next().unwrap().replace(' ', "+");
    let (status, _) = send(&app, post(&alice, "c", &previous)).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(names(&page(&app, &alice, "/app/explorer/chalet").await.1), before);

    // L'annulation le dit, sans annoncer un renommage.
    let request = post(&alice, "c", "Cave&annule=1");
    let response = app.clone().oneshot(request).await.unwrap();
    let back = response.headers()["location"].to_str().unwrap().to_string();
    assert!(back.ends_with("&fait=annule"), "{back}");
    let (_, restored) = page(&app, &alice, &format!("/app/explorer/chalet?sel=n:{id}&fait=annule")).await;
    assert!(restored.contains("Ancien nom rétabli.") && !restored.contains("Note renommée."), "{restored}");

    // La liste et le tri choisis restent apres un renommage.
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
    // Restaurer deux fois ne fait rien de plus.
    let (status, _) = send(&app, post(&alice, "c", "restaurer")).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

/// Déplacer une note vers un autre dossier dit qui pourra la lire après,
/// garde son identifiant et son texte, puis revient par le chemin inverse.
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
    assert!(shown.contains("Déplacer…"), "menu Déplacer absent : {shown}");
    assert!(shown.contains(r#"<option value="cave">Cave</option>"#), "{shown}");

    // La confirmation nomme les lecteurs d'avant et d'après, sans le dépôt seul.
    let (_, confirm) = page(&app, &alice, &format!("/app/explorer/chalet?sel=n:{id}&aller=cave")).await;
    assert!(confirm.contains("Les lecteurs changent"), "{confirm}");
    assert!(confirm.contains("Aujourd’hui : vous, poste, cle-chalet et Assistant."), "{confirm}");
    assert!(confirm.contains("Après le déplacement : vous, poste, cle-cave et Assistant."), "{confirm}");
    let request = Request::get(format!("/app/explorer/chalet?sel=n:{id}&aller=cave"))
        .header("cookie", &alice)
        .header("accept-language", "en-US")
        .body(Body::empty())
        .unwrap();
    let (_, english) = send(&app, request).await;
    assert!(english.contains("Now: you, poste, cle-chalet and Assistant."), "{english}");
    assert!(english.contains("After the move: you, poste, cle-cave and Assistant."), "{english}");
    assert!(!confirm.contains("depot-cave"), "une clé de dépôt ne lit pas : {confirm}");
    assert!(confirm.contains("Liens et alias inchangés."), "{confirm}");
    assert!(confirm.contains("Déplacer et partager"), "{confirm}");
    assert!(confirm.contains("action=\"/app/explorer/chalet/deplacer\""), "{confirm}");
    assert!(confirm.contains("name=\"vers\" value=\"cave\""), "{confirm}");

    let (_, same) = page(&app, &alice, &format!("/app/explorer/chalet?sel=n:{id}&aller=chalet")).await;
    assert!(same.contains("Choisissez un autre dossier que celui-ci."), "{same}");
    let (_, gone) = page(&app, &alice, &format!("/app/explorer/chalet?sel=n:{id}&aller=inconnu")).await;
    assert!(gone.contains("Ce dossier n’existe plus."), "{gone}");

    let post = |cookie: &str, token: &str, vers: &str, retour: &str, space: &str| {
        Request::post(format!("/app/explorer/{space}/deplacer"))
            .header("cookie", cookie)
            .header("accept-language", "fr-FR")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(format!("csrf={token}&id={id}&vers={vers}&retour={retour}")))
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

    // Le chemin inverse remet la note dans son dossier, avec son identifiant.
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

    let request = Request::get(format!("/app/files/bench?fichier={id}"))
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
    let telechargement = Request::get(format!("/app/files/bench/telecharger?fichier={id}"))
        .header("cookie", &alice)
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(telechargement).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let got = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(got.as_ref(), archive.as_slice(), "the original archive is unchanged");
}
