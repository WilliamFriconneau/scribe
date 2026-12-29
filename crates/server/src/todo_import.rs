// SPDX-License-Identifier: AGPL-3.0-only
//! Turning a markdown to-do file into cards: **open lines only**.
//! A new dedicated vault receives these lines, without touching the file or checked lines:
//! a board starting with 57 "Done" cards shows the archive, not the work.
//! A file is never modified: it stays the source, and the import can be deleted in one
//! block since the vault is dedicated.

use arcula_core::CardState;

/// Length a card accepts for its title, in bytes (the same as the core).
const TITLE_MAX: usize = 300;

/// An open line of the file, as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenLine {
    /// The `## ...` section under which it is located.
    pub section: String,
    /// The line text, without the checkbox nor edge spaces.
    pub text: String,
    /// The indented bullets that follow: the line detail, kept whole.
    pub details: Vec<String>,
    /// The line number in the file, to find the origin.
    pub number: usize,
}

impl OpenLine {
    /// The state and block reason the section gives this line.
    /// An unknown section gives "to do" without block: no line is lost.
    pub fn state(&self) -> (CardState, Option<&'static str>) {
        let section = self.section.to_lowercase();
        if section.contains("attente mac") {
            (CardState::Todo, Some("Mac"))
        } else if section.contains("attend validation") {
            (CardState::Todo, Some("Attend validation"))
        } else if section.contains("en cours") {
            (CardState::InProgress, None)
        } else {
            (CardState::Todo, None)
        }
    }

    /// The card title: the line text, cut at the last whole word when it
    /// exceeds the length a card accepts. The whole text stays in the body.
    pub fn title(&self) -> String {
        if self.text.len() <= TITLE_MAX {
            return self.text.clone();
        }
        // The room taken by the "..." cut mark counts in the limit.
        let mut cut = TITLE_MAX - '…'.len_utf8();
        while !self.text.is_char_boundary(cut) {
            cut -= 1;
        }
        let head = &self.text[..cut];
        let mut title = head[..head.rfind(' ').unwrap_or(cut)].trim_end().to_string();
        title.push('…');
        title
    }

    /// The card body: the whole text if the title had to be cut, then the detail
    /// of the line, then its origin. Nothing from the line is lost.
    pub fn body(&self, source: &str) -> String {
        let mut body = String::new();
        if self.text.len() > TITLE_MAX {
            body.push_str(&self.text);
            body.push_str("\n\n");
        }
        for detail in &self.details {
            body.push_str(detail);
            body.push('\n');
        }
        if !body.is_empty() && !body.ends_with("\n\n") {
            body.push('\n');
        }
        body.push_str(&format!("Taken from {source}, line {}, section \"{}\".", self.number, self.section));
        body
    }
}

/// Open lines (`- [ ]`) of a to-do file, in file order.
/// Checked lines (`- [x]`) are not taken: they stay in the file.
pub fn open_lines(markdown: &str) -> Vec<OpenLine> {
    let mut out: Vec<OpenLine> = Vec::new();
    let mut section = String::new();
    for (index, raw) in markdown.lines().enumerate() {
        let number = index + 1;
        let line = raw.trim_end();
        if line.starts_with("## ") {
            section = line.trim_start_matches("## ").trim().to_string();
            continue;
        }
        // An indented bullet is the detail of the open line before it.
        if let Some(detail) = indented(line) {
            if let Some(last) = out.last_mut() {
                last.details.push(detail);
            }
            continue;
        }
        if let Some(text) = open_item(line) {
            out.push(OpenLine { section: section.clone(), text, details: Vec::new(), number });
        }
    }
    out
}

/// `- [ ] text` or `* [ ] text`, at line start only.
fn open_item(line: &str) -> Option<String> {
    for marker in ["- [ ] ", "- [ ]", "* [ ] "] {
        if let Some(rest) = line.strip_prefix(marker) {
            let text = rest.trim();
            if !text.is_empty() {
                return Some(text.to_string());
            }
        }
    }
    None
}

/// `  - text`: an indented bullet, kept as is as detail.
fn indented(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    if !(line.starts_with("  ") || line.starts_with('\t')) {
        return None;
    }
    let text = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* "))?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// What the import actually wrote, for the proof returned to the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub vault: String,
    pub titles: Vec<String>,
}

/// Creates the requested vault if it does not exist yet, then one card per open line, in
/// file order: same title, same body, the state and block given by the section.
/// Nothing else is touched, and the file is never modified.
pub fn write(
    store: &mut arcula_core::Store,
    account: &str,
    vault: &str,
    source: &str,
    lines: &[OpenLine],
    now: i64,
) -> arcula_core::Result<Written> {
    let known = store
        .state()
        .map(|state| state.spaces.contains_key(&(account.to_string(), vault.to_string())))
        .unwrap_or(false);
    if !known {
        store.append(account, vault, arcula_core::EventKind::SpaceCreated, "import", serde_json::json!({ "label": vault }))?;
    }
    let writer = arcula_core::Writer::Person(account);
    // Everything is prepared before writing: a single batch, so all cards or none.
    let prepared: Vec<(String, String)> =
        lines.iter().map(|line| (line.title(), line.body(source))).collect();
    let cards: Vec<(arcula_core::NewCard<'_>, Vec<arcula_core::Dependency>)> = prepared
        .iter()
        .map(|(title, body)| {
            (
                arcula_core::NewCard {
                    space: vault,
                    title,
                    body,
                    priority: 0,
                    due: None,
                    repeats: None,
                },
                Vec::new(),
            )
        })
        .collect();
    let ids = store.card_add_many(account, &cards, "import", now)?;
    for (line, id) in lines.iter().zip(&ids) {
        let (state, blocked) = line.state();
        if state != arcula_core::CardState::Todo {
            store.card_move(account, id, state, writer, now)?;
        }
        if let Some(reason) = blocked {
            store.card_block(account, id, Some(reason), writer, now)?;
        }
    }
    Ok(Written { vault: vault.to_string(), titles: prepared.into_iter().map(|(title, _)| title).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "\
# Projet

## Prêt (sans Mac)
- [ ] Première ligne ouverte
  - son détail, gardé
  - un autre détail
- [x] Une ligne cochée : elle ne devient pas une carte

## Attente Mac
- [ ] Compiler sur la machine

## En cours
- [ ] En cours, reprise du 24/12

## Attend validation, ne pas y toucher
- [ ] Attend un accord

## ÉTAT, 25/12
- [ ] Une ligne dans une section inconnue

> Une citation ne devient rien
";

    #[test]
    fn only_open_lines_are_taken_and_none_is_lost() {
        let lines = open_lines(SOURCE);
        let titles: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Première ligne ouverte",
                "Compiler sur la machine",
                "En cours, reprise du 24/12",
                "Attend un accord",
                "Une ligne dans une section inconnue",
            ],
            "les cochées restent dans le fichier, les ouvertes sont toutes reprises"
        );
        assert_eq!(lines[0].details, ["son détail, gardé", "un autre détail"]);
        assert_eq!(lines[0].number, 4, "le numéro de la ligne d'origine");
        assert_eq!(lines[0].section, "Prêt (sans Mac)");
    }

    #[test]
    fn each_section_gives_its_state_and_block() {
        let lines = open_lines(SOURCE);
        assert_eq!(lines[0].state(), (CardState::Todo, None));
        assert_eq!(lines[1].state(), (CardState::Todo, Some("Mac")));
        assert_eq!(lines[2].state(), (CardState::InProgress, None));
        assert_eq!(lines[3].state(), (CardState::Todo, Some("Attend validation")));
        assert_eq!(lines[4].state(), (CardState::Todo, None), "section inconnue : à faire, rien de perdu");
    }

    #[test]
    fn the_body_keeps_the_detail_and_the_origin() {
        let lines = open_lines(SOURCE);
        let body = lines[0].body("Shared/todo/todo.md");
        assert!(body.starts_with("son détail, gardé\nun autre détail\n\n"), "{body}");
        assert!(body.ends_with("Repris de Shared/todo/todo.md, ligne 4, section « Prêt (sans Mac) »."), "{body}");
        // A line without detail still keeps its origin.
        assert!(lines[1].body("f.md").starts_with("Repris de f.md, ligne 10"), "{}", lines[1].body("f.md"));
    }

    #[test]
    fn the_vault_and_cards_carry_the_exact_titles_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = arcula_core::Store::open(dir.path().join("arcula.db")).unwrap();
        store.create_account("alice", None).unwrap();
        let lines = open_lines(SOURCE);
        let written = write(&mut store, "alice", "Projet", "f.md", &lines, 1_700_000_000).unwrap();
        assert_eq!(written.vault, "Projet");
        assert_eq!(written.titles, lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>());
        // The vault exists, and it carries exactly one card per open line.
        let state = store.state().unwrap();
        assert!(state.spaces.contains_key(&("alice".to_string(), "Projet".to_string())));
        let cards = store.cards("alice", Some("Projet"), 1_700_000_000).unwrap();
        assert_eq!(cards.len(), lines.len(), "aucune ligne perdue, aucune carte inventée");
        let shown: Vec<(String, &'static str, Option<String>)> = cards
            .iter()
            .map(|c| (c.title.clone(), c.state.as_str(), c.blocked_reason.clone()))
            .collect();
        assert!(shown.contains(&("Compiler sur la machine".to_string(), "a_faire", Some("Mac".to_string()))));
        assert!(shown.contains(&("En cours, reprise du 24/12".to_string(), "en_cours", None)));
        assert!(shown.contains(&("Attend un accord".to_string(), "a_faire", Some("Attend validation".to_string()))));
        // The file is not touched and the body keeps the origin.
        let card = store.cards("alice", Some("Projet"), 1_700_000_000).unwrap();
        assert!(card.iter().any(|c| c.title == "Première ligne ouverte" && c.body.contains("ligne 4")));
    }

    #[test]
    fn an_overlong_line_gives_a_cut_title_and_the_whole_text_in_the_body() {
        // The real to-do file has lines of several thousand characters: a card
        // accepts only 300 bytes of title, and nothing from the line must be lost.
        let long_text = format!("Décision du 24/12 : {}", "un motif de plus, ".repeat(60));
        let markdown = format!("## En cours\n- [ ] {long_text}\n");
        let lines = open_lines(&markdown);
        let title = lines[0].title();
        assert!(title.len() <= TITLE_MAX, "intitulé trop long : {} octets", title.len());
        assert!(title.ends_with('…'), "{title}");
        assert!(title.starts_with("Décision du 24/12 : un motif de plus"), "{title}");
        let body = lines[0].body("f.md");
        assert!(body.starts_with(long_text.trim_end()), "le texte entier reste dans le corps");
        assert!(body.contains("Repris de f.md, ligne 2"), "{body}");
    }

    #[test]
    fn a_short_line_keeps_its_whole_title_and_a_body_without_duplicate() {
        let lines = open_lines("- [ ] Court\n");
        assert_eq!(lines[0].title(), "Court");
        assert!(!lines[0].body("f.md").starts_with("Court"), "pas de doublon quand rien n'est coupé");
    }

    #[test]
    fn the_text_is_kept_as_is_without_being_rewritten() {
        let markdown = "- [ ] « guillemets », accents, `code` et 12 h 35 — tout reste\n";
        let lines = open_lines(markdown);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "« guillemets », accents, `code` et 12 h 35 — tout reste");
    }
}
