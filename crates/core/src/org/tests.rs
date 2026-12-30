// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

type Parents = BTreeMap<String, Option<String>>;

/// A live-like account: `perso` (40 folders, 6 levels), `travail` (10) and `assistants` (5).
pub(crate) fn live_like() -> Parents {
    let mut parents = Parents::new();
    fn add_to(parents: &mut Parents, name: &str, parent: Option<&str>) {
        parents.insert(name.to_string(), parent.map(str::to_string));
    }
    macro_rules! add {
        ($name:expr, $parent:expr) => {
            add_to(&mut parents, $name, $parent)
        };
    }
    add!("perso", None);
    // Four branches of `perso`, each a chain of depth 5 below the root (6 levels), plus leaves.
    for branch in ["maison", "sante", "finances", "projets"] {
        add!(branch, Some("perso"));
        let mut parent = branch.to_string();
        for level in 2..=5 {
            let name = format!("{branch}-n{level}");
            add!(&name, Some(&parent));
            add!(&format!("{name}-feuille"), Some(&parent));
            parent = name;
        }
        add!(&format!("{branch}-fond"), Some(&parent));
    }
    // 1 + 4 * (1 + 4 * 2 + 1) = 41 -> remove one leaf to get 40.
    parents.remove("projets-fond");
    add!("travail", None);
    for index in 1..=9 {
        add!(&format!("equipe-{index}"), Some("travail"));
    }
    add!("assistants", None);
    for name in ["gardien", "tri", "journal", "outils"] {
        add!(name, Some("assistants"));
    }
    parents
}

fn labels_of(parents: &Parents) -> BTreeMap<String, String> {
    parents.keys().map(|name| (name.clone(), format!("Libellé {name}"))).collect()
}

fn run(parents: &Parents, viewer: &str, detail: bool, budget: usize, bots: &BTreeMap<String, BotInfo>) -> Organisation {
    let labels = labels_of(parents);
    organisation(&OrgInput { parents, labels: &labels, bots, general: Some("assistants") }, viewer, detail, budget)
}

#[test]
fn the_fixture_has_55_folders_over_6_levels() {
    let parents = live_like();
    assert_eq!(parents.len(), 55);
    let deepest = parents.keys().map(|name| domain_folders(&parents, name).len()).max().unwrap();
    assert!(deepest > 1);
    let mut depth = 0;
    let mut current = "maison-n5-feuille".to_string();
    while let Some(Some(parent)) = parents.get(&current) {
        depth += 1;
        current = parent.clone();
    }
    assert_eq!(depth + 1, 6);
}

#[test]
fn a_leaf_sees_its_domain_within_budget_and_other_domains_as_one_line_each() {
    let parents = live_like();
    let none = BTreeMap::new();
    let org = run(&parents, "maison-n5-feuille", false, ORG_BUDGET, &none);
    assert!(org.tokens <= ORG_BUDGET, "{} tokens\n{}", org.tokens, org.text);
    assert!(org.text.contains("maison-n5-feuille (Libellé maison-n5-feuille) · hybrid ← tu es ici"), "{}", org.text);
    for rule in crate::prompt_text::RULES {
        assert!(org.text.contains(rule), "{rule}");
    }
    // Other domains are never expanded.
    assert!(org.text.contains("- travail (Libellé travail) : 10 dossiers"), "{}", org.text);
    assert!(org.text.contains("- assistants (Libellé assistants) : 5 dossiers"), "{}", org.text);
    assert!(!org.text.contains("equipe-1"), "{}", org.text);
    // The viewer, its ancestors and its siblings come first and are all listed.
    for name in ["perso", "maison", "maison-n2", "maison-n3", "maison-n4", "maison-n5", "maison-n5-feuille", "maison-n4-feuille"] {
        assert!(org.text.contains(&format!("- {name} ")), "{name} missing:\n{}", org.text);
    }
    // Whatever is folded is said.
    if org.shown < 40 {
        assert!(org.text.contains("Liste tronquée"), "{}", org.text);
    }
    assert_eq!(org.folders, 55);
}

#[test]
fn a_tight_budget_folds_by_tier_and_says_so() {
    let parents = live_like();
    let none = BTreeMap::new();
    let org = run(&parents, "maison-n5-feuille", false, 260, &none);
    assert!(org.shown < 40 && org.full_tokens > 260, "{org:?}");
    assert!(org.tokens <= 260 || org.shown <= 8, "{} tokens\n{}", org.tokens, org.text);
    assert!(org.text.contains("Liste tronquée"), "{}", org.text);
    assert!(org.text.contains("non listés"), "{}", org.text);
    // The cut hits the far branches before the near ones.
    assert!(org.text.contains("- maison-n5-feuille "), "{}", org.text);
    assert!(!org.text.contains("- projets-n3 "), "{}", org.text);
    // Every folded folder is accounted for: listed + folded = the domain.
    let hidden: usize = org.folded.iter().filter(|f| f.reason == "budget").map(|f| f.count).sum();
    assert_eq!(org.shown + hidden, 40, "{:?}", org.folded);
    // The other domains stay one line each whatever the budget.
    assert!(org.folded.iter().any(|f| f.reason == "other_domain" && f.under == "travail" && f.count == 10));
}

#[test]
fn modes_follow_the_place_in_the_tree_unless_explicit() {
    let parents = live_like();
    let mut bots = BTreeMap::new();
    let labels = labels_of(&parents);
    fn input<'a>(parents: &'a Parents, labels: &'a BTreeMap<String, String>, bots: &'a BTreeMap<String, BotInfo>) -> OrgInput<'a> {
        OrgInput { parents, labels, bots, general: None }
    }
    let none = BTreeMap::new();
    assert_eq!(effective_mode(&input(&parents, &labels, &none), "perso"), Mode::Plan);
    assert_eq!(effective_mode(&input(&parents, &labels, &none), "maison-n3"), Mode::Plan);
    assert_eq!(effective_mode(&input(&parents, &labels, &none), "maison-n3-feuille"), Mode::Hybrid);
    bots.insert("maison-n3-feuille".to_string(), BotInfo { mode: Some(Mode::Exec), ..BotInfo::default() });
    bots.insert("maison-n3".to_string(), BotInfo { mode: Some(Mode::Hybrid), ..BotInfo::default() });
    assert_eq!(effective_mode(&input(&parents, &labels, &bots), "maison-n3-feuille"), Mode::Exec);
    assert_eq!(effective_mode(&input(&parents, &labels, &bots), "maison-n3"), Mode::Hybrid);
    let org = run(&parents, "maison-n3-feuille", false, ORG_BUDGET, &bots);
    assert!(org.text.contains("maison-n3-feuille (Libellé maison-n3-feuille) · exec ← tu es ici"), "{}", org.text);
    assert!(org.text.contains("prends le prochain ticket faisable"), "{}", org.text);
    assert!(!org.text.contains("tu n'exécutes jamais"), "{}", org.text);
}

#[test]
fn a_manager_lists_the_bots_below_it_first() {
    let parents = live_like();
    let none = BTreeMap::new();
    let org = run(&parents, "maison-n3", false, ORG_BUDGET, &none);
    assert_eq!(org.mode, Mode::Plan);
    assert!(org.text.contains("tu n'exécutes jamais"), "{}", org.text);
    let below = org.text.find("Tes sous-dossiers et leurs bots").expect("below block");
    let rest = org.text.find("Le reste de ton domaine").expect("rest block");
    let child = org.text.find("- maison-n4 ").unwrap();
    let ancestor = org.text.find("- maison ").unwrap();
    assert!(below < child && child < rest && rest < ancestor, "{}", org.text);
    assert!(org.text.contains("(sous-dossiers ci-dessus)"), "{}", org.text);
    assert!(org.tokens <= ORG_BUDGET, "{}", org.tokens);
}

#[test]
fn only_the_supervisor_sees_harness_and_model() {
    let parents = live_like();
    let mut bots = BTreeMap::new();
    bots.insert(
        "maison-n5-feuille".to_string(),
        BotInfo { mode: None, harness: Some("pi-go".into()), model: Some("small".into()), roles: vec![] },
    );
    let plain = run(&parents, "gardien", false, ORG_BUDGET, &bots);
    assert!(!plain.text.contains("pi-go"), "{}", plain.text);
    let detailed = run(&parents, "perso", true, ORG_BUDGET, &bots);
    assert!(detailed.text.contains("· pi-go/small"), "{}", detailed.text);
}

#[test]
fn a_domain_is_its_own_root_only() {
    let parents = live_like();
    assert_eq!(domain_root(&parents, "equipe-3"), "travail");
    assert_eq!(domain_folders(&parents, "equipe-3").len(), 10);
    assert!(!domain_folders(&parents, "equipe-3").contains(&"perso".to_string()));
}

#[test]
fn the_cache_hits_until_the_live_tree_changes() {
    let mut parents = live_like();
    let labels = labels_of(&parents);
    let none = BTreeMap::new();
    let cache = OrgCache::new();
    let get = |parents: &Parents| {
        cache.get("alice", &OrgInput { parents, labels: &labels, bots: &none, general: None }, "maison-n5-feuille", false, ORG_BUDGET)
    };
    let first = get(&parents);
    let again = get(&parents);
    assert!(Arc::ptr_eq(&first, &again));
    assert_eq!(cache.stats(), (1, 1));

    // A move: the leaf goes under another branch.
    parents.insert("maison-n5-feuille".into(), Some("sante".into()));
    let moved = get(&parents);
    assert_eq!(cache.stats(), (1, 2), "a move is a miss");
    assert_ne!(moved.text, first.text);
    assert!(moved.text.contains("- sante "), "{}", moved.text);

    // A retirement: a sibling disappears from the live tree.
    parents.remove("sante-n2-feuille");
    let retired = get(&parents);
    assert_eq!(cache.stats(), (1, 3), "a retirement is a miss");
    assert!(!retired.text.contains("sante-n2-feuille"), "{}", retired.text);
    assert_eq!(get(&parents).text, retired.text);
    assert_eq!(cache.stats(), (2, 3));

    // An explicit invalidation drops the account.
    cache.invalidate("alice");
    let _ = get(&parents);
    assert_eq!(cache.stats(), (2, 4));
}
