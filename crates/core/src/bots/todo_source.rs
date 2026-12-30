// SPDX-License-Identifier: AGPL-3.0-only
//! Where the Todo tab of a folder gets its tasks: native cards, git tickets or nothing.
//!
//! A small table of its own, created on first use, so the bot tables and their migrations stay
//! untouched. Keyed by account and space like every bot row. A folder with no row has not chosen.

use rusqlite::{params, OptionalExtension};

use crate::error::Result;
use crate::store::Store;

/// The sources a folder can choose.
pub const SOURCES: [&str; 3] = ["native", "git", "none"];

/// The choice of a folder: the source and, for git tickets, the linked repository (`owner/name`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodoSource {
    pub source: String,
    pub repo: Option<String>,
    pub updated_at: i64,
}

/// True for `owner/name` with the characters GitHub allows, at most 200 long.
pub fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else { return false };
    let ok = |part: &str| !part.is_empty() && part.len() <= 100 && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    repo.len() <= 200 && ok(owner) && ok(name)
}

impl Store {
    fn todo_source_table(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS bot_todo_source (
                account TEXT NOT NULL,
                space TEXT NOT NULL,
                source TEXT NOT NULL CHECK (source IN ('native', 'git', 'none')),
                repo TEXT,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (account, space)
            );",
        )?;
        Ok(())
    }

    /// The choice of a space, or `None` when it has not chosen.
    pub fn bot_todo_source(&self, account: &str, space: &str) -> Result<Option<TodoSource>> {
        self.todo_source_table()?;
        Ok(self
            .conn
            .query_row(
                "SELECT source, repo, updated_at FROM bot_todo_source WHERE account = ?1 AND space = ?2",
                params![account, space],
                |row| Ok(TodoSource { source: row.get(0)?, repo: row.get(1)?, updated_at: row.get(2)? }),
            )
            .optional()?)
    }

    /// Records the choice of a space. `source` must be one of [`SOURCES`]; a repository that is not
    /// given keeps the one already linked, and an empty one (`Some("")`) unlinks it.
    pub fn bot_set_todo_source(&self, account: &str, space: &str, source: &str, repo: Option<&str>, now: i64) -> Result<()> {
        self.todo_source_table()?;
        self.conn.execute(
            "INSERT INTO bot_todo_source (account, space, source, repo, updated_at) VALUES (?1, ?2, ?3, NULLIF(?4, ''), ?5)
             ON CONFLICT (account, space) DO UPDATE SET source = excluded.source,
                 repo = CASE WHEN ?4 = '' THEN NULL ELSE COALESCE(excluded.repo, bot_todo_source.repo) END, updated_at = excluded.updated_at",
            params![account, space, source, repo, now],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::valid_repo;
    use crate::store::Store;

    #[test]
    fn an_empty_repository_unlinks_and_none_keeps_it() {
        let store = Store::in_memory().unwrap();
        store.bot_set_todo_source("a", "s", "git", Some("example-org/example"), 1).unwrap();
        store.bot_set_todo_source("a", "s", "git", None, 2).unwrap();
        assert_eq!(store.bot_todo_source("a", "s").unwrap().unwrap().repo.as_deref(), Some("example-org/example"));
        store.bot_set_todo_source("a", "s", "native", Some(""), 3).unwrap();
        let found = store.bot_todo_source("a", "s").unwrap().unwrap();
        assert_eq!((found.source.as_str(), found.repo), ("native", None));
        store.bot_set_todo_source("a", "fresh", "native", Some(""), 4).unwrap();
        assert_eq!(store.bot_todo_source("a", "fresh").unwrap().unwrap().repo, None);
    }

    #[test]
    fn repositories_are_owner_slash_name() {
        assert!(valid_repo("example-org/example.repo"));
        assert!(!valid_repo("example-org"));
        assert!(!valid_repo("a/b/c"));
        assert!(!valid_repo("a/ b"));
        assert!(!valid_repo("/b"));
    }
}
