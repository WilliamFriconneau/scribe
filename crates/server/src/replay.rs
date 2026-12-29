//! Idempotence of writes replayed by the front buffer (`arcula-buffer`).
//!
//! The buffer adds `X-Arcula-Queue-Id` to each write it forwards, then replays it with the
//! same identifier if Scribe did not answer. Here, a request already applied (2xx response
//! recorded) is never executed twice: the original response is returned. The header is
//! honored only from a loopback address (the buffer); elsewhere it is ignored.
//! Accepted residual window: a process stop between write validation and
//! l'inscription de l'identifiant (quelques microsecondes).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{connect_info::ConnectInfo, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::Response;

use crate::App;

pub const HEADER: &str = "x-arcula-queue-id";
const KEEP_SECONDS: i64 = 30 * 24 * 3600;
/// Beyond that, the response is returned to the client but its body is not kept (status only).
const MAX_STORED_BODY: usize = 1024 * 1024;
const MAX_RESPONSE: usize = 256 * 1024 * 1024;

pub struct Ledger {
    conn: Mutex<rusqlite::Connection>,
    inflight: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl Ledger {
    pub fn open(path: Option<&Path>) -> Ledger {
        let conn = match path {
            Some(path) => rusqlite::Connection::open(path),
            None => rusqlite::Connection::open_in_memory(),
        }
        .or_else(|_| rusqlite::Connection::open_in_memory())
        .expect("sqlite en memoire");
        let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
        let _ = conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
             CREATE TABLE IF NOT EXISTS replayed (
                 id TEXT PRIMARY KEY, status INTEGER NOT NULL, ctype TEXT, body BLOB, at INTEGER NOT NULL);",
        );
        let cutoff = chrono::Utc::now().timestamp() - KEEP_SECONDS;
        let _ = conn.execute("DELETE FROM replayed WHERE at < ?1", [cutoff]);
        Ledger { conn: Mutex::new(conn), inflight: Mutex::new(HashMap::new()) }
    }

    fn lookup(&self, id: &str) -> Option<(u16, Option<String>, Vec<u8>)> {
        let conn = self.conn.lock().ok()?;
        conn.query_row("SELECT status, ctype, body FROM replayed WHERE id = ?1", [id], |row| {
            Ok((
                row.get::<_, i64>(0)? as u16,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<Vec<u8>>>(2)?.unwrap_or_default(),
            ))
        })
        .ok()
    }

    fn record(&self, id: &str, status: u16, ctype: Option<&str>, body: &[u8]) {
        if let Ok(conn) = self.conn.lock() {
            let _ = conn.execute(
                "INSERT OR IGNORE INTO replayed (id, status, ctype, body, at) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![id, status as i64, ctype, body, chrono::Utc::now().timestamp()],
            );
        }
    }

    pub fn count(&self) -> i64 {
        self.conn
            .lock()
            .ok()
            .and_then(|conn| conn.query_row("SELECT count(*) FROM replayed", [], |row| row.get(0)).ok())
            .unwrap_or(0)
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn stored(status: u16, ctype: Option<String>, body: Vec<u8>) -> Response {
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
    if let Some(value) = ctype.and_then(|c| HeaderValue::from_str(&c).ok()) {
        response.headers_mut().insert(header::CONTENT_TYPE, value);
    }
    response.headers_mut().insert("x-arcula-replayed", HeaderValue::from_static("1"));
    response
}

pub async fn dedupe(State(app): State<App>, request: Request, next: Next) -> Response {
    let id = request
        .headers()
        .get(HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let from_loopback = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|info| info.0.ip().is_loopback());
    let Some(id) = id.filter(|id| from_loopback && valid_id(id)) else {
        return next.run(request).await;
    };
    let gate = {
        let mut map = app.replay.inflight.lock().unwrap_or_else(|p| p.into_inner());
        map.entry(id.clone()).or_default().clone()
    };
    let _turn = gate.lock().await;
    let ledger = app.replay.clone();
    if let Some((status, ctype, body)) = ledger.lookup(&id) {
        release(&app, &id);
        return stored(status, ctype, body);
    }
    // The write goes through even if the buffer abandons the connection: otherwise a replay could
    // do it again while it is already applied.
    let key = id.clone();
    // A spawned task is outside the offload layer: apply it again.
    let work = tokio::spawn(crate::offload::off_executor(async move {
        let response = next.run(request).await;
        let (parts, body) = response.into_parts();
        let bytes = axum::body::to_bytes(body, MAX_RESPONSE).await.ok();
        if let Some(bytes) = &bytes {
            if parts.status.is_success() {
                let ctype = parts.headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok());
                let kept: &[u8] = if bytes.len() <= MAX_STORED_BODY { bytes } else { b"" };
                ledger.record(&key, parts.status.as_u16(), ctype, kept);
            }
        }
        (parts, bytes)
    }));
    let outcome = work.await;
    release(&app, &id);
    match outcome {
        Ok((parts, Some(bytes))) => Response::from_parts(parts, Body::from(bytes)),
        _ => {
            let mut response = Response::new(Body::from("reponse trop volumineuse ou interrompue"));
            *response.status_mut() = StatusCode::BAD_GATEWAY;
            response
        }
    }
}

fn release(app: &App, id: &str) {
    let mut map = app.replay.inflight.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(gate) = map.get(id) {
        if Arc::strong_count(gate) <= 2 {
            map.remove(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_checked() {
        assert!(valid_id("6f1c2d3e-aaaa-bbbb-cccc-1234567890ab"));
        assert!(!valid_id(""));
        assert!(!valid_id("a b"));
        assert!(!valid_id(&"x".repeat(65)));
    }

    #[test]
    fn the_ledger_remembers_an_id_once() {
        let ledger = Ledger::open(None);
        assert!(ledger.lookup("abc").is_none());
        ledger.record("abc", 200, Some("application/json"), b"{\"ok\":true}");
        ledger.record("abc", 500, None, b"autre");
        let (status, ctype, body) = ledger.lookup("abc").unwrap();
        assert_eq!((status, ctype.as_deref(), body), (200, Some("application/json"), b"{\"ok\":true}".to_vec()));
        assert_eq!(ledger.count(), 1);
    }
}
