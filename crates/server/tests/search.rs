// SPDX-License-Identifier: AGPL-3.0-only
//! Searching in a sentence, without accents or with other words, and never outside the
//! folders of the access. All notes here are synthetic.
#[path = "common/scratch.rs"]
mod scratch;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn tool(app: &axum::Router, key: &str, name: &str, args: Value) -> Value {
    let response = app
        .clone()
        .oneshot(
            Request::post("/mcp")
                .header("authorization", format!("Bearer {key}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                            "params": { "name": name, "arguments": args } })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    let text = value["result"]["content"][0]["text"].as_str().unwrap();
    assert_ne!(value["result"]["isError"], json!(true), "{text}");
    serde_json::from_str(text).unwrap()
}

/// Two folders, an admin access and one limited to the first folder.
async fn setup() -> (axum::Router, String, String) {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let (admin, _) = store.create_key_full("alice", "poste", "admin", None, None).unwrap();
    let app = scratch::keep(arcula_server::router_at(store, false, path.clone()), guard);
    for name in ["office", "private"] {
        tool(&app, &admin, "space_create", json!({ "name": name })).await;
    }
    let store = arcula_core::Store::open(&path).unwrap();
    let limited = store.create_key_full("alice", "limitee", "memory", None, Some("office")).unwrap().0;
    (app, admin, limited)
}

async fn note(app: &axum::Router, key: &str, space: &str, text: &str) -> String {
    let made = tool(app, key, "remember", json!({ "space": space, "text": text })).await;
    made["fact"]["id"].as_str().unwrap().to_string()
}

/// Ids of the hits, in order, with the approximate mark.
fn hits(out: &Value) -> Vec<(String, bool)> {
    let items = out.as_array().or_else(|| out["items"].as_array()).or_else(|| out["hits"].as_array()).unwrap();
    items
        .iter()
        .map(|hit| {
            let id = hit["fact"]["id"].as_str().or_else(|| hit["id"].as_str()).unwrap();
            (id.to_string(), {
                let near = hit["approximate"] == json!(true);
                // A percentage comes with the mark, and only with it.
                assert_eq!(near, hit["match_percent"].is_u64(), "{hit}");
                near
            })
        })
        .collect()
}

#[tokio::test]
async fn a_sentence_finds_the_note_holding_part_of_its_words() {
    let (app, key, _) = setup().await;
    let toner = note(&app, &key, "office", "Office printer: toner in the storage room").await;
    note(&app, &key, "office", "Coffee beans are ordered on Monday").await;
    for name in ["recall", "list", "memory_search"] {
        let out = tool(&app, &key, name, json!({ "query": "where do we keep the printer toner?" })).await;
        assert_eq!(hits(&out), vec![(toner.clone(), true)], "{name}");
    }
}

#[tokio::test]
async fn notes_with_every_word_come_before_partial_ones() {
    let (app, key, _) = setup().await;
    let both = note(&app, &key, "office", "The quarterly budget of the garden").await;
    let one = note(&app, &key, "office", "Garden tools, garden hose, garden gloves").await;
    for name in ["recall", "list", "memory_search"] {
        let out = tool(&app, &key, name, json!({ "query": "garden budget" })).await;
        assert_eq!(hits(&out), vec![(both.clone(), false), (one.clone(), true)], "{name}");
    }
    // A page already filled by full matches takes no partial one.
    let out = tool(&app, &key, "recall", json!({ "query": "garden budget", "limit": 1 })).await;
    assert_eq!(hits(&out), vec![(both, false)]);
    assert!(out.as_array().is_some(), "no cursor for partial matches: {out}");
}

#[tokio::test]
async fn accents_are_ignored_both_ways_and_the_excerpt_follows() {
    let (app, key, _) = setup().await;
    let long = format!("Compte rendu\n\n{}La Réunion est déplacée au jeudi.", "blabla ".repeat(60));
    let accented = note(&app, &key, "office", &long).await;
    let plain = note(&app, &key, "office", "Salle de reunion : deuxieme etage").await;
    for query in ["réunion", "reunion", "RÉUNION"] {
        for name in ["recall", "memory_search"] {
            let out = tool(&app, &key, name, json!({ "query": query })).await;
            let mut found: Vec<String> = hits(&out).into_iter().map(|(id, _)| id).collect();
            found.sort();
            let mut wanted = vec![accented.clone(), plain.clone()];
            wanted.sort();
            assert_eq!(found, wanted, "{name} {query}");
            let items = out.as_array().or_else(|| out["hits"].as_array()).unwrap();
            let cut = items.iter().find(|hit| hit["fact"]["id"] == json!(accented) || hit["id"] == json!(accented)).unwrap();
            assert!(cut["snippet"].as_str().unwrap().contains("Réunion"), "{cut}");
        }
    }
    // The exact title wins whatever the accents.
    let title = note(&app, &key, "office", "Réunion\nOrdre du jour.").await;
    let out = tool(&app, &key, "recall", json!({ "query": "reunion", "limit": 1 })).await;
    assert_eq!(hits(&out)[0].0, title);
}

#[tokio::test]
async fn birth_date_finds_born_on() {
    let (app, key, _) = setup().await;
    let born = note(&app, &key, "office", "Camille Exemple, née le 3 mai 1990").await;
    note(&app, &key, "office", "Réunion : on ne le fera pas cette journée").await;
    for query in [
        "date de naissance de Camille",
        "quelle est la date de naissance de Camille Exemple ?",
        "date de naissance",
        "Camille date of birth",
        "when was Camille born",
        "anniversaire Camille",
    ] {
        for name in ["recall", "list", "memory_search"] {
            let out = tool(&app, &key, name, json!({ "query": query })).await;
            assert_eq!(hits(&out), vec![(born.clone(), false)], "{name} {query}");
        }
    }
}

#[tokio::test]
async fn a_folder_access_finds_nothing_outside_even_partially() {
    let (app, admin, limited) = setup().await;
    let inside = note(&app, &admin, "office", "Garden hose in the shed").await;
    let outside = note(&app, &admin, "private", "Garden budget of the year").await;
    let hidden = note(&app, &admin, "private", "Camille Exemple, née le 3 mai 1990").await;
    for name in ["recall", "list", "memory_search"] {
        let out = tool(&app, &limited, name, json!({ "query": "garden budget" })).await;
        assert_eq!(hits(&out), vec![(inside.clone(), true)], "{name}");
        let out = tool(&app, &limited, name, json!({ "query": "date de naissance Camille" })).await;
        assert!(hits(&out).is_empty(), "{name}: {out}");
        // The admin access sees them.
        let out = tool(&app, &admin, name, json!({ "query": "garden budget" })).await;
        assert_eq!(hits(&out)[0], (outside.clone(), false), "{name}");
        let out = tool(&app, &admin, name, json!({ "query": "date de naissance Camille" })).await;
        assert_eq!(hits(&out), vec![(hidden.clone(), false)], "{name}");
    }
}

#[tokio::test]
async fn nothing_exact_brings_back_the_closest_notes_with_a_percentage() {
    let (app, admin, limited) = setup().await;
    let inside = note(&app, &admin, "office", "Office printer: toner in the storage room").await;
    let closer = note(&app, &admin, "private", "Invoice of the dishwasher repair").await;
    note(&app, &admin, "office", "Coffee beans are ordered on Monday").await;
    let percent = |out: &Value| {
        let items = out.as_array().or_else(|| out["items"].as_array()).or_else(|| out["hits"].as_array()).unwrap();
        items[0]["match_percent"].as_u64().unwrap()
    };
    for name in ["recall", "list", "memory_search"] {
        // A typing slip: no note holds the word as typed.
        let out = tool(&app, &admin, name, json!({ "query": "tonner" })).await;
        assert_eq!(hits(&out), vec![(inside.clone(), true)], "{name}");
        assert!((50..100).contains(&percent(&out)), "{out}");
        // A shared root.
        let out = tool(&app, &admin, name, json!({ "query": "dishwashing invoices" })).await;
        assert_eq!(hits(&out)[0], (closer.clone(), true), "{name}");
        // The more of the query a note holds, the higher its percentage.
        let one = percent(&tool(&app, &admin, name, json!({ "query": "toner zebra giraffe" })).await);
        let two = percent(&tool(&app, &admin, name, json!({ "query": "toner storage giraffe" })).await);
        assert!(one < two, "{name}: {one} {two}");
        // Nothing close: still nothing. Never a note outside the folders of the access.
        let out = tool(&app, &admin, name, json!({ "query": "zebra giraffe" })).await;
        assert!(hits(&out).is_empty(), "{name}: {out}");
        let out = tool(&app, &limited, name, json!({ "query": "dishwashing invoices" })).await;
        assert!(hits(&out).is_empty(), "{name}: {out}");
    }
}

#[tokio::test]
async fn a_short_answer_comes_before_a_long_transcript_that_mentions_the_words() {
    let (app, key, _) = setup().await;
    let answer = note(&app, &key, "office", "Boiler\nThe boiler is serviced every year in October by the plumber.").await;
    let other = "we talked about many other things and moved on to the next point of the day. ".repeat(100);
    let passing = "Someone said the boiler was serviced, a plumber joke followed, then October holidays. ".repeat(6);
    let transcript = note(&app, &key, "office", &format!("Meeting transcript\n{other}{passing}{other}")).await;
    for text in ["Groceries\nBread and apples", "Car\nWinter tyres to fit", "Garden\nCut the hedge in spring"] {
        note(&app, &key, "office", text).await;
    }
    let query = json!({ "query": "when is the boiler serviced by the plumber in October" });
    let out = tool(&app, &key, "recall", query).await;
    assert_eq!(hits(&out), [(answer, false), (transcript, false)]);
}
