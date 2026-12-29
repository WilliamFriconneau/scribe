// SPDX-License-Identifier: AGPL-3.0-only
//! Registry of MCP servers (#265): the version 4 migration on a copy of a version 3 database, and
//! the rules of the store (invented data).
#![cfg(feature = "bots")]

use std::collections::BTreeMap;
use std::path::Path;

use arcula_core::bots::mcp::{effective_tools, GrantRow, ServerRow, ToolRow, CLIENT_BOTS};
use arcula_core::bots::schema::{version, SCHEMA_VERSION};
use arcula_core::Store;
use rusqlite::Connection;

fn names(path: &Path) -> Vec<String> {
    let conn = Connection::open(path).unwrap();
    let mut statement = conn.prepare("SELECT name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY name").unwrap();
    let rows = statement.query_map([], |row| row.get::<_, String>(0)).unwrap();
    rows.map(|row| row.unwrap()).collect()
}

fn server(id: &str, name: &str) -> ServerRow {
    ServerRow {
        id: id.into(),
        account: "alice".into(),
        name: name.into(),
        kind: "stdio".into(),
        command: "tool".into(),
        args: vec!["--flag".into()],
        cwd: String::new(),
        url: String::new(),
        env_plain: BTreeMap::new(),
        headers_plain: BTreeMap::new(),
        net_ports: vec![],
        read_paths: vec![],
        connect_timeout_ms: 10_000,
        call_timeout_ms: 30_000,
        max_output_bytes: 65_536,
        enabled: true,
        status: "unknown".into(),
        status_detail: String::new(),
        tool_count: 0,
        last_test_at: None,
        created_at: 1,
        updated_at: 1,
    }
}

fn tool(name: &str, read_only: bool) -> ToolRow {
    ToolRow { name: name.into(), description: "d".into(), input_schema: "{}".into(), read_only, enabled: read_only }
}

#[test]
fn version_four_is_additive_and_applies_on_a_copy_of_version_three() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("original.db");
    {
        let store = Store::open(&original).unwrap();
        store.create_account("alice", None).unwrap();
    }
    // Make it look like a build of version 3: no registry table, version 3.
    {
        let conn = Connection::open(&original).unwrap();
        conn.execute_batch(
            "DROP TABLE mcp_calls; DROP TABLE mcp_grants; DROP TABLE mcp_tools; DROP TABLE mcp_secrets; DROP TABLE mcp_servers;
             UPDATE bots_schema_version SET version = 3;",
        )
        .unwrap();
    }
    let before = names(&original);
    assert!(!before.iter().any(|name| name.starts_with("mcp_")));
    let original_bytes = std::fs::read(&original).unwrap();
    let copy = dir.path().join("copy.db");
    std::fs::copy(&original, &copy).unwrap();

    drop(Store::open(&copy).unwrap());
    assert_eq!(version(&Connection::open(&copy).unwrap()).unwrap(), Some(SCHEMA_VERSION));
    assert!(SCHEMA_VERSION >= 4, "the registry tables come with version 4 and later");
    let after = names(&copy);
    for table in ["mcp_servers", "mcp_secrets", "mcp_tools", "mcp_grants", "mcp_calls"] {
        assert!(after.iter().any(|name| name == table), "{table}");
    }
    // Only additions: everything that existed is still there; the account survived.
    assert!(before.iter().all(|name| after.contains(name)));
    assert!(Store::open(&copy).unwrap().account_exists("alice").unwrap());
    // A second open changes nothing, and the original was never touched.
    drop(Store::open(&copy).unwrap());
    assert_eq!(names(&copy), after);
    assert_eq!(std::fs::read(&original).unwrap(), original_bytes);
}

#[test]
fn servers_are_per_account_and_names_are_unique() {
    let store = Store::in_memory().unwrap();
    store.mcp_server_insert(&server("s1", "Mail")).unwrap();
    assert!(store.mcp_server_insert(&server("s2", "mail")).is_err(), "case-insensitive");
    let mut other = server("s3", "Mail");
    other.account = "bob".into();
    store.mcp_server_insert(&other).unwrap();
    assert_eq!(store.mcp_servers_of("alice").unwrap().len(), 1);
    assert!(store.mcp_server_get("bob", "s1").unwrap().is_none(), "another account does not see it");
    assert!(!store.mcp_server_delete("bob", "s1").unwrap());
    assert!(store.mcp_server_delete("alice", "s1").unwrap());
}

#[test]
fn a_tool_that_turns_into_a_write_is_switched_off_and_a_switch_survives_a_listing() {
    let store = Store::in_memory().unwrap();
    store.mcp_server_insert(&server("s1", "docs")).unwrap();
    store.mcp_tools_replace("alice", "s1", &[tool("read", true), tool("send", false)]).unwrap();
    let rows = store.mcp_tools_of("alice", "s1").unwrap();
    assert_eq!(rows.iter().map(|t| (t.name.as_str(), t.enabled)).collect::<Vec<_>>(), [("read", true), ("send", false)]);
    // The owner enables the write tool on purpose; a new listing keeps it.
    store.mcp_tool_enable("alice", "s1", "send", true).unwrap();
    store.mcp_tools_replace("alice", "s1", &[tool("read", true), tool("send", false), tool("new_write", false), tool("new_read", true)]).unwrap();
    let rows = store.mcp_tools_of("alice", "s1").unwrap();
    let on = |name: &str| rows.iter().find(|t| t.name == name).unwrap().enabled;
    assert!(on("send") && on("read") && on("new_read") && !on("new_write"));
    // A read tool that is now announced as a write is switched off.
    store.mcp_tools_replace("alice", "s1", &[tool("read", false)]).unwrap();
    assert!(!store.mcp_tools_of("alice", "s1").unwrap()[0].enabled);
    // Another account cannot switch it.
    assert!(!store.mcp_tool_enable("bob", "s1", "read", true).unwrap());
}

#[test]
fn secrets_are_listed_by_name_only_and_removed_with_the_server() {
    let store = Store::in_memory().unwrap();
    store.mcp_server_insert(&server("s1", "docs")).unwrap();
    store.mcp_secret_put("alice", "s1", "env", "TOKEN", "sealed-a", 1).unwrap();
    store.mcp_secret_put("alice", "s1", "env", "TOKEN", "sealed-b", 2).unwrap();
    store.mcp_secret_put("alice", "s1", "header", "Authorization", "sealed-c", 2).unwrap();
    assert!(store.mcp_secret_put("bob", "s1", "env", "X", "s", 1).is_err(), "not another account's server");
    assert_eq!(store.mcp_secret_names("alice", "s1").unwrap().len(), 2);
    let sealed = store.mcp_secrets_sealed("alice", "s1").unwrap();
    assert!(sealed.iter().any(|(k, n, v)| k == "env" && n == "TOKEN" && v == "sealed-b"), "overwritten: the rotation");
    assert!(store.mcp_secrets_sealed("bob", "s1").unwrap().is_empty());
    store.mcp_secrets_retain("alice", "s1", &[("env".into(), "TOKEN".into())]).unwrap();
    assert_eq!(store.mcp_secret_names("alice", "s1").unwrap(), [("env".to_string(), "TOKEN".to_string())]);
    store.mcp_server_delete("alice", "s1").unwrap();
    assert!(store.mcp_secrets_sealed("alice", "s1").unwrap().is_empty());
}

#[test]
fn grants_carry_a_client_and_a_pending_call_is_taken_once() {
    let store = Store::in_memory().unwrap();
    let row = server("s1", "docs");
    store.mcp_server_insert(&row).unwrap();
    let grant = GrantRow { server_id: "s1".into(), client: CLIENT_BOTS.into(), space: "house".into(), tools: Some(vec!["a".into()]) };
    store.mcp_grant_set("alice", &grant, 1).unwrap();
    let other_client = GrantRow { client: "assistant".into(), ..grant.clone() };
    store.mcp_grant_set("alice", &other_client, 1).unwrap();
    assert_eq!(store.mcp_grants_of("alice", Some("s1"), CLIENT_BOTS).unwrap(), std::slice::from_ref(&grant));
    assert_eq!(store.mcp_grants_of("alice", None, "assistant").unwrap().len(), 1);
    assert!(store.mcp_grant_clear("alice", "s1", CLIENT_BOTS, "house").unwrap());

    let id = store.mcp_call_begin("alice", &row, CLIENT_BOTS, "house", Some(1), "send", "pending", "w1", "{\"a\":1}", 5).unwrap();
    assert!(store.mcp_call_claim("alice", "garden", "w1").unwrap().is_none(), "another space");
    assert!(store.mcp_call_claim("bob", "house", "w1").unwrap().is_none(), "another account");
    let taken = store.mcp_call_claim("alice", "house", "w1").unwrap().unwrap();
    assert_eq!((taken.0, taken.2.as_str()), (id, "send"));
    assert!(store.mcp_call_claim("alice", "house", "w1").unwrap().is_none(), "a replay gets nothing");
    // Payloads are bounded.
    store.mcp_call_finish("alice", id, "ok", &"x".repeat(10_000), 3).unwrap();
    assert!(store.mcp_calls_of("alice", "s1", 5).unwrap()[0].result.len() <= 2048);
}

#[test]
fn effective_tools_only_narrow() {
    let grant = |tools: Option<&[&str]>| GrantRow {
        server_id: "s".into(),
        client: CLIENT_BOTS.into(),
        space: "x".into(),
        tools: tools.map(|t| t.iter().map(|s| s.to_string()).collect()),
    };
    let enabled: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
    let (top, mid, low) = (grant(Some(&["a", "b"])), grant(Some(&["b", "c"])), grant(None));
    assert_eq!(effective_tools(&[], &enabled), None);
    assert_eq!(effective_tools(&[&top], &enabled), Some(vec!["a".into(), "b".into()]));
    assert_eq!(effective_tools(&[&top, &mid], &enabled), Some(vec!["b".into()]), "c is not allowed above");
    assert_eq!(effective_tools(&[&top, &mid, &low], &enabled), Some(vec!["b".into()]), "no list means no further limit");
}
