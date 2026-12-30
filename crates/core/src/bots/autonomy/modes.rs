// SPDX-License-Identifier: AGPL-3.0-only
//! Modes of the bots (#298): `plan`, `exec` or `hybrid`. (The word *role* is kept for the permanent
//! reusable profiles that several bots wear; a mode is only what a bot may take.)
//!
//! - A **plan** bot keeps the todo up to date, orders it and helps the person think. It never
//!   executes: the server gives it read tools only, no shell, no file writes, no registry MCP
//!   server, and the queue never hands it an execution ticket. It takes *plan* tickets: the
//!   plan ticket of a goal and the planning passes.
//! - An **exec** bot takes execution tickets and does the work.
//! - A **hybrid** bot does both.
//!
//! **The mode is not inherited.** A child of a planner does not become a planner. The default
//! comes from the place in the tree: a root folder, and any folder that has sub-folders, is
//! `plan` (the planners and managers); a leaf folder is `hybrid`. An explicit mode on a folder
//! overrides the default, and the setting shows where the mode comes from.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use crate::error::{Error, Result};
use crate::store::Store;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Plan,
    Exec,
    Hybrid,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Plan => "plan",
            Mode::Exec => "exec",
            Mode::Hybrid => "hybrid",
        }
    }

    pub fn parse(text: &str) -> Option<Mode> {
        match text {
            "plan" => Some(Mode::Plan),
            "exec" => Some(Mode::Exec),
            "hybrid" => Some(Mode::Hybrid),
            _ => None,
        }
    }

    /// Whether a bot of this mode takes tickets of this kind (`plan` or `exec`). Pure.
    pub fn takes(self, kind: &str) -> bool {
        match (self, kind) {
            (Mode::Hybrid, _) => true,
            (Mode::Plan, "plan") => true,
            (Mode::Exec, "exec") => true,
            _ => false,
        }
    }

    /// Whether the bot may run commands, write files and use writing tools. Only a plan bot may not.
    pub fn may_execute(self) -> bool {
        self != Mode::Plan
    }
}

/// The mode that applies to a folder and where it comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ModeRow {
    pub space: String,
    pub mode: Mode,
    /// `explicit`, `default: root folder`, `default: has sub-folders` or `default: leaf folder`.
    pub source: String,
    pub explicit: Option<Mode>,
}

/// Computes the modes of every folder from the tree (`space -> parent`) and the explicit
/// settings. Pure.
pub fn compute(spaces: &BTreeMap<String, Option<String>>, explicit: &BTreeMap<String, Mode>) -> Vec<ModeRow> {
    let parents: BTreeMap<&str, Option<&str>> = spaces
        .iter()
        .map(|(name, parent)| (name.as_str(), parent.as_deref().filter(|p| *p != name && spaces.contains_key(*p))))
        .collect();
    let with_children: BTreeSet<&str> = parents.values().flatten().copied().collect();
    parents
        .iter()
        .map(|(name, parent)| {
            let set = explicit.get(*name).copied();
            let (mode, source) = match set {
                Some(mode) => (mode, "explicit"),
                None if parent.is_none() => (Mode::Plan, "default: root folder"),
                None if with_children.contains(name) => (Mode::Plan, "default: has sub-folders"),
                None => (Mode::Hybrid, "default: leaf folder"),
            };
            ModeRow { space: name.to_string(), mode, source: source.to_string(), explicit: set }
        })
        .collect()
}

impl Store {
    fn autonomy_explicit_modes(&self, account: &str) -> Result<BTreeMap<String, Mode>> {
        let mut statement = self.conn().prepare("SELECT space, explicit FROM autonomy_modes WHERE account = ?1 AND explicit IS NOT NULL")?;
        let rows = statement
            .query_map(params![account], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().filter_map(|(space, mode)| Mode::parse(&mode).map(|mode| (space, mode))).collect())
    }

    /// Recomputes the modes of the account from the tree, keeping the explicit settings, and
    /// forgets the folders that are gone. The queue reads the result.
    pub fn autonomy_modes_refresh(&self, account: &str, spaces: &BTreeMap<String, Option<String>>) -> Result<Vec<ModeRow>> {
        let explicit = self.autonomy_explicit_modes(account)?;
        let rows = compute(spaces, &explicit);
        let keep: BTreeSet<&str> = rows.iter().map(|row| row.space.as_str()).collect();
        let known: Vec<String> = self
            .conn()
            .prepare("SELECT space FROM autonomy_modes WHERE account = ?1")?
            .query_map(params![account], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for space in known.iter().filter(|space| !keep.contains(space.as_str())) {
            self.conn().execute("DELETE FROM autonomy_modes WHERE account = ?1 AND space = ?2", params![account, space])?;
        }
        for row in &rows {
            self.conn().execute(
                "INSERT INTO autonomy_modes (account, space, explicit, effective, source) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(account, space) DO UPDATE SET explicit = excluded.explicit, effective = excluded.effective, source = excluded.source",
                params![account, row.space, row.explicit.map(Mode::as_str), row.mode.as_str(), row.source],
            )?;
        }
        Ok(rows)
    }

    /// Sets (or with `None` removes) the explicit mode of a folder, then recomputes.
    pub fn autonomy_mode_set(
        &self,
        account: &str,
        space: &str,
        mode: Option<Mode>,
        spaces: &BTreeMap<String, Option<String>>,
    ) -> Result<Vec<ModeRow>> {
        if !spaces.contains_key(space) {
            return Err(Error::NotFound("folder".into()));
        }
        self.conn().execute(
            "INSERT INTO autonomy_modes (account, space, explicit, effective, source) VALUES (?1, ?2, ?3, 'hybrid', '')
             ON CONFLICT(account, space) DO UPDATE SET explicit = excluded.explicit",
            params![account, space, mode.map(Mode::as_str)],
        )?;
        self.autonomy_modes_refresh(account, spaces)
    }

    /// The mode that applies to a folder. A folder that was never looked at is `hybrid`.
    pub fn autonomy_mode_of(&self, account: &str, space: &str) -> Result<Mode> {
        Ok(self
            .conn()
            .query_row("SELECT effective FROM autonomy_modes WHERE account = ?1 AND space = ?2", params![account, space], |row| row.get::<_, String>(0))
            .optional()?
            .and_then(|mode| Mode::parse(&mode))
            .unwrap_or(Mode::Hybrid))
    }

    pub fn autonomy_modes(&self, account: &str) -> Result<Vec<ModeRow>> {
        let mut statement = self.conn().prepare("SELECT space, effective, source, explicit FROM autonomy_modes WHERE account = ?1 ORDER BY space")?;
        let rows = statement
            .query_map(params![account], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, Option<String>>(3)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(space, mode, source, explicit)| {
                Some(ModeRow { space, mode: Mode::parse(&mode)?, source, explicit: explicit.as_deref().and_then(Mode::parse) })
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(list: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
        list.iter().map(|(name, parent)| (name.to_string(), parent.map(str::to_string))).collect()
    }

    fn mode(rows: &[ModeRow], space: &str) -> (Mode, String) {
        let row = rows.iter().find(|row| row.space == space).unwrap();
        (row.mode, row.source.clone())
    }

    #[test]
    fn the_default_comes_from_the_place_in_the_tree_and_is_not_inherited() {
        let spaces = tree(&[("root", None), ("house", Some("root")), ("garden", Some("house")), ("shed", Some("house")), ("lone", None)]);
        let rows = compute(&spaces, &BTreeMap::new());
        assert_eq!(mode(&rows, "root"), (Mode::Plan, "default: root folder".into()));
        assert_eq!(mode(&rows, "house"), (Mode::Plan, "default: has sub-folders".into()));
        // The children of a planner are not planners.
        assert_eq!(mode(&rows, "garden"), (Mode::Hybrid, "default: leaf folder".into()));
        assert_eq!(mode(&rows, "shed").0, Mode::Hybrid);
        // A root with nothing below it is still a root: a planner.
        assert_eq!(mode(&rows, "lone").0, Mode::Plan);
    }

    #[test]
    fn an_explicit_mode_overrides_the_default_and_does_not_reach_the_children() {
        let spaces = tree(&[("root", None), ("house", Some("root")), ("garden", Some("house"))]);
        let explicit = BTreeMap::from([("house".to_string(), Mode::Exec), ("garden".to_string(), Mode::Plan)]);
        let rows = compute(&spaces, &explicit);
        assert_eq!(mode(&rows, "house"), (Mode::Exec, "explicit".into()));
        assert_eq!(mode(&rows, "garden"), (Mode::Plan, "explicit".into()));
        assert_eq!(mode(&rows, "root").0, Mode::Plan);
        assert_eq!(rows.iter().find(|r| r.space == "house").unwrap().explicit, Some(Mode::Exec));
    }

    #[test]
    fn a_parent_that_is_unknown_makes_a_root() {
        let spaces = tree(&[("orphan", Some("gone")), ("self", Some("self"))]);
        let rows = compute(&spaces, &BTreeMap::new());
        assert_eq!(mode(&rows, "orphan").1, "default: root folder");
        assert_eq!(mode(&rows, "self").1, "default: root folder");
    }

    #[test]
    fn modes_take_the_right_tickets() {
        assert!(Mode::Plan.takes("plan") && !Mode::Plan.takes("exec"));
        assert!(Mode::Exec.takes("exec") && !Mode::Exec.takes("plan"));
        assert!(Mode::Hybrid.takes("plan") && Mode::Hybrid.takes("exec"));
        assert!(!Mode::Plan.may_execute() && Mode::Exec.may_execute() && Mode::Hybrid.may_execute());
    }

    #[test]
    fn the_store_keeps_explicit_modes_through_refreshes_and_forgets_removed_folders() {
        let store = Store::in_memory().unwrap();
        let spaces = tree(&[("root", None), ("leaf", Some("root"))]);
        store.autonomy_modes_refresh("a", &spaces).unwrap();
        assert_eq!(store.autonomy_mode_of("a", "leaf").unwrap(), Mode::Hybrid);
        store.autonomy_mode_set("a", "leaf", Some(Mode::Plan), &spaces).unwrap();
        assert_eq!(store.autonomy_mode_of("a", "leaf").unwrap(), Mode::Plan);
        // A new folder below `leaf`: `leaf` has sub-folders now, but its own setting stays.
        let more = tree(&[("root", None), ("leaf", Some("root")), ("deep", Some("leaf"))]);
        store.autonomy_modes_refresh("a", &more).unwrap();
        assert_eq!(store.autonomy_mode_of("a", "deep").unwrap(), Mode::Hybrid);
        store.autonomy_mode_set("a", "leaf", None, &more).unwrap();
        assert_eq!(store.autonomy_modes("a").unwrap().iter().find(|r| r.space == "leaf").unwrap().source, "default: has sub-folders");
        store.autonomy_modes_refresh("a", &spaces).unwrap();
        assert_eq!(store.autonomy_modes("a").unwrap().len(), 2);
        assert_eq!(store.autonomy_mode_of("a", "never-seen").unwrap(), Mode::Hybrid);
        assert!(store.autonomy_mode_set("a", "nowhere", Some(Mode::Exec), &spaces).is_err());
    }
}
