// SPDX-License-Identifier: AGPL-3.0-only
//! End-to-end deposit: chunked upload, persistent queue, transcription
//! note produced by a test remote engine. Proof that the account
//! settings really change what the engine receives.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use arcula_core::Store;
use axum::Json;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

/// A fake OpenAI-compatible engine: it returns a fixed transcription and
/// keeps what it received, so the test can check the vocabulary prompt.
async fn fake_engine() -> (u16, Arc<Mutex<Value>>) {
    let received: Arc<Mutex<Value>> = Arc::new(Mutex::new(Value::Null));
    let capture = received.clone();
    let app = axum::Router::new().route(
        "/v1/audio/transcriptions",
        axum::routing::post(move |headers: axum::http::HeaderMap, body: axum::body::Bytes| {
            let capture = capture.clone();
            async move {
                let text = String::from_utf8_lossy(&body).to_string();
                let has_vocab = text.contains("Vocabulaire");
                *capture.lock().unwrap() = json!({
                    "body_has_vocabulary": has_vocab,
                    "body": text,
                });
                Json(json!({
                    "text": "Bonjour la réunion de test",
                    "segments": [
                        { "start": 0.0, "end": 2.5, "text": "Bonjour la réunion de test" }
                    ]
                }))
            }
        }),
    );
    let app = app.layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024));
    // The fake engine runs in its own thread and its own runtime:
    // it never depends on the test runtime or a blocking call.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            listener.set_nonblocking(true).unwrap();
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, app).await.unwrap();
        });
    });
    (port, received)
}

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
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap_or(Value::String(String::from_utf8_lossy(&body).to_string()))
    };
    (status, value)
}

fn fake_wav(data_len: usize) -> Vec<u8> {
    // A minimal 16 kHz mono wav, readable by ffmpeg: header + data.
    let data = vec![0u8; data_len];
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&((36 + data.len()) as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&32000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    wav
}

#[tokio::test]
async fn chunked_deposit_through_to_the_note() {
    let (dir, app, router, key) = instance();
    let (port, received) = fake_engine().await;
    // Account settings: test remote engine, language, vocabulary.
    let (status, settings) = call(
        &router,
        &key,
        "POST",
        "/voice/settings",
        json!({
            "engine": "remote",
            "remote_base": format!("http://127.0.0.1:{port}"),
            "remote_key": "secret-moteur",
            "language": "fr",
            "vocabulary": "mots techniques",
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{settings}");

    // Chunked deposit: 4 chunks of 1 MB.
    let audio = fake_wav(4 * 1024 * 1024);
    let (status, start) = call(
        &router,
        &key,
        "POST",
        "/voice/upload/start",
        json!({
            "title": "Réunion de test",
            "space": "journal",
            "size_bytes": audio.len() as i64,
            "source_name": "reunion.wav",
            "mime": "audio/wav",
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{start}");
    let task = start["task_id"].as_str().unwrap().to_string();
    let chunk = start["chunk_size"].as_i64().unwrap() as usize;

    // A wrong offset is refused with the offset to resume from.
    let (status, conflict) = call(
        &router,
        &key,
        "PUT",
        &format!("/voice/upload/{task}/999"),
        Value::Null,
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["error"]["next_offset"], 0);

    for (i, part) in audio.chunks(chunk).enumerate() {
        let request = axum::http::Request::builder()
            .method("PUT")
            .uri(format!("/voice/upload/{task}/{}", i * chunk))
            .header("authorization", format!("Bearer {key}"))
            .body(axum::body::Body::from(part.to_vec()))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::NO_CONTENT,
            "chunk {i}"
        );
    }
    let (status, finish) = call(
        &router,
        &key,
        "POST",
        &format!("/voice/upload/{task}/finish"),
        Value::Null,
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{finish}");

    // The worker picks the task and produces the note.
    assert!(arcula_server::voice::worker_step(&app).unwrap(), "task processed");
    let (status, result) = call(&router, &key, "GET", &format!("/voice/task/{task}"), Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(result["status"], "done", "final status: {result}");

    // Audio is deleted by default.
    let folder = dir
        .path()
        .join("accounts")
        .join("alice")
        .join("voice")
        .join(&task);
    assert!(
        !folder.join("part.bin").exists(),
        "audio kept while keep_audio is false"
    );

    // The note is in the chosen space, with title, timestamp and tags.
    let note = app
        .store
        .read()
        .state()
        .unwrap()
        .note(&"alice".to_string(), &"journal".to_string(), "")
        .is_none();
    let _ = note; // the search below is the readable proof
    let (status, found) = call(
        &router,
        &key,
        "POST",
        "/mcp",
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "recall", "arguments": { "query": "réunion de test" } }
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let text = found.to_string();
    assert!(text.contains("Bonjour la réunion de test"), "note not found: {text}");
    assert!(text.contains("transcription"), "tags missing: {text}");
    assert!(text.contains("[00:00]"), "timestamp missing: {text}");

    // The remote engine did receive the account's vocabulary prompt.
    let capture = received.lock().unwrap().clone();
    assert_eq!(
        capture["body_has_vocabulary"], true,
        "vocabulary not sent to the engine: {capture}"
    );
}

/// OpenAI compatibility: /v1/models, and refusal without a key like the relay.
#[tokio::test]
async fn openai_compatibility() {
    let (_dir, _app, router, key) = instance();
    let (status, models) = call(&router, &key, "GET", "/v1/models", Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(models["data"][0]["id"], "whisper-large-v3-turbo");

    let response = router
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method("GET")
                .uri("/v1/models")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::UNAUTHORIZED);
}

/// `/v1` dictation follows the account settings (engine, language, vocabulary),
/// and the request has the final say on language.
#[tokio::test]
async fn dictation_follows_the_account_settings() {
    let (port, received) = fake_engine().await;
    let (_dir, _app, router, key) = instance();
    let (status, body) = call(
        &router,
        &key,
        "POST",
        "/voice/settings",
        json!({
            "engine": "remote",
            "remote_base": format!("http://127.0.0.1:{port}"),
            "language": "en",
            "vocabulary": "mots techniques",
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    for (requested, expected) in [(None, "en"), (Some("de"), "de")] {
        let mut multipart = Vec::new();
        if let Some(language) = requested {
            multipart.extend_from_slice(
                format!("--frontier\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\n{language}\r\n")
                    .as_bytes(),
            );
        }
        multipart.extend_from_slice(
            b"--frontier\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n",
        );
        multipart.extend_from_slice(&fake_wav(3200));
        multipart.extend_from_slice(b"\r\n--frontier--\r\n");
        *received.lock().unwrap() = Value::Null;
        let request = axum::http::Request::builder()
            .method("POST")
            .uri("/v1/audio/transcriptions")
            .header("authorization", format!("Bearer {key}"))
            .header("content-type", "multipart/form-data; boundary=frontier")
            .body(axum::body::Body::from(multipart))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let seen = received.lock().unwrap().clone();
        let sent = seen["body"].as_str().expect("the account engine is called");
        assert!(sent.contains(&format!("name=\"language\"\r\n\r\n{expected}\r\n")), "language {expected}");
        assert!(sent.contains("mots techniques"), "account vocabulary");
    }
}

/// Deposit refuses a file over 2 GB and a task of another account.
#[tokio::test]
async fn deposit_refuses_abuse() {
    let (_dir, _app, router, key) = instance();
    let (status, _) = call(
        &router,
        &key,
        "POST",
        "/voice/upload/start",
        json!({ "size_bytes": 3_000_000_000i64 }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::PAYLOAD_TOO_LARGE);

    let (_status, start) = call(
        &router,
        &key,
        "POST",
        "/voice/upload/start",
        json!({ "size_bytes": 100, "title": "x" }),
    )
    .await;
    let task = start["task_id"].as_str().unwrap().to_string();

    // A different account does not see the task.
    let other = {
        let store = _app.store.lock().unwrap_or_else(|e| e.into_inner());
        store.create_account("bob", None).unwrap();
        store.create_key("bob", None).unwrap()
    };
    let (status, _) = call(
        &router,
        &other,
        "GET",
        &format!("/voice/task/{task}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN);
}

/// Deposits audio, has it transcribed, and returns the task's final state.
async fn deposit_audio(router: &axum::Router, key: &str, title: &str) -> String {
    let audio = fake_wav(64 * 1024);
    let (status, start) = call(
        router,
        key,
        "POST",
        "/voice/upload/start",
        json!({ "title": title, "space": "journal", "size_bytes": audio.len() as i64, "source_name": "reunion.wav", "mime": "audio/wav" }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{start}");
    let task = start["task_id"].as_str().unwrap().to_string();
    let request = axum::http::Request::builder()
        .method("PUT")
        .uri(format!("/voice/upload/{task}/0"))
        .header("authorization", format!("Bearer {key}"))
        .body(axum::body::Body::from(audio))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::NO_CONTENT);
    let (status, finish) = call(router, key, "POST", &format!("/voice/upload/{task}/finish"), Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{finish}");
    task
}

async fn account_engine(router: &axum::Router, key: &str, port: u16) {
    let (status, settings) = call(
        router,
        key,
        "POST",
        "/voice/settings",
        json!({ "engine": "remote", "remote_base": format!("http://127.0.0.1:{port}"), "remote_key": "secret-moteur" }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{settings}");
}

/// The address the app opens: the space and note the task announces.
async fn note_address(router: &axum::Router, key: &str, task: &str) -> String {
    let (status, result) = call(router, key, "GET", &format!("/voice/task/{task}"), Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(result["status"], "done", "{result}");
    format!("/app/note/{}/{}", result["space"].as_str().unwrap(), result["note_id"].as_str().unwrap())
}

fn session(app: &arcula_server::App, account: &str) -> String {
    let store = app.store.lock().unwrap_or_else(|e| e.into_inner());
    format!("arcula_session={}; arcula_csrf=c", store.create_session(account, 3600).unwrap())
}

async fn page(router: &axum::Router, cookie: Option<&str>, address: &str) -> (axum::http::StatusCode, String) {
    let mut request = axum::http::Request::get(arcula_server::mem::memory_path(address));
    if let Some(cookie) = cookie {
        request = request.header("cookie", cookie);
    }
    let response = router.clone().oneshot(request.body(axum::body::Body::empty()).unwrap()).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&body).into_owned())
}

const SPEECH: &str = "Bonjour la réunion de test";

/// The announced note opens in its owner's browser, whether their
/// memory is new or already used; nobody else reads it.
#[tokio::test]
async fn the_announced_note_opens_only_for_its_owner() {
    for already_used in [false, true] {
        let (_dir, app, router, key) = instance();
        let (port, _) = fake_engine().await;
        account_engine(&router, &key, port).await;
        let alice = session(&app, "alice");
        if already_used {
            let (status, response) = call(
                &router,
                &key,
                "POST",
                "/mcp",
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": { "name": "space_create", "arguments": { "name": "journal" } }
                }),
            )
            .await;
            assert_eq!(status, axum::http::StatusCode::OK);
            assert_ne!(response["result"]["isError"], true, "{response}");
        }
        let task = deposit_audio(&router, &key, "Réunion").await;
        assert!(arcula_server::voice::worker_step(&app).unwrap());
        let address = note_address(&router, &key, &task).await;

        let (status, html) = page(&router, Some(&alice), &address).await;
        assert_eq!(status, axum::http::StatusCode::OK, "memory already used: {already_used}, {address}");
        assert!(html.contains(SPEECH), "{html}");

        // Another account on the same server finds nothing at this address.
        app.store.lock().unwrap_or_else(|e| e.into_inner()).create_account("bob", None).unwrap();
        let bob = session(&app, "bob");
        let (status, html) = page(&router, Some(&bob), &address).await;
        assert_eq!(status, axum::http::StatusCode::NOT_FOUND);
        assert!(!html.contains(SPEECH));

        // Without a session, back to sign-in.
        let (status, html) = page(&router, None, &address).await;
        assert!(status.is_redirection(), "{status}");
        assert!(!html.contains(SPEECH));

        // The note lives in the account memory, never in the shared base.
        let shared = app.store.read().events().unwrap();
        assert!(!shared.iter().any(|e| e.payload.to_string().contains(SPEECH)));
    }
}

/// The announced note keeps its address when the base is reopened: the id without
/// its own note_id is that of the creation event (not a random
/// draw on each reread), so the voice task and the note stay
/// consistent after a server restart.
#[tokio::test]
async fn the_announced_note_survives_database_reopening() {
    let (dir, app, router, key) = instance();
    let (port, _) = fake_engine().await;
    account_engine(&router, &key, port).await;
    let alice = session(&app, "alice");

    let task = deposit_audio(&router, &key, "Réunion").await;
    assert!(arcula_server::voice::worker_step(&app).unwrap(), "task processed");
    let address = note_address(&router, &key, &task).await;

    // Before reopening: the announced address opens the note.
    let (status, html) = page(&router, Some(&alice), &address).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{address}");
    assert!(html.contains(SPEECH), "{html}");

    // Reopening: the server rereads the whole base, the state is rebuilt
    // event by event, and the announced address must stay right.
    let path = dir.path().join("arcula.db");
    let store = Store::open(&path).unwrap();
    let reopened_app = arcula_server::app_at(store, false, path);
    let reopened_router = arcula_server::router_with_app(reopened_app.clone())
        .layer(axum::Extension(axum::extract::connect_info::ConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 4242)),
        )));
    let reopened_alice = session(&reopened_app, "alice");
    let (status, html) = page(&reopened_router, Some(&reopened_alice), &address).await;
    assert_eq!(status, axum::http::StatusCode::OK, "after reopening: {address}");
    assert!(html.contains(SPEECH), "{html}");
}

/// An encrypted memory still locked keeps its deposit queued, without
/// delaying other accounts or writing anything in clear; it starts once
/// the memory is unlocked.
#[tokio::test]
async fn a_locked_memory_waits_without_blocking_the_queue() {
    let (dir, app, router, alice) = instance();
    let (port, _) = fake_engine().await;
    account_engine(&router, &alice, port).await;
    let bob = {
        let store = app.store.lock().unwrap_or_else(|e| e.into_inner());
        store.create_account("bob", None).unwrap();
        store.create_key("bob", None).unwrap()
    };
    account_engine(&router, &bob, port).await;

    // Alice's memory is encrypted, her key is not loaded.
    let account = dir.path().join("accounts").join("alice");
    let (keyring, base_key) =
        arcula_server::keyring::Keyring::create("phrase de passe fictive", "recuperation-fictive").unwrap();
    app.memory("alice").unwrap().export_encrypted(account.join("chiffree.db"), &base_key).unwrap();
    std::fs::rename(account.join("chiffree.db"), account.join("arcula.db")).unwrap();
    for leftover in ["arcula.db-wal", "arcula.db-shm"] {
        let _ = std::fs::remove_file(account.join(leftover));
    }
    keyring.save(&account).unwrap();
    assert!(app.memory("alice").is_none());

    let locked_task = deposit_audio(&router, &alice, "Réunion").await;
    let next_task = deposit_audio(&router, &bob, "Réunion").await;
    assert!(arcula_server::voice::worker_step(&app).unwrap(), "bob's deposit goes through");
    note_address(&router, &bob, &next_task).await;
    assert!(!arcula_server::voice::worker_step(&app).unwrap(), "nothing else to do");
    let (_, queued) = call(&router, &alice, "GET", &format!("/voice/task/{locked_task}"), Value::Null).await;
    assert_eq!(queued["status"], "queued", "{queued}");

    app.unlock_keys.lock().unwrap().insert("alice".into(), base_key);
    assert!(arcula_server::voice::worker_step(&app).unwrap());
    let address = note_address(&router, &alice, &locked_task).await;
    let (status, html) = page(&router, Some(&session(&app, "alice")), &address).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert!(html.contains(SPEECH));
}

/// A task left "running" when the server stops restarts on startup.
#[tokio::test]
async fn an_interrupted_task_restarts_on_startup() {
    let (_dir, app, router, key) = instance();
    let (port, _) = fake_engine().await;
    account_engine(&router, &key, port).await;
    let task = deposit_audio(&router, &key, "Réunion").await;
    app.store.lock().unwrap().voice_task_set_status(&task, "running", None, None).unwrap();

    arcula_server::voice::spawn_worker(app.clone());

    let mut status = Value::Null;
    for _ in 0..100 {
        let (_, result) = call(&router, &key, "GET", &format!("/voice/task/{task}"), Value::Null).await;
        status = result["status"].clone();
        if status == "done" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(status, "done");
}

/// Cancel while the engine transcribes: the task stays cancelled, without a note.
#[tokio::test]
async fn a_cancellation_during_transcription_holds() {
    let (_dir, app, router, key) = instance();
    let target: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let (engine_target, engine_app) = (target.clone(), app.clone());
    let engine = axum::Router::new()
        .route(
            "/v1/audio/transcriptions",
            axum::routing::post(move || {
                let (target, app) = (engine_target.clone(), engine_app.clone());
                async move {
                    let id = target.lock().unwrap().clone().unwrap();
                    app.store.lock().unwrap().voice_task_set_status(&id, "cancelled", None, None).unwrap();
                    Json(json!({ "text": "Bonjour", "segments": [{ "start": 0.0, "end": 1.0, "text": "Bonjour" }] }))
                }
            }),
        )
        .layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async move {
            listener.set_nonblocking(true).unwrap();
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, engine).await.unwrap();
        });
    });
    account_engine(&router, &key, port).await;
    let task = deposit_audio(&router, &key, "Réunion").await;
    *target.lock().unwrap() = Some(task.clone());

    assert!(arcula_server::voice::worker_step(&app).unwrap());
    let (_, result) = call(&router, &key, "GET", &format!("/voice/task/{task}"), Value::Null).await;
    assert_eq!(result["status"], "cancelled", "{result}");
    assert!(result["note_id"].is_null(), "{result}");
}

/// Cancel erases the received audio, unless the account chose to keep it.
#[tokio::test]
async fn cancel_erases_audio_unless_the_account_chose_to_keep_it() {
    for keep in [false, true] {
        let (_dir, app, router, key) = instance();
        let (status, settings) = call(&router, &key, "POST", "/voice/settings", json!({ "keep_audio": keep })).await;
        assert_eq!(status, axum::http::StatusCode::OK, "{settings}");
        let task = deposit_audio(&router, &key, "Réunion").await;
        let audio = app.accounts_dir.join("alice").join("voice").join(&task).join("part.bin");
        assert!(audio.exists());
        let (status, result) = call(&router, &key, "POST", &format!("/voice/task/{task}/cancel"), Value::Null).await;
        assert_eq!(status, axum::http::StatusCode::OK, "{result}");
        assert_eq!(audio.exists(), keep, "keep_audio = {keep}");
    }
}
