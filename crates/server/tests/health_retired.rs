// SPDX-License-Identifier: AGPL-3.0-only
//! A retired entry is final: sending its id again creates no active row, on every path that
//! writes an entry under an id chosen by the client. All names, dates and ids are made up.
#[path = "common/scratch.rs"]
mod scratch;

use arcula_core::{Memory, RowStatus};
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

const SIGNS_V2: &str = "Journal des signes v2";

async fn call(app: &axum::Router, key: &str, body: Value) -> Value {
    let response = app
        .clone()
        .oneshot(
            Request::post("/mcp")
                .header("authorization", format!("Bearer {key}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

struct Fixture {
    app: axum::Router,
    /// Memory scope, write on "health": sees the full summary of a call.
    agent: String,
    admin: String,
    /// The database of the account, where its writes go.
    db: std::path::PathBuf,
}

impl Fixture {
    async fn tool(&self, key: &str, name: &str, args: Value) -> Value {
        let reply = call(
            &self.app,
            key,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }),
        )
        .await;
        let text = reply["result"]["content"][0]["text"].as_str().expect("tool response");
        assert_ne!(reply["result"]["isError"], json!(true), "{name}: {text}");
        serde_json::from_str(text).unwrap_or(Value::Null)
    }

    async fn ingest(&self, records: Value) -> Value {
        self.tool(&self.agent, "health_ingest", json!({ "space": "health", "source": "app", "records": records })).await
    }

    /// The active rows of a base, none when the base does not exist.
    async fn rows(&self, base: &str) -> Vec<Value> {
        let listed = self.tool(&self.admin, "base_list", json!({ "space": "health" })).await;
        let Some(base) = listed.as_array().unwrap().iter().find(|found| found["name"] == base) else {
            return Vec::new();
        };
        let rows = self.tool(&self.admin, "base_rows", json!({ "base": base["id"], "full": true })).await;
        rows["items"].as_array().unwrap().clone()
    }

    async fn retire_all(&self, base: &str) {
        let rows = self.rows(base).await;
        assert!(!rows.is_empty(), "nothing to retire in {base}");
        for row in rows {
            self.tool(&self.admin, "base_retire", json!({ "row": row["id"], "reason": "Entered by mistake" })).await;
        }
    }
}

async fn fixture() -> Fixture {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let key = |name: &str, scope: &str, grants: Option<&str>| store.create_key_full("alice", name, scope, None, grants).unwrap().0;
    let admin = key("poste", "admin", None);
    let agent = key("assistant", "memory", Some("health"));
    let app = scratch::keep(arcula_server::router_at(store, false, path), guard);
    let db = dir.join("accounts/alice/arcula.db");
    let fixture = Fixture { app, agent, admin, db };
    fixture.tool(&fixture.admin, "space_create", json!({ "name": "health" })).await;
    fixture
}

fn symptom(id: &str, intensity: &str) -> Value {
    json!({ "kind": "symptom", "id": id, "data": { "at": "2026-01-05T08:00:00+01:00", "category": "coughing", "intensity": intensity } })
}

fn workout(id: &str, kind: &str) -> Value {
    json!({ "kind": "workout", "id": id, "data": { "start": "2026-01-05T08:00:00+01:00", "type": kind } })
}

fn sign(id: &str, severity: &str) -> Value {
    json!({ "kind": "sign_v2", "id": id, "data": { "date": "2026-01-05", "heure": "21:00", "signe": "fatigue", "severite": severity } })
}

/// The memory core reads what the ingest rules leave: one active row per source and date, nothing
/// new on a replay, and a retired entry with no active row.
#[tokio::test]
async fn the_memory_core_reads_the_rows_the_ingest_rules_leave() {
    let f = fixture().await;
    let day = |steps: i64| json!({ "kind": "vitals_day", "id": "2026-01-05", "data": { "date": "2026-01-05", "steps": steps } });
    f.ingest(json!([day(7000), symptom("e-1", "leger")])).await;
    f.retire_all("Symptômes").await;
    f.ingest(json!([day(7100)])).await;
    let before = Memory::read(&f.db, None).unwrap();

    f.ingest(json!([day(7100), symptom("e-1", "leger")])).await;
    let memory = Memory::read(&f.db, None).unwrap();
    assert_eq!(memory.head(), before.head(), "a replay writes nothing");
    let statuses = |name: &str| {
        let table = memory.tables().find(|table| table.name == name).unwrap();
        table.row_log.iter().map(|row| row.status).collect::<Vec<_>>()
    };
    assert_eq!(statuses("Santé quotidienne"), [RowStatus::Superseded, RowStatus::Active]);
    assert_eq!(statuses("Symptômes"), [RowStatus::Retired]);
}

#[tokio::test]
async fn a_retired_symptom_is_not_revived_by_the_same_entry_id() {
    let f = fixture().await;
    f.ingest(json!([symptom("e-1", "leger")])).await;
    f.retire_all("Symptômes").await;

    // The same record again, then with other values: nothing comes back.
    for intensity in ["leger", "severe"] {
        let reply = f.ingest(json!([symptom("e-1", intensity)])).await;
        assert!(f.rows("Symptômes").await.is_empty(), "{reply}");
        assert_eq!((reply["created"].as_u64(), reply["unchanged"].as_u64()), (Some(0), Some(1)), "{reply}");
        assert_eq!((reply["duplicates"].as_u64(), reply["identical"].as_u64()), (Some(1), Some(1)), "{reply}");
    }

    // Another entry id is a new entry.
    let reply = f.ingest(json!([symptom("e-1", "leger"), symptom("e-2", "leger")])).await;
    let rows = f.rows("Symptômes").await;
    assert_eq!(rows.len(), 1, "{reply}");
    assert_eq!(rows[0]["values"]["id_entree"], "e-2");
}

#[tokio::test]
async fn a_retired_workout_is_not_revived_by_the_same_entry_id() {
    let f = fixture().await;
    f.ingest(json!([workout("w-1", "walk")])).await;
    f.retire_all("Activités").await;
    let reply = f.ingest(json!([workout("w-1", "run")])).await;
    assert!(f.rows("Activités").await.is_empty(), "{reply}");
    assert_eq!((reply["created"].as_u64(), reply["unchanged"].as_u64()), (Some(0), Some(1)), "{reply}");
}

#[tokio::test]
async fn a_retired_entry_is_not_revived_by_the_retired_sign_kind() {
    let f = fixture().await;
    f.ingest(json!([sign("s-1", "léger")])).await;
    f.retire_all("Symptômes").await;
    let reply = f.ingest(json!([sign("s-1", "modéré")])).await;
    assert!(f.rows("Symptômes").await.is_empty(), "{reply}");
    assert_eq!((reply["created"].as_u64(), reply["unchanged"].as_u64()), (Some(0), Some(1)), "{reply}");
}

#[tokio::test]
async fn a_retired_entry_is_not_revived_by_a_row_added_to_a_retired_journal() {
    let f = fixture().await;
    f.tool(&f.admin, "base_create", json!({ "space": "health", "name": SIGNS_V2, "columns": [
        { "name": "date", "kind": "date", "required": true }, { "name": "signe", "kind": "text", "required": true },
        { "name": "intensite", "kind": "number" }
    ]}))
    .await;
    let add = json!({ "base": SIGNS_V2, "rows": [{ "values": { "date": "2026-01-05", "signe": "Toux", "intensite": 5 }, "origin": ["app", "o-1"] }] });
    f.tool(&f.admin, "base_add", add.clone()).await;
    f.retire_all("Symptômes").await;
    let reply = f.tool(&f.admin, "base_add", add).await;
    assert!(f.rows("Symptômes").await.is_empty(), "{reply}");
    assert_eq!(reply[0]["outcome"], "replayed", "{reply}");
    assert_eq!(reply[0]["row"]["status"], "retired", "{reply}");
}

#[tokio::test]
async fn a_retired_status_row_is_not_revived_by_the_same_id() {
    let f = fixture().await;
    let status = |modified: &str| json!([{ "kind": "status_period", "id": "p-1", "data": { "type": "malade", "debut": "2026-01-05", "modifie_le": modified } }]);
    f.ingest(status("2026-01-05T08:00:00Z")).await;
    f.retire_all("Statuts").await;
    let reply = f.ingest(status("2026-01-06T08:00:00Z")).await;
    assert!(f.rows("Statuts").await.is_empty(), "{reply}");
    let answer = &reply["statuses"][0];
    assert_eq!((answer["outcome"].as_str(), answer["applied"].as_bool(), answer["reason"].as_str()), (Some("ignored"), Some(false), Some("retired")), "{reply}");
    // The state says cancelled, so a client that aligns on it drops its own copy.
    assert_eq!(answer["state"]["retire"], true, "{reply}");
}
