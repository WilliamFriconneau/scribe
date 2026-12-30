// SPDX-License-Identifier: AGPL-3.0-only
//! Approvals waiting for the owner: unsettled `approval` widgets of an account (invented data).
#![cfg(feature = "bots")]

use arcula_core::Store;
use serde_json::json;

#[test]
fn lists_only_unsettled_approvals_of_the_account() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("pending.db")).unwrap();
    store.create_account("alice", None).unwrap();
    store.create_account("bob", None).unwrap();
    for (account, space) in [("alice", "garden"), ("alice", "kitchen"), ("bob", "garden")] {
        store.bot_ensure(account, space, 1).unwrap();
    }
    let approval = |id: &str| json!({ "type": "widget", "id": id, "kind": "approval", "props": { "tool": "t", "summary": "s", "args": {} } });
    let other = json!({ "type": "widget", "id": "c1", "kind": "choices", "props": { "prompt": "p", "options": [] } });
    let add = |account: &str, space: &str, events: serde_json::Value, now: i64| {
        store.bot_add_message(account, space, None, "assistant", "text", &events.to_string(), now).unwrap();
    };
    add("alice", "garden", json!([approval("a1"), other]), 10);
    add("alice", "garden", json!([approval("a2")]), 11);
    add("alice", "kitchen", json!([approval("k1")]), 12);
    add("bob", "garden", json!([approval("b1")]), 13);

    let pending = store.bot_pending_approvals("alice", 50).unwrap();
    let ids: Vec<(String, String)> = pending
        .iter()
        .map(|row| (row.space.clone(), serde_json::from_str::<serde_json::Value>(&row.widget).unwrap()["id"].as_str().unwrap().to_string()))
        .collect();
    assert_eq!(ids, vec![("kitchen".into(), "k1".into()), ("garden".into(), "a2".into()), ("garden".into(), "a1".into())], "newest first, alice only, approvals only");

    // A settling action takes one out of the list; an answer in another space does not.
    assert!(store.bot_widget_settle("alice", "garden", "a2", &json!({ "action": "allow" }), 20).unwrap());
    assert!(store.bot_widget_settle("bob", "garden", "a1", &json!({ "action": "allow" }), 21).unwrap());
    let left: Vec<String> = store.bot_pending_approvals("alice", 50).unwrap().iter().map(|row| row.space.clone() + "/" + &row.message_id.to_string()).collect();
    assert_eq!(left.len(), 2);
    assert_eq!(store.bot_pending_approvals("alice", 1).unwrap().len(), 1, "the limit applies");
}
