// SPDX-License-Identifier: AGPL-3.0-only
//! Who may change the aliases: only a key that writes the whole account.
#[path = "common/scratch.rs"]
mod scratch;
use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn call(app: &axum::Router, key: &str, name: &str, args: Value) -> Result<Value, Value> {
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
    let text: Value = serde_json::from_str(
        value["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{name}: {value}")),
    )
    .unwrap();
    if value["result"]["isError"] == true {
        Err(text)
    } else {
        Ok(text)
    }
}

#[tokio::test]
async fn only_a_key_writing_the_whole_account_changes_aliases() {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let key = |name: &str, scope: &str, spaces: Option<&str>| {
        store.create_key_full("alice", name, scope, None, spaces).unwrap().0
    };
    let admin = key("owner", "admin", None);
    let writer = key("writer", "memory", None);
    let limited = [
        key("read only, one space", "memory", Some("inside:read")),
        key("read only, every space", "memory", Some("inside:read,outside:read")),
        key("writes one space", "memory", Some("inside")),
        key("writes every space by name", "memory", Some("inside,outside")),
        key("deposit", "memory", Some("inside:deposit")),
    ];
    let limited_admin = key("admin, read only", "admin", Some("inside:read,outside:read"));
    let app = scratch::keep(arcula_server::router_at(store, false, path.clone()), guard)
        .layer(axum::Extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242)))));

    let mut ids = Vec::new();
    for space in ["inside", "outside"] {
        call(&app, &admin, "space_create", json!({ "name": space })).await.unwrap();
        let written = call(&app, &admin, "remember", json!({ "space": space, "text": format!("Rules kept in {space}") }))
            .await
            .unwrap();
        ids.push(written["fact"]["id"].as_str().unwrap_or_else(|| panic!("{written}")).to_string());
    }
    let (inside, outside) = (ids[0].clone(), ids[1].clone());
    call(&app, &admin, "alias_set", json!({ "name": "house-rules", "id": outside })).await.unwrap();
    call(&app, &admin, "daily_alias_set", json!({ "alias": "work", "space": "outside" })).await.unwrap();

    for key in limited.iter().chain([&limited_admin]) {
        for (tool, args) in [
            ("alias_set", json!({ "name": "house-rules", "id": inside })),
            ("alias_set", json!({ "name": "new-name", "id": inside })),
            ("alias_remove", json!({ "name": "house-rules" })),
            ("alias_remove", json!({ "name": "no-such-alias" })),
        ] {
            let error = call(&app, key, tool, args).await.unwrap_err();
            assert_eq!(error["error"]["code"], "space_not_allowed", "{tool}: {error}");
        }
    }
    for (alias, space) in [("work", Some("inside")), ("work", None), ("other", Some("inside"))] {
        let error = call(&app, &limited_admin, "daily_alias_set", json!({ "alias": alias, "space": space }))
            .await
            .unwrap_err();
        assert_eq!(error["error"]["code"], "space_not_allowed", "{error}");
    }

    // Nothing moved.
    let followed = call(&app, &admin, "read", json!({ "id": "@house-rules" })).await.unwrap();
    assert!(followed.to_string().contains("Rules kept in outside"), "{followed}");
    assert!(call(&app, &admin, "read", json!({ "id": "@new-name" })).await.is_err());
    let routes = call(&app, &admin, "daily_alias_set", json!({ "alias": "probe", "space": "inside" })).await.unwrap();
    assert!(routes.to_string().contains(r#""work":"outside""#), "{routes}");

    // A key that writes the whole account keeps both tools.
    call(&app, &writer, "alias_set", json!({ "name": "house-rules", "id": inside })).await.unwrap();
    let followed = call(&app, &admin, "read", json!({ "id": "@house-rules" })).await.unwrap();
    assert!(followed.to_string().contains("Rules kept in inside"), "{followed}");
    call(&app, &writer, "alias_remove", json!({ "name": "house-rules" })).await.unwrap();
    assert!(call(&app, &admin, "read", json!({ "id": "@house-rules" })).await.is_err());
}
