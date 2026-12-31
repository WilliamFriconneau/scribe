// SPDX-License-Identifier: AGPL-3.0-only
//! Moving configured roots under a personal parent keeps feed groups, notes, access and guard.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use tower::ServiceExt;

const WORK: &[&str] = &["MARKER-WORK-DEV", "MARKER-WORK-SUB", "MARKER-WORK-COMPANY"];
const AGENTS: &[&str] = &["MARKER-AGENTS"];
const MINE: &[&str] = &["MARKER-MINE-HEALTH", "MARKER-MINE-HOME", "MARKER-MINE-FINANCES"];

async fn tool(app: &axum::Router, key: &str, name: &str, args: Value) -> (bool, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::post("/mcp")
                .header("authorization", format!("Bearer {key}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                        "params": { "name": name, "arguments": args }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    let text = value["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{name}: {value}"));
    (value["result"]["isError"].as_bool().unwrap_or(false), serde_json::from_str(text).unwrap())
}

async fn ok(app: &axum::Router, key: &str, name: &str, args: Value) -> Value {
    let (error, out) = tool(app, key, name, args).await;
    assert!(!error, "{name}: {out}");
    out
}

async fn view(app: &axum::Router, cookie: &str, query: &str) -> String {
    let route = if query.is_empty() { "/app".to_string() } else { format!("/app?vue={query}") };
    let response = app
        .clone()
        .oneshot(
            Request::get(arcula_server::mem::memory_path(&route))
                .header("cookie", cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "{route}");
    String::from_utf8(response.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap()
}

async fn feeds(app: &axum::Router, cookie: &str) -> BTreeMap<&'static str, BTreeSet<&'static str>> {
    let views: [(&str, &str); 4] = [
        ("all", ""),
        ("mine", "mes-notes"),
        ("agents", "agents"),
        ("work", "travail"),
    ];
    let mut found = BTreeMap::new();
    for (name, query) in views {
        let page = view(app, cookie, query).await;
        let mut markers = BTreeSet::new();
        for marker in WORK.iter().chain(AGENTS).chain(MINE) {
            if page.contains(marker) {
                markers.insert(*marker);
            }
        }
        found.insert(name, markers);
    }
    found
}

#[tokio::test]
async fn moving_configured_roots_under_a_personal_parent_keeps_feeds_access_and_notes() {
    std::env::set_var("ARCULA_FEED_WORK_ROOTS", "dev,company");
    std::env::set_var("ARCULA_FEED_AGENT_ROOTS", "assistants");
    std::env::set_var("ARCULA_FEED_WORK_WORDS", "");
    std::env::set_var("ARCULA_GUARD", "dev");
    std::env::set_var("ARCULA_GUARD_MODE", "refuse");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let admin = store.create_key("alice", None).unwrap();
    let dev_key = store.create_key_full("alice", "dev-key", "memory", None, Some("dev")).unwrap().0;
    let home_key = store.create_key_full("alice", "home-key", "memory", None, Some("home")).unwrap().0;
    let cookie = format!("arcula_session={}; arcula_csrf=c", store.create_session("alice", 3600).unwrap());
    let app = arcula_server::router_at(store, true, path);

    for (name, parent) in [
        ("dev", None),
        ("dev-proj", Some("dev")),
        ("company", None),
        ("health", None),
        ("home", None),
        ("finances", None),
        ("assistants", None),
    ] {
        let mut args = json!({ "name": name });
        if let Some(parent) = parent {
            args["parent"] = json!(parent);
        }
        ok(&app, &admin, "space_create", args).await;
    }

    let mut note_ids = BTreeMap::new();
    for (space, title) in [
        ("dev", "MARKER-WORK-DEV"),
        ("dev-proj", "MARKER-WORK-SUB"),
        ("company", "MARKER-WORK-COMPANY"),
        ("health", "MARKER-MINE-HEALTH"),
        ("home", "MARKER-MINE-HOME"),
        ("finances", "MARKER-MINE-FINANCES"),
        ("assistants", "MARKER-AGENTS"),
    ] {
        let out = ok(&app, &admin, "remember", json!({ "space": space, "text": format!("{title}\nFictional content.") })).await;
        note_ids.insert(title, out["fact"]["id"].as_str().unwrap().to_string());
    }

    let before = feeds(&app, &cookie).await;
    let work: BTreeSet<&str> = WORK.iter().copied().collect();
    let agents: BTreeSet<&str> = AGENTS.iter().copied().collect();
    let mine: BTreeSet<&str> = MINE.iter().copied().collect();
    assert_eq!(before["work"], work);
    assert_eq!(before["agents"], agents);
    assert_eq!(before["mine"], mine);
    let all: BTreeSet<&str> = work.union(&agents).copied().chain(mine.iter().copied()).collect();
    assert_eq!(before["all"], all);

    // Before the move: scoped keys see their space only, and the guard refuses a personal identifier in dev.
    assert!(ok(&app, &dev_key, "list", json!({ "space": "dev" })).await["items"].as_array().unwrap().iter().any(|n| n["id"] == note_ids["MARKER-WORK-DEV"]));
    let (denied, out) = tool(&app, &dev_key, "list", json!({ "space": "home" })).await;
    assert!(denied && out["error"]["code"] == "space_not_allowed", "{out}");
    assert!(ok(&app, &home_key, "list", json!({ "space": "home" })).await["items"].as_array().unwrap().iter().any(|n| n["id"] == note_ids["MARKER-MINE-HOME"]));
    let (denied, out) = tool(&app, &home_key, "list", json!({ "space": "dev" })).await;
    assert!(denied && out["error"]["code"] == "space_not_allowed", "{out}");
    for space in ["dev", "dev-proj"] {
        let (denied, out) = tool(&app, &admin, "remember", json!({ "space": space, "text": "Sheet\ncontact fiction@example.test" })).await;
        assert!(denied && out["error"]["code"] == "personal_data", "{space}: {out}");
    }

    ok(&app, &admin, "space_create", json!({ "name": "personal" })).await;
    for name in ["dev", "company", "health", "home", "finances"] {
        ok(&app, &admin, "space_move", json!({ "name": name, "parent": "personal" })).await;
    }

    // After the move: every feed view holds exactly the same markers, with no crossing.
    let after = feeds(&app, &cookie).await;
    assert_eq!(after, before, "feeds changed after nesting");
    assert_eq!(after["work"], work);
    assert_eq!(after["agents"], agents);
    assert_eq!(after["mine"], mine);

    // The notes kept their id, text and space; the scoped keys and the guard still behave the same.
    for (marker, id) in &note_ids {
        let read = ok(&app, &admin, "read", json!({ "id": id })).await;
        let space = match *marker {
            "MARKER-WORK-DEV" => "dev",
            "MARKER-WORK-SUB" => "dev-proj",
            "MARKER-WORK-COMPANY" => "company",
            "MARKER-MINE-HEALTH" => "health",
            "MARKER-MINE-HOME" => "home",
            "MARKER-MINE-FINANCES" => "finances",
            _ => "assistants",
        };
        assert_eq!(read["space"], space, "{marker}");
        assert!(read["text"].as_str().unwrap().starts_with(marker), "{marker}: {read}");
    }
    assert!(ok(&app, &dev_key, "list", json!({ "space": "dev" })).await["items"].as_array().unwrap().iter().any(|n| n["id"] == note_ids["MARKER-WORK-DEV"]));
    let (denied, out) = tool(&app, &dev_key, "list", json!({ "space": "home" })).await;
    assert!(denied && out["error"]["code"] == "space_not_allowed", "{out}");
    assert!(ok(&app, &home_key, "list", json!({ "space": "home" })).await["items"].as_array().unwrap().iter().any(|n| n["id"] == note_ids["MARKER-MINE-HOME"]));
    let (denied, out) = tool(&app, &home_key, "list", json!({ "space": "dev" })).await;
    assert!(denied && out["error"]["code"] == "space_not_allowed", "{out}");
    for space in ["dev", "dev-proj"] {
        let (denied, out) = tool(&app, &admin, "remember", json!({ "space": space, "text": "Sheet\ncontact fiction@example.test" })).await;
        assert!(denied && out["error"]["code"] == "personal_data", "{space}: {out}");
    }
}
