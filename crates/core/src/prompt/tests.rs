// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::bots::read::SettingsRow;
use crate::event::EventKind;
use crate::laws::{create_item, effective_with, Budget, ItemKind, NewItem, Tree};
use crate::tickets::Actor;
use serde_json::json;

const ACCOUNT: &str = "tester";

/// The final instructions of a leaf folder, word for word: organisation (with the tree, modes and
/// roles), roles, laws with their sources, shared todo of the domain, own text of the bot.
#[test]
fn snapshot_of_the_instructions_of_a_leaf_folder() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("arcula.db")).unwrap();
    store.create_account(ACCOUNT, None).unwrap();
    for (space, label, parent) in [
        ("assistants", "Assistants", None),
        ("roles", "Rôles", Some("assistants")),
        ("developer", "Developer", Some("roles")),
        ("perso", "Perso", None),
        ("maison", "Foyer", Some("perso")),
        ("jardin", "Jardin", Some("maison")),
        ("cuisine", "Cuisine", Some("maison")),
        ("travail", "Travail", None),
        ("equipe", "Équipe", Some("travail")),
    ] {
        store.append(ACCOUNT, space, EventKind::SpaceLabeled, "t", json!({ "label": label, "parent": parent })).unwrap();
    }
    let state = store.state().unwrap();
    let parents = crate::bots::bootstrap::live_spaces(&state, ACCOUNT);
    let tree = Tree::new(parents.clone(), Some("assistants"));
    for (space, kind, text) in [
        ("assistants", ItemKind::Law, "Answer in French."),
        ("developer", ItemKind::Law, "Write a test first."),
        ("maison", ItemKind::Truth, "The house has a garden."),
        ("jardin", ItemKind::Law, "Never water at noon."),
    ] {
        let state = store.state().unwrap();
        create_item(&mut store, &state, &tree, ACCOUNT, space, &NewItem { kind: Some(kind), title: String::new(), text: text.into(), source: None }, "t", 10).unwrap();
    }
    let state = store.state().unwrap();
    crate::laws::create_skill(&mut store, &state, &tree, ACCOUNT, "developer", "refactor", "Change structure, not behaviour", "Step one.", "t", 11).unwrap();
    let all: Vec<String> = parents.keys().cloned().collect();
    store.ticket_create_with(ACCOUNT, &all, "jardin", "Tailler la haie", "hidden body", None, 2, &Actor::Bot("maison".into()), 20).unwrap();
    store
        .append(ACCOUNT, "cuisine", EventKind::NoteCreated, "t", json!({ "title": "Liste de la cuisine", "body": "hidden text", "tags": ["todo"], "pinned": true }))
        .unwrap();
    store.bot_settings_set_roles(ACCOUNT, "maison", Some(&["developer".to_string()]), 5).unwrap();
    store.bot_settings_set_tool_ceiling(ACCOUNT, "developer", Some(&["read".to_string(), "grep".to_string()]), 5).unwrap();
    store.bot_ensure(ACCOUNT, "developer", 5).unwrap();

    let state = store.state().unwrap();
    let settings: BTreeMap<String, SettingsRow> = store.bot_settings_of(ACCOUNT).unwrap();
    let instructions: BTreeMap<String, String> = [("developer".to_string(), "Work in small steps.".to_string())].into();
    let labels: BTreeMap<String, String> = parents.keys().map(|n| (n.clone(), state.spaces.get(&(ACCOUNT.to_string(), n.clone())).and_then(|s| s.label.clone()).unwrap_or_else(|| n.clone()))).collect();
    let resolved = roles::resolve(&state, ACCOUNT, &tree, &settings, &instructions, "jardin");
    let effective = effective_with(&state, ACCOUNT, &tree, "jardin", Budget::default(), &resolved.items);
    let bots: BTreeMap<String, BotInfo> = parents
        .keys()
        .map(|n| (n.clone(), BotInfo { roles: roles::worn_names(&parents, &settings, n).0.into_iter().filter(|r| r == "developer").collect(), ..BotInfo::default() }))
        .collect();
    let cache = OrgCache::new();
    let built = assemble(
        &PromptInput {
            store: Some(&store),
            state: &state,
            account: ACCOUNT,
            parents: &parents,
            labels: &labels,
            bots: &bots,
            general: Some("assistants"),
            viewer: "jardin",
            detail: false,
            instructions: Some("Be kind to the plants."),
            roles: &resolved,
            now: 100,
            cache: &cache,
        },
        &effective,
    );
    let expected = "\
## Organisation
Chaque dossier a un bot responsable.
Tu ne lis que ton dossier et ses sous-dossiers.
Demande hors de ton dossier ou de tes outils : enregistre-la avec l'outil handoff, puis dis le dossier et le numéro. Jamais de demande perdue.
Les bots peuvent se parler.
Tiens la todo à jour.
Tiens la note d'état de ton dossier à jour : une seule note étiquetée state, créée une fois puis remplacée avec supersede.
Ton mode : hybride. Tu mets à jour et ordonnes la todo et tu aides à réfléchir, et tu prends le prochain ticket faisable pour le terminer avec un changement d'état et un commentaire de résultat.
Dossiers de ton domaine (nom (libellé) · mode du bot) :
- perso (Perso) · plan
  - maison (Foyer) · plan · rôles : developer
    - cuisine (Cuisine) · hybrid · rôles : developer
    - jardin (Jardin) · hybrid · rôles : developer ← tu es ici
Autres domaines (hors de ta portée, non détaillés) :
- assistants (Assistants) : 3 dossiers
- travail (Travail) : 2 dossiers

## Environnement
Écris les fichiers temporaires dans $TMPDIR, jamais dans /tmp : /tmp n'est pas accessible en écriture.
Chromium headless fonctionne dans cet environnement : capture de page web avec `chromium \
--screenshot=FILE URL` (https uniquement, aucun serveur local à écouter).
Tu ne vois que ton dossier de travail, les programmes système et les outils en lecture seule et la mémoire de ton dossier ; la racine, les dossiers de données du serveur et les autres dossiers te sont refusés.
Aucun dépôt de projet n'est présent dans ton dossier de travail et aucun identifiant Git ne t'est fourni : sans outil listé pour cela, ne tente pas d'accéder à un dépôt, de publier ou de déployer.
Ne dis jamais qu'un code, un serveur ou un dépôt existe, ni dans quelle langue il est écrit, sans l'avoir lu dans les notes de ton dossier ou dans ton dossier de travail : dis que tu ne sais pas et passe la main.

## Rôles
Tu portes le rôle : developer.
### developer (Developer)
Méthode : Work in small steps.
Plafond d'outils : read, grep
Compétences (lis le détail d'une compétence avec l'outil skill_read) :
- refactor — Change structure, not behaviour

## Laws (must be followed)
- [General] Answer in French.
- [Role developer] Write a test first.
- [jardin] Never water at noon.

## Truths (hold for this folder)
- [maison] The house has a garden.

## Todo du domaine (Perso)
Éléments épinglés et tickets prioritaires de tout ton domaine (titres seulement). Mets-la à jour quand tu termines ou apprends quelque chose.
- [2] Tailler la haie · Jardin · open · créé par bot:maison
- [1] Liste de la cuisine · Cuisine · note épinglée

Be kind to the plants.";
    assert_eq!(built.text, expected, "\n{}", built.text);
    assert!(!built.text.contains("hidden"));
    let names: Vec<&str> = built.sections.iter().map(|s| s.name).collect();
    assert_eq!(names, ["organisation", "environment", "roles", "laws", "truths", "legacy", "branch_todo", "domain_todo", "own"]);
    assert!(built.sections.iter().all(|s| s.tokens <= s.budget || s.budget == 0));
}

#[test]
fn the_environment_section_is_always_present_without_own_instructions() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("arcula.db")).unwrap();
    store.create_account(ACCOUNT, None).unwrap();
    store.append(ACCOUNT, "home", EventKind::SpaceLabeled, "t", json!({ "label": "Accueil", "parent": null })).unwrap();
    let state = store.state().unwrap();
    let parents = crate::bots::bootstrap::live_spaces(&state, ACCOUNT);
    let tree = Tree::new(parents.clone(), Some("home"));
    let labels: BTreeMap<String, String> = parents
        .keys()
        .map(|n| (n.clone(), state.spaces.get(&(ACCOUNT.to_string(), n.clone())).and_then(|s| s.label.clone()).unwrap_or_else(|| n.clone())))
        .collect();
    let settings = BTreeMap::new();
    let instructions = BTreeMap::new();
    let resolved = roles::resolve(&state, ACCOUNT, &tree, &settings, &instructions, "home");
    let effective = effective_with(&state, ACCOUNT, &tree, "home", Budget::default(), &resolved.items);
    let bots = BTreeMap::new();
    let cache = OrgCache::new();
    let built = assemble(
        &PromptInput {
            store: Some(&store),
            state: &state,
            account: ACCOUNT,
            parents: &parents,
            labels: &labels,
            bots: &bots,
            general: Some("home"),
            viewer: "home",
            detail: false,
            instructions: None,
            roles: &resolved,
            now: 100,
            cache: &cache,
        },
        &effective,
    );
    let section = built.sections.iter().find(|s| s.name == "environment").expect("environment section");
    assert_eq!(section.label, "Environnement");
    assert_eq!(section.tokens, section.budget);
    let environment = built.text.split("## Environnement").nth(1).expect("environment heading");
    assert!(environment.contains("$TMPDIR") && environment.contains("/tmp"), "{environment}");
    assert!(environment.contains("Chromium headless") && environment.contains("chromium --screenshot=FILE URL") && environment.contains("https uniquement") && environment.contains("aucun serveur local"), "{environment}");
    assert!(environment.contains("mémoire de ton dossier") && environment.contains("dossiers de données du serveur"), "{environment}");
    assert!(environment.contains("dépôt de projet") && environment.contains("publier") && environment.contains("déployer"), "{environment}");
    assert!(environment.contains("dis que tu ne sais pas et passe la main"), "{environment}");
}
