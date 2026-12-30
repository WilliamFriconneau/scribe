// SPDX-License-Identifier: AGPL-3.0-only
//! The bot follows its space through create, move and retire (#204).
#![cfg(feature = "bots")]

use std::collections::BTreeMap;

use arcula_core::{EventKind, NewEvent, Store};
use rusqlite::Connection;
use serde_json::{json, Value};

const ACCOUNT: &str = "tester";
const SPACES: [&str; 5] = ["alpha", "beta", "gamma", "delta", "epsilon"];

/// Small xorshift generator: the sequences are random but every run replays the same ones.
struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }
}

fn record(store: &mut Store, rng: &mut Rng, space: &str, kind: EventKind, payload: Value) {
    if rng.below(2) == 0 {
        store.append(ACCOUNT, space, kind, "t", payload).unwrap();
    } else {
        let event = NewEvent { account: ACCOUNT.into(), space: space.into(), kind, at: 1, actor: "t".into(), payload };
        store.append_batch(vec![event]).unwrap();
    }
}

fn messages(path: &std::path::Path, space: &str) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row("SELECT count(*) FROM bot_messages WHERE account = ?1 AND space = ?2", [ACCOUNT, space], |row| row.get(0))
        .unwrap()
}

/// Property: after any sequence of create, move, retire and use, a retired space has no live
/// bot, a live space has exactly one (one row per key, never retired), and nothing is lost.
/// A deterministic sweep over sequences, standing in for a property test.
#[test]
fn after_any_sequence_the_bot_follows_its_space() {
    for seed in 1..=16u64 {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scribe.db");
        let mut store = Store::open(&path).unwrap();
        store.create_account(ACCOUNT, None).unwrap();
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        // Declared spaces, with whether they are retired.
        let mut retired: BTreeMap<&str, bool> = BTreeMap::new();
        // What each bot must keep: its creation time and its messages.
        let mut history: BTreeMap<String, (i64, i64)> = BTreeMap::new();
        let mut trace = Vec::new();
        for step in 0..60i64 {
            let space = SPACES[rng.below(SPACES.len())];
            let op = rng.below(7);
            trace.push((op, space));
            match op {
                // Create, or move under another parent.
                0 | 1 => {
                    let parent = SPACES[rng.below(SPACES.len())];
                    let parent = (parent != space).then_some(parent);
                    record(&mut store, &mut rng, space, EventKind::SpaceLabeled, json!({ "label": space, "parent": parent }));
                    retired.insert(space, false);
                }
                2 => {
                    record(&mut store, &mut rng, space, EventKind::SpaceCreated, json!({}));
                    retired.insert(space, false);
                }
                3 if retired.contains_key(space) => {
                    record(&mut store, &mut rng, space, EventKind::SpaceRetired, json!({}));
                    retired.insert(space, true);
                }
                4 if retired.contains_key(space) => {
                    let live = store.bot_ensure(ACCOUNT, space, step).unwrap();
                    assert_eq!(live, !retired[space], "seed {seed}: bot_ensure, {trace:?}");
                }
                5 => {
                    let state = store.state().unwrap();
                    store.bots_ensure_missing(&state, ACCOUNT, "claude", step).unwrap();
                    let bots = store.bots_of(ACCOUNT).unwrap();
                    for (space, _) in retired.iter().filter(|(_, gone)| !**gone) {
                        assert!(bots.contains_key(*space), "seed {seed}: live space {space} without bot, {trace:?}");
                    }
                }
                6 if store.bot(ACCOUNT, space).unwrap().is_some() => {
                    store.bot_add_message(ACCOUNT, space, None, "user", "hello", "[]", step).unwrap();
                }
                _ => {}
            }
            let bots = store.bots_of(ACCOUNT).unwrap();
            for (name, bot) in &bots {
                assert_eq!(
                    bot.retired_at.is_some(),
                    retired[name.as_str()],
                    "seed {seed}: space {name} and its bot disagree, {trace:?}"
                );
            }
            for (name, (created_at, count)) in &history {
                assert_eq!(bots[name].created_at, *created_at, "seed {seed}: bot of {name} replaced, {trace:?}");
                assert!(messages(&path, name) >= *count, "seed {seed}: history of {name} lost, {trace:?}");
            }
            history = bots.iter().map(|(name, bot)| (name.clone(), (bot.created_at, messages(&path, name)))).collect();
        }
    }
}

/// A space retired by a version that left its bot live is repaired by the next lazy read.
#[test]
fn a_bot_left_live_on_a_retired_space_is_retired_by_the_lazy_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scribe.db");
    let mut store = Store::open(&path).unwrap();
    store.create_account(ACCOUNT, None).unwrap();
    store.append(ACCOUNT, "alpha", EventKind::SpaceLabeled, "t", json!({ "label": "alpha" })).unwrap();
    store.bot_ensure(ACCOUNT, "alpha", 1).unwrap();
    store.append(ACCOUNT, "alpha", EventKind::SpaceRetired, "t", json!({})).unwrap();
    Connection::open(&path).unwrap().execute("UPDATE bots SET retired_at = NULL", []).unwrap();

    let state = store.state().unwrap();
    store.bots_ensure_missing(&state, ACCOUNT, "claude", 9).unwrap();
    assert!(store.bot(ACCOUNT, "alpha").unwrap().unwrap().retired_at.is_some());
}

/// Only the retirement of its space is undone by declaring the space again.
#[test]
fn a_move_does_not_revive_a_bot_retired_for_another_reason() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scribe.db");
    let mut store = Store::open(&path).unwrap();
    store.create_account(ACCOUNT, None).unwrap();
    store.append(ACCOUNT, "alpha", EventKind::SpaceLabeled, "t", json!({ "label": "alpha" })).unwrap();
    store.bot_ensure(ACCOUNT, "alpha", 1).unwrap();
    Connection::open(&path).unwrap().execute("UPDATE bots SET retired_at = 5", []).unwrap();

    store.append(ACCOUNT, "alpha", EventKind::SpaceLabeled, "t", json!({ "label": "alpha", "parent": "beta" })).unwrap();
    assert_eq!(store.bot(ACCOUNT, "alpha").unwrap().unwrap().retired_at, Some(5));
}
