// SPDX-License-Identifier: AGPL-3.0-only
//! A transcription task whose conversion fails must move to
//! "error", not stay "running" forever: the worker picks it up,
//! ffmpeg refuses the file, and the queue must keep going.

use arcula_core::Store;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

fn instance() -> (tempfile::TempDir, arcula_server::App, axum::Router, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let mut store = Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let key = store.create_key("alice", None).unwrap();
    let app = arcula_server::app_at(store, false, path.clone());
    let router = arcula_server::router_with_app(app.clone())
        .layer(axum::Extension(axum::extract::connect_info::ConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4242)),
        )));
    (dir, app, router, key)
}

async fn call(
    router: &axum::Router,
    key: &str,
    method: &str,
    address: &str,
    body: Value,
) -> (axum::http::StatusCode, Value) {
    let builder = axum::http::Request::builder()
        .method(method)
        .uri(address)
        .header("authorization", format!("Bearer {key}"));
    let request = if body.is_null() {
        builder.body(axum::body::Body::empty()).unwrap()
    } else {
        builder
            .header("content-type", "application/json")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap()
    };
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::String(String::from_utf8_lossy(&bytes).to_string()))
    };
    (status, value)
}

/// Bytes that no converter accepts as audio.
const NOT_AUDIO: &[u8] = b"ceci n'est pas de l'audio, et ffmpeg le dira";

#[tokio::test]
async fn a_refused_conversion_does_not_leave_the_task_running() {
    let (_dir, app, router, key) = instance();

    // The deposit of a file that is not audio: accepted like any deposit.
    let (status, start) = call(
        &router,
        &key,
        "POST",
        "/voice/upload/start",
        json!({
            "title": "Fichier refusé",
            "space": "journal",
            "size_bytes": NOT_AUDIO.len() as i64,
            "source_name": "binaire.bin",
            "mime": "application/octet-stream",
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{start}");
    let task = start["task_id"].as_str().unwrap().to_string();

    let request = axum::http::Request::builder()
        .method("PUT")
        .uri(format!("/voice/upload/{task}/0"))
        .header("authorization", format!("Bearer {key}"))
        .body(axum::body::Body::from(NOT_AUDIO.to_vec()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::NO_CONTENT);
    let (status, finish) = call(&router, &key, "POST", &format!("/voice/upload/{task}/finish"), Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{finish}");

    // The worker picks the task: conversion fails, and the task must
    // say so instead of staying "running" forever.
    let outcome = arcula_server::voice::worker_step(&app);
    assert!(outcome.is_ok(), "the worker must not stop on a refused conversion: {outcome:?}");
    assert!(outcome.unwrap(), "the task was picked up");

    let (status, result) = call(&router, &key, "GET", &format!("/voice/task/{task}"), Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(result["status"], "error", "the task must report its failure: {result}");
    assert!(
        result["error"].as_str().unwrap_or_default().contains("conversion"),
        "the message reports the refused conversion: {result}"
    );

    // The queue is not blocked: nothing left to process.
    assert!(!arcula_server::voice::worker_step(&app).unwrap(), "the queue is empty");
}
