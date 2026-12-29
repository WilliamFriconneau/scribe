// SPDX-License-Identifier: AGPL-3.0-only
//! Importing a to-do file, launched by the command on a **copy** of an existing
//! base: the report (card count and titles) goes to output, the copy
//! receives the cards, the original base is not touched by a single byte.
#[path = "common/scratch.rs"]
mod scratch;
use std::path::Path;
use std::process::{Command, Output};

use arcula_core::Store;

const FIXTURE: &str = concat!(
    "# Projet\n",
    "\n",
    "## Prêt (sans Mac)\n",
    "- [ ] Première ligne ouverte\n",
    "  - son détail, gardé\n",
    "- [ ] Deuxième ligne ouverte\n",
    "- [x] Une ligne cochée : elle ne devient pas une carte\n",
    "\n",
    "## Attente Mac\n",
    "- [ ] Compiler sur la machine\n",
    "\n",
    "## En cours\n",
    "- [ ] En cours, reprise du 24/12\n",
);

const TITLES: [&str; 4] = [
    "Première ligne ouverte",
    "Deuxième ligne ouverte",
    "Compiler sur la machine",
    "En cours, reprise du 24/12",
];

/// The real to-do file has lines thousands of characters long, longer
/// than a card title accepts: the import must still go through.
const LONG_LINE: &str = "Ligne interminable, comme dans le vrai fichier : ";

/// The command, called as in real life: the instance base with `--db`, the account separately,
/// and `--account-db` to target the copy.
fn import(instance: &Path, account: &Path, file: &Path, dry_run: bool) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_scribe"));
    command
        .arg("--db")
        .arg(instance)
        .arg("todo-import")
        .arg(file)
        .arg("--account")
        .arg("alice")
        .arg("--vault")
        .arg("Projet")
        .arg("--account-db")
        .arg(account);
    if dry_run {
        command.arg("--dry-run");
    }
    command.output().unwrap()
}

/// A starting base that looks like the real one: an account and two cards already there.
fn starting_base(dir: &Path) -> std::path::PathBuf {
    let base = dir.join("source-arcula.db");
    let instance = dir.join("instance-arcula.db");
    Store::open(&instance).unwrap().create_account("alice", None).unwrap();
    let store = Store::open(&base).unwrap();
    for title in ["Une carte deja la", "Une autre carte deja la"] {
        store
            .card_add_many(
                "alice",
                &[(
                    arcula_core::NewCard {
                        space: "Notes",
                        title: title,
                        body: "",
                        priority: 0,
                        due: None,
                        repeats: None,
                    },
                    Vec::new(),
                )],
                "test",
                1_700_000_000,
            )
            .unwrap();
    }
    drop(store);
    base
}

/// A copy, like copying the real base before running anything on it.
fn copy_base(base: &Path, to: &Path) -> std::path::PathBuf {
    let copy = to.join("arcula.db");
    std::fs::copy(base, &copy).unwrap();
    let wal = base.with_extension("db-wal");
    if wal.exists() {
        std::fs::copy(&wal, copy.with_extension("db-wal")).unwrap();
    }
    copy
}

/// The test file: the fixture lines, plus one very long line.
fn starting_file(dir: &Path) -> std::path::PathBuf {
    let file = dir.join("todo.md");
    let long_line = format!("{LONG_LINE}{}", "un motif de plus, ".repeat(40));
    std::fs::write(&file, format!("{FIXTURE}\n## En cours\n- [ ] {long_line}\n")).unwrap();
    file
}

#[test]
fn the_command_imports_into_a_copy_and_returns_the_count_and_titles() {
    let (dir, _guard) = scratch::scratch();
    let source = starting_base(&dir);
    let before = std::fs::read(&source).unwrap();
    let copy_dir = dir.join("copie");
    std::fs::create_dir_all(&copy_dir).unwrap();
    let copy = copy_base(&source, &copy_dir);
    let file = starting_file(&dir);

    let output = import(&dir.join("instance-arcula.db"), &copy, &file, false);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(report.contains("5 cartes dans le coffre « Projet »"), "{report}");
    for title in TITLES {
        assert!(report.contains(&format!("- {title}")), "{title} missing from: {report}");
    }
    assert!(report.contains(&format!("- {LONG_LINE}")), "the long line is cut on a word boundary: {report}");
    assert!(!report.contains("Une ligne cochée"), "checked lines stay in the file");

    // The copy received the cards, next to the ones already there.
    let state = Store::open(&copy).unwrap();
    let project = state.cards("alice", Some("Projet"), 1_700_000_001).unwrap();
    let titles: Vec<&str> = project.iter().map(|card| card.title.as_str()).collect();
    assert_eq!(&titles[..4], &TITLES[..], "one card per open line, in file order");
    assert!(titles[4].starts_with(LONG_LINE), "title cut: {}", titles[4]);
    assert!(titles[4].len() <= 300, "title within a card limit: {}", titles[4].len());
    let long_line = project.iter().find(|card| card.title.starts_with(LONG_LINE)).unwrap();
    assert!(long_line.body.starts_with(LONG_LINE), "the whole text is in the body");
    assert!(long_line.body.len() > 700, "nothing from the line is lost: {} bytes", long_line.body.len());
    assert_eq!(state.cards("alice", Some("Notes"), 1_700_000_001).unwrap().len(), 2);
    drop(state);

    // The original base has not moved by a byte, and neither has the file.
    assert_eq!(std::fs::read(&source).unwrap(), before, "the source base stays intact");
    let file_text = std::fs::read_to_string(&file).unwrap();
    assert!(file_text.ends_with('\n') && file_text.starts_with("# Projet"));
}

#[test]
fn dry_run_returns_the_report_without_writing_anything() {
    let (dir, _guard) = scratch::scratch();
    let source = starting_base(&dir);
    let before = std::fs::read(&source).unwrap();
    let file = starting_file(&dir);

    let output = import(&dir.join("instance-arcula.db"), &source, &file, true);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(report.contains("5 lignes ouvertes"), "{report}");
    assert_eq!(std::fs::read(&source).unwrap(), before, "nothing written: identical base");
    let state = Store::open(&source).unwrap();
    assert!(state.cards("alice", Some("Projet"), 1_700_000_001).unwrap().is_empty());
}
