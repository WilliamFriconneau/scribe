// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::event::EventKind;
use crate::laws::{create_item, effective_with, Budget, ItemKind, NewItem};
use crate::store::Store;
use serde_json::json;

const ACCOUNT: &str = "tester";

struct Fixture {
    store: Store,
    _dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("arcula.db")).unwrap();
    store.create_account(ACCOUNT, None).unwrap();
    for (space, parent) in [
        ("assistants", None),
        ("roles", Some("assistants")),
        ("developer", Some("roles")),
        ("reviewer", Some("roles")),
        ("perso", None),
        ("app-a", Some("perso")),
        ("app-b", Some("perso")),
        ("other", Some("perso")),
    ] {
        store.append(ACCOUNT, space, EventKind::SpaceLabeled, "t", json!({ "label": space, "parent": parent })).unwrap();
    }
    Fixture { store, _dir: dir }
}

fn tree(fx: &Fixture) -> (std::sync::Arc<State>, Tree) {
    let state = fx.store.state().unwrap();
    let parents = crate::bots::bootstrap::live_spaces(&state, ACCOUNT);
    (state, Tree::new(parents, Some("assistants")))
}

fn law(fx: &mut Fixture, space: &str, kind: ItemKind, title: &str, text: &str) {
    let (state, tree) = tree(fx);
    let new = NewItem { kind: Some(kind), title: title.into(), text: text.into(), source: None };
    create_item(&mut fx.store, &state, &tree, ACCOUNT, space, &new, "t", 10).unwrap();
}

fn skill(fx: &mut Fixture, role: &str, name: &str, description: &str) {
    let (state, tree) = tree(fx);
    laws::create_skill(&mut fx.store, &state, &tree, ACCOUNT, role, name, description, "Step 1. Do it.", "t", 11).unwrap();
}

fn settings(wears: &[(&str, Option<&[&str]>)]) -> BTreeMap<String, SettingsRow> {
    wears
        .iter()
        .map(|(space, roles)| {
            let row = SettingsRow {
                provider: None,
                model: None,
                effort: None,
                mode: None,
                roles: roles.map(|r| r.iter().map(|s| s.to_string()).collect()),
                tool_ceiling: None,
                context_tokens: None,
                budget_tokens: None,
                updated_at: 0,
            };
            (space.to_string(), row)
        })
        .collect()
}

fn resolved(fx: &Fixture, settings: &BTreeMap<String, SettingsRow>, space: &str) -> (Roles, laws::Effective) {
    let (state, tree) = tree(fx);
    let roles = resolve(&state, ACCOUNT, &tree, settings, &BTreeMap::new(), space);
    let effective = effective_with(&state, ACCOUNT, &tree, space, Budget::default(), &roles.items);
    (roles, effective)
}

#[test]
fn roles_come_after_the_general_laws_and_before_the_chain_with_their_sources() {
    let mut fx = fixture();
    law(&mut fx, "assistants", ItemKind::Law, "", "general law");
    law(&mut fx, "developer", ItemKind::Law, "", "role law");
    law(&mut fx, "perso", ItemKind::Law, "", "perso law");
    law(&mut fx, "app-a", ItemKind::Law, "", "own law");
    let set = settings(&[("app-a", Some(&["developer"]))]);
    let (roles, effective) = resolved(&fx, &set, "app-a");
    assert_eq!(roles.names(), ["developer"]);
    let order: Vec<(&str, &str)> = effective.laws.iter().map(|e| (e.text.as_str(), e.shown_in.as_str())).collect();
    assert_eq!(order, [("general law", "assistants"), ("role law", "developer"), ("perso law", "perso"), ("own law", "app-a")]);
    assert_eq!(effective.laws[1].via, laws::Via::Role);
    let text = laws::render(&effective);
    assert!(text.contains("[Role developer] role law"), "{text}");
}

#[test]
fn two_folders_wearing_the_same_role_get_identical_role_sections_and_an_edit_changes_both() {
    let mut fx = fixture();
    law(&mut fx, "developer", ItemKind::Law, "Tests", "Write a test first.");
    skill(&mut fx, "developer", "refactor", "Change structure without changing behaviour");
    let set = settings(&[("perso", Some(&["developer"]))]);
    // Both folders inherit the role from `perso`.
    let (roles_a, eff_a) = resolved(&fx, &set, "app-a");
    let (roles_b, eff_b) = resolved(&fx, &set, "app-b");
    assert_eq!(roles_a.from.as_deref(), Some("perso"));
    assert_eq!(render(&roles_a, ROLES_BUDGET), render(&roles_b, ROLES_BUDGET));
    let role_laws = |e: &laws::Effective| e.laws.iter().filter(|x| x.via == laws::Via::Role).map(|x| x.text.clone()).collect::<Vec<_>>();
    assert_eq!(role_laws(&eff_a), role_laws(&eff_b));
    assert_eq!(role_laws(&eff_a), ["Write a test first."]);
    assert!(render(&roles_a, ROLES_BUDGET).contains("- refactor — Change structure without changing behaviour"));

    // Edit the role: both folders change.
    let (state, _tree) = tree(&fx);
    let id = laws::own(&state, ACCOUNT, "developer").items[0].id.clone();
    laws::update_item(&mut fx.store, &state, ACCOUNT, "developer", &id, None, Some("Write a failing test first."), "t", 20).unwrap();
    skill(&mut fx, "developer", "release", "Cut a release");
    let (roles_a, eff_a) = resolved(&fx, &set, "app-a");
    let (roles_b, eff_b) = resolved(&fx, &set, "app-b");
    assert_eq!(role_laws(&eff_a), ["Write a failing test first."]);
    assert_eq!(role_laws(&eff_a), role_laws(&eff_b));
    assert_eq!(render(&roles_a, ROLES_BUDGET), render(&roles_b, ROLES_BUDGET));
    assert!(render(&roles_b, ROLES_BUDGET).contains("- release — Cut a release"));
    // A folder with no role is untouched; a folder can override with none.
    let none = settings(&[("perso", Some(&["developer"])), ("other", Some(&[]))]);
    let (roles_other, eff_other) = resolved(&fx, &none, "other");
    assert!(roles_other.defs.is_empty() && role_laws(&eff_other).is_empty());
    assert_eq!(render(&roles_other, ROLES_BUDGET), "");
}

#[test]
fn contradictions_between_roles_are_reported_and_the_stricter_wins() {
    let mut fx = fixture();
    law(&mut fx, "developer", ItemKind::Law, "Deploys", "Deploys happen on Fridays.");
    law(&mut fx, "reviewer", ItemKind::Law, "Deploys", "Deploys never happen on Fridays.");
    law(&mut fx, "developer", ItemKind::Law, "Review", "Merge without review.");
    law(&mut fx, "reviewer", ItemKind::Law, "Review", "Never merge without review.");
    let mut set = settings(&[("app-a", Some(&["developer", "reviewer"]))]);
    set.insert("developer".into(), settings(&[("developer", None)]).remove("developer").map(|mut r| { r.mode = Some("hybrid".into()); r }).unwrap());
    set.insert("reviewer".into(), settings(&[("reviewer", None)]).remove("reviewer").map(|mut r| { r.mode = Some("plan".into()); r }).unwrap());
    let (roles, effective) = resolved(&fx, &set, "app-a");
    assert_eq!(roles.mode, Some(Mode::Plan), "plan is stricter than hybrid");
    let codes: Vec<&str> = roles.notices.iter().map(|n| n.code).chain(effective.notices.iter().map(|n| n.code)).collect();
    assert!(codes.iter().filter(|c| **c == "role_conflict").count() >= 3, "{codes:?}");
    // Both laws stay: the folder must obey both, so the stricter wins.
    assert_eq!(effective.laws.iter().filter(|e| e.via == laws::Via::Role).count(), 4);
    let texts: Vec<&str> = effective.laws.iter().map(|e| e.text.as_str()).collect();
    assert!(texts.contains(&"Deploys happen on Fridays.") && texts.contains(&"Deploys never happen on Fridays."));
    assert!(render(&roles, ROLES_BUDGET).contains("Contradiction"));
}

#[test]
fn a_missing_role_is_reported_and_skipped() {
    let fx = fixture();
    let set = settings(&[("app-a", Some(&["ghost"]))]);
    let (roles, _) = resolved(&fx, &set, "app-a");
    assert!(roles.defs.is_empty());
    assert_eq!(roles.notices[0].code, "role_missing");
}

#[test]
fn the_ceiling_is_the_intersection_and_a_folder_cannot_widen_it() {
    let fx = fixture();
    let mut set = settings(&[("app-a", Some(&["developer", "reviewer"]))]);
    for (role, tools) in [("developer", vec!["read", "grep", "bash"]), ("reviewer", vec!["read", "grep", "write"])] {
        let mut row = settings(&[(role, None)]).remove(role).unwrap();
        row.tool_ceiling = Some(tools.into_iter().map(String::from).collect());
        set.insert(role.into(), row);
    }
    let (roles, _) = resolved(&fx, &set, "app-a");
    let ceiling = roles.tool_ceiling.clone().unwrap();
    assert_eq!(ceiling, ["read", "grep"]);
    let granted: Vec<String> = ["read", "bash", "write", "grep"].map(String::from).to_vec();
    assert_eq!(apply_ceiling(&granted, &ceiling), ["read", "grep"]);
    // A grant narrower than the ceiling stays narrower.
    assert_eq!(apply_ceiling(&["read".to_string()], &ceiling), ["read"]);
    // The settings column round-trips through the store.
    let bots = fx.store.bot_settings_set_tool_ceiling(ACCOUNT, "developer", Some(&["read".to_string()]), 5).unwrap();
    assert!(bots);
    assert_eq!(fx.store.bot_settings_of(ACCOUNT).unwrap()["developer"].tool_ceiling.as_deref(), Some(&["read".to_string()][..]));
}

#[test]
fn roles_setting_round_trips_and_is_inherited() {
    let fx = fixture();
    assert!(fx.store.bot_settings_set_roles(ACCOUNT, "perso", Some(&["developer".to_string()]), 5).unwrap());
    assert!(fx.store.bot_settings_set_roles(ACCOUNT, "other", Some(&[]), 6).unwrap());
    let settings = fx.store.bot_settings_of(ACCOUNT).unwrap();
    let (state, tree) = tree(&fx);
    assert_eq!(worn_names(&tree.parents, &settings, "app-b"), (vec!["developer".to_string()], Some("perso".to_string())));
    assert_eq!(worn_names(&tree.parents, &settings, "other"), (Vec::<String>::new(), Some("other".to_string())));
    let _ = state;
    assert!(fx.store.bot_settings_set_roles(ACCOUNT, "perso", None, 7).unwrap());
    let settings = fx.store.bot_settings_of(ACCOUNT).unwrap();
    assert_eq!(worn_names(&tree.parents, &settings, "app-b").0, Vec::<String>::new());
}

#[test]
fn skills_are_found_by_name_and_names_are_unique() {
    let mut fx = fixture();
    skill(&mut fx, "developer", "Refactor", "Change structure");
    let (state, tree) = tree(&fx);
    let err = laws::create_skill(&mut fx.store, &state, &tree, ACCOUNT, "developer", "refactor", "again", "", "t", 12);
    assert!(err.is_err());
    let set = settings(&[("app-a", Some(&["developer"]))]);
    let roles = resolve(&state, ACCOUNT, &tree, &set, &BTreeMap::new(), "app-a");
    let (def, found) = roles.skill(" REFACTOR ").unwrap();
    assert_eq!((def.name.as_str(), found.procedure.as_str()), ("developer", "Step 1. Do it."));
    assert!(roles.skill("missing").is_none());
}
