// SPDX-License-Identifier: AGPL-3.0-only
//! Dictation keys `lv_` held by this server: creation, listing, revocation,
//! local verification, and import from an accounts service database.
//! A missing, invalid, revoked or expired key is refused (401); a
//! valid key transcribes (200).

use arcula_core::store::VoiceKeyImport;
use arcula_core::Store;
use axum::Json;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

/// A fake OpenAI-compatible engine: it returns a fixed transcription.
async fn fake_engine() -> u16 {
    let app = axum::Router::new().route(
        "/v1/audio/transcriptions",
        axum::routing::post(|| async {
            Json(json!({
                "text": "Bonjour la réunion de test",
                "segments": [
                    { "start": 0.0, "end": 2.5, "text": "Bonjour la réunion de test" }
                ]
            }))
        }),
    );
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
    port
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
    key: Option<&str>,
    method: &str,
    address: &str,
    body: Value,
) -> (axum::http::StatusCode, Value) {
    let mut builder = axum::http::Request::builder().method(method).uri(address);
    if let Some(key) = key {
        builder = builder.header("authorization", format!("Bearer {key}"));
    }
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
    let data = vec![0u8; data_len];
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&((36 + data.len()) as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    wav
}

fn multipart_wav() -> axum::body::Body {
    let boundary = "frontiere";
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        b"content-disposition: form-data; name=\"file\"; filename=\"test.wav\"\r\ncontent-type: audio/wav\r\n\r\n",
    );
    // A minimal 16 kHz mono wav, readable by ffmpeg.
    let data = vec![0u8; 1024];
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&((36 + data.len()) as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    body.extend_from_slice(&wav);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    axum::body::Body::from(body)
}

async fn transcribe(router: &axum::Router, key: &str) -> (axum::http::StatusCode, Value) {
    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/v1/audio/transcriptions")
        .header("authorization", format!("Bearer {key}"))
        .header("content-type", "multipart/form-data; boundary=frontiere")
        .body(multipart_wav())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test]
async fn an_lv_key_is_created_listed_and_revoked() {
    let (_dir, app, router, key) = instance();

    // Creation: the plain key is returned once.
    let (status, body) = call(&router, Some(&key), "POST", "/voice/keys", json!({ "name": "téléphone", "days": 30, "deposit": true })).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let lv = body["key"].as_str().unwrap().to_string();
    assert!(lv.starts_with("lv_"), "the key must be an lv_");

    // List: never the hash nor the plain key.
    let (status, body) = call(&router, Some(&key), "GET", "/voice/keys", Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let list = body["keys"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["name"], "téléphone");
    let text = list[0].to_string();
    assert!(!text.contains(&lv), "the plain key must never be listed");
    assert!(!text.contains("key_hash"), "the hash must never be listed");
    let id = list[0]["id"].as_i64().unwrap();

    // The key transcribes: a chunked deposit, the account set to a
    // fake remote engine. The lv_ key resolves to its owner, so
    // it is their settings that are used.
    let port = fake_engine().await;
    let (status, settings) = call(
        &router,
        Some(&key),
        "POST",
        "/voice/settings",
        json!({
            "engine": "remote",
            "remote_base": format!("http://127.0.0.1:{port}"),
            "remote_key": "secret-moteur",
            "language": "fr",
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{settings}");
    let audio = fake_wav(64 * 1024);
    let (status, start) = call(
        &router,
        Some(&lv),
        "POST",
        "/voice/upload/start",
        json!({
            "title": "Dictée de test",
            "space": "journal",
            "size_bytes": audio.len() as i64,
            "source_name": "dictee.wav",
            "mime": "audio/wav",
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "the lv_ key must deposit: {start}");
    let task = start["task_id"].as_str().unwrap().to_string();
    let request = axum::http::Request::builder()
        .method("PUT")
        .uri(format!("/voice/upload/{task}/0"))
        .header("authorization", format!("Bearer {lv}"))
        .body(axum::body::Body::from(audio.clone()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::NO_CONTENT);
    let (status, finish) = call(&router, Some(&lv), "POST", &format!("/voice/upload/{task}/finish"), Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{finish}");
    assert!(arcula_server::voice::worker_step(&app).unwrap(), "task processed");
    let (status, result) = call(&router, Some(&lv), "GET", &format!("/voice/task/{task}"), Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(result["status"], "done", "transcription must succeed: {result}");
    assert!(result["note_id"].is_string(), "a note must be produced: {result}");

    // Revocation: it immediately stops transcribing.
    let (status, body) = call(&router, Some(&key), "POST", &format!("/voice/keys/{id}/revoke"), Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["revoked"], true);
    let (status, body) = call(&router, Some(&lv), "POST", "/voice/upload/start", json!({ "size_bytes": 8, "source_name": "x.wav" })).await;
    assert_eq!(status, axum::http::StatusCode::UNAUTHORIZED, "{body}");
}

#[tokio::test]
async fn invalid_missing_expired_keys_are_refused() {
    let (_dir, app, router, key) = instance();

    // Missing: no header at all.
    let (status, _) = call(&router, None, "POST", "/v1/audio/transcriptions", Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::UNAUTHORIZED);

    // Invalid: an lv_ key that does not exist.
    let (status, _) = transcribe(&router, "lv_nimportequoi").await;
    assert_eq!(status, axum::http::StatusCode::UNAUTHORIZED);

    // Invalid: a key that is not an lv_.
    let (status, _) = transcribe(&router, "pasunecle").await;
    assert_eq!(status, axum::http::StatusCode::UNAUTHORIZED);

    // Expired: created with a duration already past.
    let lv = app
        .store
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .voice_key_create("alice", "expirée", Some(-1), true)
        .unwrap();
    let (status, _) = transcribe(&router, &lv).await;
    assert_eq!(status, axum::http::StatusCode::UNAUTHORIZED);

    // Known here, so never sent back to the accounts service once refused (revocation done
    // here is ignored there); an unknown key can still be verified there.
    {
        let store = app.store.lock().unwrap_or_else(|e| e.into_inner());
        assert!(store.voice_key_known(&lv).unwrap());
        assert!(!store.voice_key_known("lv_nimportequoi").unwrap());
    }

    // An active lv_ key does not manage keys: refused. An expired key,
    // however, is refused before the guard (401).
    let (status, body) = call(&router, Some(&key), "POST", "/voice/keys", json!({ "name": "active" })).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let active = body["key"].as_str().unwrap().to_string();
    let (status, _) = call(&router, Some(&active), "GET", "/voice/keys", Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN);
}

#[test]
fn import_from_accounts_database() {
    // A copy of an accounts service database: the voice_keys schema
    // as it exists there, three keys (valid, revoked, expired).
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("compte.db");
    let db = rusqlite::Connection::open(&source).unwrap();
    db.execute_batch(
        "CREATE TABLE voice_keys(id INTEGER PRIMARY KEY, user_id TEXT NOT NULL, name TEXT NOT NULL,
         key_hash TEXT UNIQUE NOT NULL, created INTEGER NOT NULL, expires INTEGER, revoked INTEGER, last_used INTEGER);
         INSERT INTO voice_keys(user_id,name,key_hash,created,expires,revoked,last_used) VALUES
           ('alice','valable','aaaa',100,NULL,NULL,NULL),
           ('alice','révoquée','bbbb',100,NULL,150,NULL),
           ('alice','expirée','cccc',100,120,NULL,NULL);",
    )
    .unwrap();

    // The import reads the source database, not the instance.
    let target = dir.path().join("arcula.db");
    let mut store = Store::open(&target).unwrap();
    store.create_account("alice", None).unwrap();
    let rows: Vec<VoiceKeyImport> = {
        let account = rusqlite::Connection::open(&source).unwrap();
        let mut st = account
            .prepare("SELECT name, key_hash, created, expires, revoked, last_used FROM voice_keys")
            .unwrap();
        st.query_map([], |row| {
            Ok(VoiceKeyImport {
                owner: "alice".into(),
                name: row.get(0).unwrap(),
                key_hash: row.get(1).unwrap(),
                created_at: row.get(2).unwrap(),
                expires_at: row.get(3).unwrap(),
                revoked_at: row.get(4).unwrap(),
                last_used_at: row.get(5).unwrap(),
            })
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
    };
    assert_eq!(rows.len(), 3);
    let (imported, ignored) = store.voice_keys_import(&rows).unwrap();
    assert_eq!((imported, ignored), (3, 0));

    // A valid key before import stays valid after; the others stay refused.
    let list = store.voice_keys_list("alice").unwrap();
    assert_eq!(list.len(), 3);
    let now = arcula_core::now();
    let active_count = list
        .iter()
        .filter(|k| k.revoked_at.is_none() && k.expires_at.map_or(true, |e| e > now))
        .count();
    assert_eq!(active_count, 1, "only the valid key stays active");

    // Idempotent: a second import adds nothing.
    let (imported, ignored) = store.voice_keys_import(&rows).unwrap();
    assert_eq!((imported, ignored), (0, 3));
    assert_eq!(store.voice_keys_list("alice").unwrap().len(), 3);
}

#[test]
fn the_right_hash_of_an_imported_key_verifies_it() {
    // The accounts service hashes in SHA-256 hex: the import must verify the
    // same plain key without ever having seen it.
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("arcula.db")).unwrap();
    store.create_account("alice", None).unwrap();
    let plain_key = "lv_abracadabra";
    let hash: String = Sha256::digest(plain_key.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    store
        .voice_keys_import(&[VoiceKeyImport {
            owner: "alice".into(),
            name: "migration".into(),
            key_hash: hash,
            created_at: 100,
            expires_at: None,
            revoked_at: None,
            last_used_at: None,
        }])
        .unwrap();
    assert_eq!(store.voice_key_local_active(plain_key).unwrap().as_deref(), Some("alice"));
    assert_eq!(store.voice_key_local_active("lv_autrechose").unwrap(), None);
}

async fn create(router: &axum::Router, key: &str, body: Value) -> String {
    let (status, body) = call(router, Some(key), "POST", "/voice/keys", body).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    body["key"].as_str().unwrap().to_string()
}

async fn deposit(router: &axum::Router, key: &str) -> (axum::http::StatusCode, Value) {
    let body = json!({ "title": "Essai", "size_bytes": 8, "source_name": "x.wav" });
    call(router, Some(key), "POST", "/voice/upload/start", body).await
}

#[tokio::test]
async fn a_dictation_only_key_transcribes_but_does_not_deposit() {
    let (_dir, app, router, key) = instance();
    // Without asking for anything, the key is limited to dictation.
    let lv = create(&router, &key, json!({ "name": "clavier" })).await;
    let (_, list) = call(&router, Some(&key), "GET", "/voice/keys", Value::Null).await;
    assert_eq!(list["keys"][0]["deposit"], false, "{list}");

    // A deposit opened by another key of the account: this one does not touch it either.
    let (_, start) = deposit(&router, &key).await;
    let task = start["task_id"].as_str().unwrap().to_string();
    for (method, address, body) in [
        ("POST", "/voice/upload/start".to_string(), json!({ "size_bytes": 8, "source_name": "x.wav" })),
        ("PUT", format!("/voice/upload/{task}/0"), json!({ "octets": 1 })),
        ("GET", format!("/voice/upload/{task}"), Value::Null),
        ("POST", format!("/voice/upload/{task}/finish"), Value::Null),
        ("GET", format!("/voice/task/{task}"), Value::Null),
        ("GET", "/voice/tasks".to_string(), Value::Null),
        ("POST", format!("/voice/task/{task}/cancel"), Value::Null),
        ("GET", "/voice/settings".to_string(), Value::Null),
        ("POST", "/voice/settings".to_string(), json!({ "language": "en" })),
    ] {
        let (status, response) = call(&router, Some(&lv), method, &address, body).await;
        assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{method} {address} : {response}");
        assert_eq!(response["error"]["code"], "dictation_only", "{method} {address}");
    }
    assert_eq!(app.store.read().voice_tasks("alice").unwrap().len(), 1, "no extra deposit");

    // Dictation itself passes: the key is accepted, whatever engine is used here.
    let (status, _) = call(&router, Some(&lv), "GET", "/v1/models", Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let (status, body) = transcribe(&router, &lv).await;
    assert!(
        ![axum::http::StatusCode::UNAUTHORIZED, axum::http::StatusCode::FORBIDDEN].contains(&status),
        "dictation must remain allowed: {status} {body}"
    );
}

#[tokio::test]
async fn a_key_right_changes_and_stays_with_the_account() {
    let (_dir, app, router, key) = instance();
    let lv = create(&router, &key, json!({ "name": "clavier" })).await;
    let id = app.store.read().voice_keys_list("alice").unwrap()[0].id;
    let address = format!("/voice/keys/{id}/deposit");

    // The key does not grant itself the right.
    let (status, _) = call(&router, Some(&lv), "POST", &address, json!({ "deposit": true })).await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN);
    let (status, _) = call(&router, Some(&key), "POST", &address, json!({})).await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(deposit(&router, &lv).await.0, axum::http::StatusCode::FORBIDDEN);

    let (status, _) = call(&router, Some(&key), "POST", &address, json!({ "deposit": true })).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(deposit(&router, &lv).await.0, axum::http::StatusCode::CREATED);
    let (status, _) = call(&router, Some(&key), "POST", &address, json!({ "deposit": false })).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(deposit(&router, &lv).await.0, axum::http::StatusCode::FORBIDDEN);

    // Another account does not touch this key, and a revoked key no longer changes.
    let store = app.store.lock().unwrap_or_else(|e| e.into_inner());
    store.create_account("bob", None).unwrap();
    assert!(!store.voice_key_set_deposit("bob", id, true).unwrap());
    assert!(store.voice_key_revoke("alice", id).unwrap());
    assert!(!store.voice_key_set_deposit("alice", id, true).unwrap());
}

#[test]
fn a_key_from_before_the_choice_keeps_deposit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let key = {
        let store = Store::open(&path).unwrap();
        store.create_account("alice", None).unwrap();
        store.voice_key_create("alice", "ancienne", None, false).unwrap()
    };
    // The database as an earlier server left it: without the right column.
    let base = rusqlite::Connection::open(&path).unwrap();
    base.execute_batch("ALTER TABLE voice_keys DROP COLUMN deposit").unwrap();
    drop(base);
    let store = Store::open(&path).unwrap();
    assert!(store.voice_key_may_deposit(&key).unwrap());
    assert!(store.voice_keys_list("alice").unwrap()[0].deposit);
    // Reopening the database does not restore the removed right to a limited key.
    let id = store.voice_keys_list("alice").unwrap()[0].id;
    assert!(store.voice_key_set_deposit("alice", id, false).unwrap());
    drop(store);
    assert!(!Store::open(&path).unwrap().voice_key_may_deposit(&key).unwrap());
    assert!(!Store::open(&path).unwrap().voice_key_may_deposit("lv_inconnue").unwrap());
}
