// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::event::EventKind;

const ACCOUNT: &str = "tester";

struct Fixture {
    store: Store,
    _dir: tempfile::TempDir,
}

fn fixture(spaces: &[(&str, Option<&str>)]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("arcula.db")).unwrap();
    for (space, parent) in spaces {
        store.append(ACCOUNT, space, EventKind::SpaceLabeled, "t", json!({ "label": space, "parent": parent })).unwrap();
    }
    Fixture { store, _dir: dir }
}

fn load(fx: &Fixture, general: Option<&str>) -> (std::sync::Arc<State>, Tree) {
    let state = fx.store.state().unwrap();
    let parents = state
        .spaces
        .iter()
        .filter(|((account, _), _)| account == ACCOUNT)
        .map(|((_, name), space)| (name.clone(), space.parent.clone()))
        .collect();
    (state, Tree::new(parents, general))
}

fn add(fx: &mut Fixture, general: Option<&str>, space: &str, kind: ItemKind, text: &str) -> Item {
    let (state, tree) = load(fx, general);
    let new = NewItem { kind: Some(kind), title: String::new(), text: text.into(), source: None };
    create_item(&mut fx.store, &state, &tree, ACCOUNT, space, &new, "t", 100).unwrap()
}

fn note(fx: &mut Fixture, space: &str, tags: &[&str], pinned: bool, body: &str) -> String {
    let payload = json!({ "title": "A note", "body": body, "tags": tags, "pinned": pinned });
    fx.store.append(ACCOUNT, space, EventKind::NoteCreated, "t", payload).unwrap().id
}

fn tree_fixture() -> Fixture {
    fixture(&[("assistants", None), ("harness", Some("assistants")), ("dev", None), ("app", Some("dev")), ("deep", Some("app")), ("side", Some("dev"))])
}

fn texts(entries: &[Entry]) -> Vec<String> {
    entries.iter().map(|entry| entry.text.clone()).collect()
}

#[test]
fn general_then_root_to_leaf_with_sources() {
    let mut fx = tree_fixture();
    add(&mut fx, Some("assistants"), "assistants", ItemKind::Law, "general law");
    add(&mut fx, Some("assistants"), "dev", ItemKind::Law, "dev law");
    add(&mut fx, Some("assistants"), "app", ItemKind::Law, "app law");
    add(&mut fx, Some("assistants"), "side", ItemKind::Law, "side law");
    add(&mut fx, Some("assistants"), "harness", ItemKind::Law, "harness law");
    let (state, tree) = load(&fx, Some("assistants"));
    let deep = effective(&state, ACCOUNT, &tree, "deep", Budget::default());
    assert_eq!(texts(&deep.laws), ["general law", "dev law", "app law"]);
    assert_eq!(deep.laws[0].owner, "assistants");
    assert_eq!(deep.laws[2].via, Via::Inherited);
    assert_eq!(deep.chain.iter().map(|link| link.space.as_str()).collect::<Vec<_>>(), ["assistants", "dev", "app", "deep"]);
    assert_eq!(deep.inherits_from.as_deref(), Some("app"));
    // A subfolder of the general folder keeps its items local, and never leaks to other roots.
    let harness = effective(&state, ACCOUNT, &tree, "harness", Budget::default());
    assert_eq!(texts(&harness.laws), ["general law", "harness law"]);
    let side = effective(&state, ACCOUNT, &tree, "side", Budget::default());
    assert_eq!(texts(&side.laws), ["general law", "dev law", "side law"]);
    assert!(!texts(&deep.laws).contains(&"harness law".to_string()));
}

#[test]
fn a_parent_folder_reads_the_laws_of_its_children() {
    let mut fx = tree_fixture();
    add(&mut fx, Some("assistants"), "dev", ItemKind::Law, "dev law");
    add(&mut fx, Some("assistants"), "app", ItemKind::Law, "app law");
    add(&mut fx, Some("assistants"), "deep", ItemKind::Law, "deep law");
    add(&mut fx, Some("assistants"), "side", ItemKind::Law, "side law");
    let (state, tree) = load(&fx, Some("assistants"));
    let dev = effective(&state, ACCOUNT, &tree, "dev", Budget::default());
    assert_eq!(texts(&dev.laws), ["dev law", "app law", "deep law", "side law"]);
    assert_eq!(dev.laws[0].via, Via::Own);
    assert_eq!(dev.laws[1].via, Via::Child);
    assert_eq!(dev.laws[1].owner, "app");
    assert_eq!(dev.laws[2].via, Via::Child);
    assert_eq!(dev.laws[2].owner, "deep");
    // A child still reads its parents, never its siblings or its own children's siblings.
    let app = effective(&state, ACCOUNT, &tree, "app", Budget::default());
    assert_eq!(texts(&app.laws), ["dev law", "app law", "deep law"]);
    let deep = effective(&state, ACCOUNT, &tree, "deep", Budget::default());
    assert_eq!(texts(&deep.laws), ["dev law", "app law", "deep law"]);
    assert!(deep.laws.iter().all(|entry| entry.via != Via::Child));
    let side = effective(&state, ACCOUNT, &tree, "side", Budget::default());
    assert_eq!(texts(&side.laws), ["dev law", "side law"]);
}

#[test]
fn empty_folder_inherits_and_says_from_where() {
    let mut fx = tree_fixture();
    add(&mut fx, Some("assistants"), "dev", ItemKind::Law, "dev law");
    let (state, tree) = load(&fx, Some("assistants"));
    let deep = effective(&state, ACCOUNT, &tree, "deep", Budget::default());
    assert_eq!(deep.own_count, 0);
    assert_eq!(deep.inherits_from.as_deref(), Some("dev"));
    assert_eq!(texts(&deep.laws), ["dev law"]);
}

#[test]
fn law_exception_is_scoped_and_can_be_restored() {
    let mut fx = tree_fixture();
    let inherited = add(&mut fx, Some("assistants"), "dev", ItemKind::Law, "holds in dev");
    let law = add(&mut fx, Some("assistants"), "dev", ItemKind::Law, "dev law");
    let (state, tree) = load(&fx, Some("assistants"));
    let short = add_exception(&mut fx.store, &state, &tree, ACCOUNT, "app", "dev", &inherited.id, "", "t", 200);
    assert!(matches!(short, Err(WriteError::Invalid { field: "reason", .. })));
    let own = add_exception(&mut fx.store, &state, &tree, ACCOUNT, "dev", "dev", &law.id, "not here", "t", 200);
    assert!(matches!(own, Err(WriteError::NotFound)), "only an inherited law can be excepted");
    add_exception(&mut fx.store, &state, &tree, ACCOUNT, "app", "dev", &inherited.id, "different here", "t", 200).unwrap();
    let (state, tree) = load(&fx, Some("assistants"));
    let deep = effective(&state, ACCOUNT, &tree, "deep", Budget::default());
    assert_eq!(texts(&deep.laws), ["dev law"]);
    assert_eq!(deep.excepted.len(), 1);
    assert_eq!(deep.excepted[0].reason, "different here");
    assert_eq!(deep.excepted[0].entry.text, "holds in dev");
    // The sibling branch and the parent still hold it.
    assert_eq!(effective(&state, ACCOUNT, &tree, "side", Budget::default()).laws.len(), 2);
    assert_eq!(effective(&state, ACCOUNT, &tree, "dev", Budget::default()).laws.len(), 2);
    // Taking the exception back restores the law.
    let id = deep.excepted[0].exception.clone();
    remove_exception(&mut fx.store, &state, ACCOUNT, "app", &id, "t", 300).unwrap();
    let (state, tree) = load(&fx, Some("assistants"));
    assert_eq!(effective(&state, ACCOUNT, &tree, "deep", Budget::default()).laws.len(), 2);
}

#[test]
fn editing_a_linked_item_updates_every_folder_that_links_it() {
    let mut fx = tree_fixture();
    let item = add(&mut fx, Some("assistants"), "dev", ItemKind::Law, "version one");
    let (state, tree) = load(&fx, Some("assistants"));
    add_link(&mut fx.store, &state, &tree, ACCOUNT, "harness", "dev", &item.id, "t", 150).unwrap();
    let again = add_link(&mut fx.store, &state, &tree, ACCOUNT, "harness", "dev", &item.id, "t", 151);
    assert!(again.is_ok(), "the stale state does not see the first link yet");
    let (state, tree) = load(&fx, Some("assistants"));
    let twice = add_link(&mut fx.store, &state, &tree, ACCOUNT, "harness", "dev", &item.id, "t", 152);
    assert!(matches!(twice, Err(WriteError::Invalid { .. })));
    let linked = effective(&state, ACCOUNT, &tree, "harness", Budget::default());
    assert_eq!(linked.laws.len(), 1, "the duplicate link is dropped");
    assert_eq!(linked.laws[0].via, Via::Linked);
    assert_eq!(linked.laws[0].owner, "dev");
    update_item(&mut fx.store, &state, ACCOUNT, "dev", &item.id, None, Some("version two"), "t", 400).unwrap();
    let (state, tree) = load(&fx, Some("assistants"));
    assert_eq!(texts(&effective(&state, ACCOUNT, &tree, "harness", Budget::default()).laws), ["version two"]);
    assert_eq!(texts(&effective(&state, ACCOUNT, &tree, "app", Budget::default()).laws), ["version two"]);
    let current = find_item(&state, ACCOUNT, "dev", &item.id).unwrap();
    assert_eq!((current.version, current.created_at), (2, 100));
    // Retiring the source breaks the link visibly instead of silently.
    retire_item(&mut fx.store, &state, ACCOUNT, "dev", &item.id, "obsolete", "t", 500).unwrap();
    let (state, tree) = load(&fx, Some("assistants"));
    let broken = effective(&state, ACCOUNT, &tree, "harness", Budget::default());
    assert!(broken.laws.is_empty());
    assert!(broken.notices.iter().any(|notice| notice.code == "broken_link"));
}

#[test]
fn legacy_notes_stay_in_the_chain_untouched() {
    let mut fx = tree_fixture();
    let a = note(&mut fx, "dev", &["instructions"], true, "root text");
    note(&mut fx, "app", &["todo"], true, "- one");
    note(&mut fx, "app", &["todo"], true, "- two");
    note(&mut fx, "app", &["journal"], true, "ignored: unclassified");
    note(&mut fx, "app", &["instructions"], false, "ignored: not pinned");
    let before = fx.store.events().unwrap().len();
    let (state, tree) = load(&fx, Some("assistants"));
    let deep = effective(&state, ACCOUNT, &tree, "deep", Budget::default());
    assert_eq!(deep.legacy.len(), 1);
    assert_eq!(deep.legacy[0].note_id, a);
    assert_eq!(deep.legacy[0].via, "inherited");
    assert_eq!(deep.todo.len(), 2);
    assert!(deep.notices.iter().any(|notice| notice.code == "multiple_todo"));
    assert!(render(&deep).contains("root text"));
    assert_eq!(fx.store.events().unwrap().len(), before, "reading writes nothing");
}

#[test]
fn legacy_notes_of_the_general_folder_do_not_cross_roots() {
    let mut fx = tree_fixture();
    let general = note(&mut fx, "assistants", &["instructions"], true, "general legacy text");
    let (state, tree) = load(&fx, Some("assistants"));
    let ids = |space: &str| effective(&state, ACCOUNT, &tree, space, Budget::default()).legacy.into_iter().map(|n| n.note_id).collect::<Vec<_>>();
    assert_eq!(ids("harness"), [general.clone()], "inside the general folder, the normal chain applies");
    assert_eq!(ids("assistants"), [general]);
    assert!(ids("deep").is_empty(), "other roots only receive the laws");
}

#[test]
fn promote_keeps_the_source_and_refuses_a_foreign_passage() {
    let mut fx = tree_fixture();
    let id = note(&mut fx, "dev", &["instructions"], true, "Always   reply\nbriefly. Never guess.");
    let (state, tree) = load(&fx, Some("assistants"));
    let bad = promote(&mut fx.store, &state, &tree, ACCOUNT, "app", &id, ItemKind::Law, "invented text", "", "t", 200);
    assert!(matches!(bad, Err(WriteError::Invalid { field: "passage", .. })));
    let outside = promote(&mut fx.store, &state, &tree, ACCOUNT, "side", &id, ItemKind::Law, "Never guess.", "", "t", 200);
    assert!(outside.is_ok(), "side is below dev: the note is in its chain");
    let item = promote(&mut fx.store, &state, &tree, ACCOUNT, "dev", &id, ItemKind::Law, "Always reply briefly.", "Brief", "t", 201).unwrap();
    assert_eq!(item.source.as_deref(), Some(format!("note:{id}@v1").as_str()));
    let (state, _) = load(&fx, Some("assistants"));
    assert_eq!(resolve_source(&state, ACCOUNT, item.source.as_deref().unwrap()).unwrap().1, "dev");
    // A note of a sibling branch is not in the chain.
    let other = note(&mut fx, "harness", &["instructions"], true, "harness only");
    let (state, tree) = load(&fx, Some("assistants"));
    let sibling = promote(&mut fx.store, &state, &tree, ACCOUNT, "app", &other, ItemKind::Law, "harness only", "", "t", 202);
    assert!(matches!(sibling, Err(WriteError::NotFound)));
}

#[test]
fn import_is_all_or_nothing_and_idempotent() {
    let mut fx = tree_fixture();
    let items = vec![
        NewItem { kind: Some(ItemKind::Law), text: "first".into(), ..NewItem::default() },
        NewItem { kind: Some(ItemKind::Law), text: "second".into(), source: Some("note:abc@v1".into()), ..NewItem::default() },
    ];
    let (state, tree) = load(&fx, Some("assistants"));
    let (created, skipped) = import_items(&mut fx.store, &state, &tree, ACCOUNT, "dev", &items, "t", 100).unwrap();
    assert_eq!((created.len(), skipped), (2, 0));
    let (state, tree) = load(&fx, Some("assistants"));
    let (created, skipped) = import_items(&mut fx.store, &state, &tree, ACCOUNT, "dev", &items, "t", 101).unwrap();
    assert_eq!((created.len(), skipped), (0, 2));
    let bad = vec![items[0].clone(), NewItem { kind: Some(ItemKind::Law), text: String::new(), ..NewItem::default() }];
    assert!(import_items(&mut fx.store, &state, &tree, ACCOUNT, "app", &bad, "t", 102).is_err());
    let (state, _) = load(&fx, Some("assistants"));
    assert!(own(&state, ACCOUNT, "app").items.is_empty());
}

#[test]
fn reorder_and_budget_report_truncation() {
    let mut fx = tree_fixture();
    let a = add(&mut fx, None, "dev", ItemKind::Law, "alpha");
    let b = add(&mut fx, None, "dev", ItemKind::Law, "beta");
    let (state, tree) = load(&fx, None);
    reorder(&mut fx.store, &state, ACCOUNT, "dev", ItemKind::Law, &[b.id.clone(), a.id.clone()], "t", 300).unwrap();
    let (state, tree2) = load(&fx, None);
    assert_eq!(texts(&effective(&state, ACCOUNT, &tree2, "dev", Budget::default()).laws), ["beta", "alpha"]);
    let small = Budget { laws: 6, ..Budget::default() };
    let cut = effective(&state, ACCOUNT, &tree2, "dev", small);
    assert_eq!(cut.laws.iter().filter(|entry| entry.included).count(), 1);
    assert_eq!(cut.size.laws.omitted, 1);
    assert!(cut.size.laws.tokens <= 6);
    assert!(cut.notices.iter().any(|notice| notice.code == "over_budget"));
    assert!(!render(&cut).contains("alpha"));
    let _ = tree;
}

#[test]
fn legacy_budget_cuts_the_note_and_says_so() {
    let mut fx = tree_fixture();
    note(&mut fx, "dev", &["instructions"], true, &"word ".repeat(2000));
    let (state, tree) = load(&fx, None);
    let small = Budget { legacy: 200, ..Budget::default() };
    let cut = effective(&state, ACCOUNT, &tree, "dev", small);
    assert!(cut.legacy[0].truncated);
    assert!(cut.size.legacy.tokens <= 200);
    assert!(cut.legacy[0].text.ends_with("[cut: over budget]"));
}

#[test]
fn parent_loops_end_the_walk() {
    let fx = fixture(&[("a", Some("b")), ("b", Some("a"))]);
    let (state, tree) = load(&fx, None);
    let got = effective(&state, ACCOUNT, &tree, "a", Budget::default());
    assert!(got.notices.iter().any(|notice| notice.code == "cycle"));
    assert_eq!(got.chain.len(), 2);
}

#[test]
fn legacy_tags_are_classified_in_a_fixed_order() {
    let tags = |list: &[&str]| list.iter().map(|tag| tag.to_string()).collect::<Vec<_>>();
    assert_eq!(legacy_kind(&tags(&["todo", "instructions"])), Some(LegacyKind::Instructions));
    assert_eq!(legacy_kind(&tags(&["regles-todo"])), Some(LegacyKind::Rules));
    assert_eq!(legacy_kind(&tags(&["todo-old"])), None);
    assert_eq!(legacy_kind(&tags(&["consignes/ton"])), Some(LegacyKind::Instructions));
    assert_eq!(legacy_kind(&tags(&["profil-x"])), None);
}

#[test]
fn truth_rows_migrate_to_laws_keeping_content_order_source_and_history() {
    let mut fx = tree_fixture();
    let base = "old-laws-base";
    fx.store
        .append_batch(vec![NewEvent {
            account: ACCOUNT.into(), space: "dev".into(), kind: EventKind::BaseCreated,
            at: 40, actor: "old".into(),
            payload: json!({
                "id": base, "name": BASE_NAME, "created_at": 40,
                "columns": [
                    { "name": "kind", "kind": "text", "required": true },
                    { "name": "title", "kind": "text", "required": false },
                    { "name": "text", "kind": "text", "required": false },
                    { "name": "order", "kind": "number", "required": false },
                    { "name": "source", "kind": "text", "required": false },
                    { "name": "ref_space", "kind": "text", "required": false },
                    { "name": "ref_item", "kind": "text", "required": false }
                ]
            }),
        }])
        .unwrap();
    fx.store
        .append_batch(vec![NewEvent {
            account: ACCOUNT.into(), space: "dev".into(), kind: EventKind::RowsAdded,
            at: 50, actor: "old".into(),
            payload: json!({
                "base": base,
                "rows": [{
                    "id": "old-row", "at": 50, "author": "old", "source": "bots-ui",
                    "origin": [APP, "old-item"],
                    "values": {
                        "kind": "truth", "title": "Old title", "text": "old fact",
                        "order": 3.0, "source": "note:n1@v2"
                    }
                }]
            }),
        }])
        .unwrap();
    let before = fx.store.events().unwrap();
    let path = fx._dir.path().join("arcula.db");
    drop(fx.store);
    // A database left before the merge migration ran, as before the release.
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute("DELETE FROM laws_migration", []).unwrap();
    drop(conn);
    // Opening the store runs the additive migration once.
    let store = Store::open(&path).unwrap();
    let after = store.events().unwrap();
    assert_eq!(after.len(), before.len() + 1, "one RowSuperseded event, no journal rewrite");
    assert_eq!(after.last().unwrap().kind, EventKind::RowSuperseded);
    let state = store.state().unwrap();
    let owned = own(&state, ACCOUNT, "dev");
    assert_eq!(owned.items.len(), 1);
    let item = &owned.items[0];
    assert_eq!(item.id, "old-item");
    assert_eq!(item.kind, ItemKind::Law);
    assert_eq!(item.title, "Old title");
    assert_eq!(item.text, "old fact");
    assert_eq!(item.order, 3.0);
    assert_eq!(item.source.as_deref(), Some("note:n1@v2"));
    assert_eq!((item.created_at, item.version), (50, 2));
    assert_ne!(item.row, "old-row", "a new law row, the old row stays in the history");
    let base = base_of(&state, ACCOUNT, "dev").unwrap();
    assert_eq!(base.active_rows().count(), 1);
    assert!(base.row_by_id("old-row").is_some(), "the truth row is kept in the log");
    drop(store);
    // A second open changes nothing.
    let again = Store::open(&path).unwrap();
    assert_eq!(again.events().unwrap().len(), after.len());
    assert_eq!(own(&again.state().unwrap(), ACCOUNT, "dev").items[0].kind, ItemKind::Law);
}
