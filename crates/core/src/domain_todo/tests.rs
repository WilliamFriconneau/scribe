// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::event::EventKind;
use crate::tickets::Actor;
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
    for (space, parent) in [("perso", None), ("maison", Some("perso")), ("jardin", Some("maison")), ("sante", Some("perso")), ("travail", None), ("equipe", Some("travail"))] {
        store.append(ACCOUNT, space, EventKind::SpaceLabeled, "t", json!({ "label": space, "parent": parent })).unwrap();
    }
    Fixture { store, _dir: dir }
}

fn parents_of(state: &State) -> BTreeMap<String, Option<String>> {
    crate::bots::bootstrap::live_spaces(state, ACCOUNT)
}

fn scope(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

fn ticket(fx: &Fixture, space: &str, title: &str, body: &str, priority: i64, actor: &Actor, now: i64) -> String {
    let all = scope(&["perso", "maison", "jardin", "sante", "travail", "equipe"]);
    fx.store.ticket_create_with(ACCOUNT, &all, space, title, body, None, priority, actor, now).unwrap().id
}

fn todo(fx: &Fixture, viewer: &str, budget: usize) -> DomainTodo {
    let state = fx.store.state().unwrap();
    let parents = parents_of(&state);
    let labels = BTreeMap::new();
    domain_todo(Some(&fx.store), &state, ACCOUNT, &parents, &labels, viewer, budget, 1_000)
}

#[test]
fn only_flagged_tickets_and_pinned_todo_notes_of_the_domain_by_title() {
    let mut fx = fixture();
    let bot = Actor::Bot("maison".into());
    ticket(&fx, "jardin", "Tailler les rosiers", "SECRET-BODY-1", 3, &bot, 10);
    ticket(&fx, "sante", "Prendre rendez-vous", "SECRET-BODY-2", 1, &bot, 20);
    // Not flagged: a private card with no priority never shows, not even its title.
    ticket(&fx, "maison", "Carte privée sans priorité", "SECRET-BODY-3", 0, &bot, 30);
    // Another domain.
    ticket(&fx, "equipe", "Ticket du travail", "SECRET-BODY-4", 5, &bot, 40);
    fx.store
        .append(ACCOUNT, "maison", EventKind::NoteCreated, "t", json!({ "title": "Liste à faire", "body": "SECRET-NOTE-TEXT", "tags": ["todo"], "pinned": true }))
        .unwrap();
    // A pinned note that is not a todo, and an unpinned todo note.
    fx.store
        .append(ACCOUNT, "maison", EventKind::NoteCreated, "t", json!({ "title": "Journal", "body": "SECRET-JOURNAL", "tags": ["journal"], "pinned": true }))
        .unwrap();
    fx.store
        .append(ACCOUNT, "maison", EventKind::NoteCreated, "t", json!({ "title": "Brouillon todo", "body": "SECRET-NOTE-2", "tags": ["todo"], "pinned": false }))
        .unwrap();

    let result = todo(&fx, "jardin", TODO_BUDGET);
    let titles: Vec<&str> = result.items.iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles, ["Tailler les rosiers", "Prendre rendez-vous", "Liste à faire"], "{}", result.text);
    for hidden in ["SECRET", "Carte privée", "Ticket du travail", "Journal", "Brouillon"] {
        assert!(!result.text.contains(hidden), "{hidden} leaked:\n{}", result.text);
    }
    assert_eq!(result.domain, "perso");
    // The author shows when nobody holds the ticket; the state is there.
    assert!(result.text.contains("créé par bot:maison"), "{}", result.text);
    assert!(result.text.contains("open"), "{}", result.text);
    // The other domain sees only its own.
    let other = todo(&fx, "equipe", TODO_BUDGET);
    assert_eq!(other.items.len(), 1, "{}", other.text);
    assert_eq!(other.items[0].title, "Ticket du travail");
    assert!(!other.text.contains("rosiers"), "{}", other.text);
}

#[test]
fn a_claim_replaces_the_author_and_done_tickets_leave() {
    let fx = fixture();
    let bot = Actor::Bot("jardin".into());
    let all = scope(&["perso", "maison", "jardin", "sante"]);
    let id = ticket(&fx, "jardin", "À réserver", "", 2, &bot, 10);
    fx.store.ticket_claim(ACCOUNT, &all, &id, &bot, None, 20).unwrap();
    let result = todo(&fx, "maison", TODO_BUDGET);
    assert!(result.text.contains("réservé par bot:jardin"), "{}", result.text);
    fx.store.ticket_claim(ACCOUNT, &all, &id, &bot, None, 21).unwrap();
    let ticket = fx.store.ticket_get(ACCOUNT, &all, &id, 22).unwrap().ticket;
    fx.store
        .ticket_transition(ACCOUNT, &all, &id, crate::tickets::TicketState::Done, ticket.version, &bot, &Default::default(), 23)
        .unwrap();
    assert!(todo(&fx, "maison", TODO_BUDGET).items.is_empty());
}

#[test]
fn most_important_first_then_oldest_and_the_omitted_count_is_said() {
    let fx = fixture();
    let bot = Actor::Bot("maison".into());
    ticket(&fx, "maison", "Ancien priorité 1", "", 1, &bot, 5);
    ticket(&fx, "maison", "Récent priorité 1", "", 1, &bot, 50);
    ticket(&fx, "jardin", "Priorité 4", "", 4, &bot, 90);
    for index in 0..40 {
        ticket(&fx, "sante", &format!("Ticket de remplissage numéro {index} avec un titre assez long"), "", 1, &bot, 100 + index);
    }
    let full = todo(&fx, "jardin", 10_000);
    let titles: Vec<&str> = full.items.iter().map(|i| i.title.as_str()).collect();
    assert_eq!(&titles[..3], ["Priorité 4", "Ancien priorité 1", "Récent priorité 1"]);
    assert_eq!(full.omitted, 0);

    let cut = todo(&fx, "jardin", TODO_BUDGET);
    assert!(cut.tokens <= TODO_BUDGET, "{} tokens\n{}", cut.tokens, cut.text);
    assert!(cut.omitted > 0 && cut.items.len() + cut.omitted == 43, "{}", cut.text);
    assert!(cut.text.contains(&format!("(+{} éléments non affichés", cut.omitted)), "{}", cut.text);
    assert_eq!(cut.items[0].title, "Priorité 4");
}

#[test]
fn a_priority_out_of_range_is_refused() {
    let fx = fixture();
    let all = scope(&["perso", "maison"]);
    let bot = Actor::Bot("maison".into());
    assert!(fx.store.ticket_create_with(ACCOUNT, &all, "maison", "x", "", None, 10, &bot, 1).is_err());
}
