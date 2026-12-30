// SPDX-License-Identifier: AGPL-3.0-only
//! Roles of the bots (#298): `plan`, `exec` or `hybrid`.
//!
//! - A **plan** bot keeps the todo up to date, orders it and helps the person think. It never
//!   executes: the server gives it read tools only, no shell, no file writes, no registry MCP
//!   server, and the queue never hands it an execution ticket. It takes *plan* tickets: the
//!   plan ticket of a goal and the planning passes.
//! - An **exec** bot takes execution tickets and does the work.
//! - A **hybrid** bot does both.
//!
//! **The role is not inherited.** A child of a planner does not become a planner. The default
//! comes from the place in the tree: a root folder, and any folder that has sub-folders, is
//! `plan` (the planners and managers); a leaf folder is `hybrid`. An explicit role on a folder
//! overrides the default, and the setting shows where the role comes from.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use crate::error::{Error, Result};
use crate::store::Store;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Plan,
    Exec,
    Hybrid,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Plan => "plan",
            Role::Exec => "exec",
            Role::Hybrid => "hybrid",
        }
    }

    pub fn parse(text: &str) -> Option<Role> {
        match text {
            "plan" => Some(Role::Plan),
            "exec" => Some(Role::Exec),
            "hybrid" => Some(Role::Hybrid),
            _ => None,
        }
    }

    /// Whether a bot of this role takes tickets of this kind (`plan` or `exec`). Pure.
    pub fn takes(self, kind: &str) -> bool {
        match (self, kind) {
            (Role::Hybrid, _) => true,
            (Role::Plan, "plan") => true,
            (Role::Exec, "exec") => true,
            _ => false,
        }
    }

    /// Whether the bot may run commands, write files and use writing tools. Only a plan bot may not.
    pub fn may_execute(self) -> bool {
        self != Role::Plan
    }
}

/// The role that applies to a folder and where it comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RoleRow {
    pub space: String,
    pub role: Role,
    /// `explicit`, `default: root folder`, `default: has sub-folders` or `default: leaf folder`.
    pub source: String,
    pub explicit: Option<Role>,
}

/// Computes the roles of every folder from the tree (`space -> parent`) and the explicit
/// settings. Pure.
pub fn compute(spaces: &BTreeMap<String, Option<String>>, explicit: &BTreeMap<String, Role>) -> Vec<RoleRow> {
    let parents: BTreeMap<&str, Option<&str>> = spaces
        .iter()
        .map(|(name, parent)| (name.as_str(), parent.as_deref().filter(|p| *p != name && spaces.contains_key(*p))))
        .collect();
    let with_children: BTreeSet<&str> = parents.values().flatten().copied().collect();
    parents
        .iter()
        .map(|(name, parent)| {
            let set = explicit.get(*name).copied();
            let (role, source) = match set {
                Some(role) => (role, "explicit"),
                None if parent.is_none() => (Role::Plan, "default: root folder"),
                None if with_children.contains(name) => (Role::Plan, "default: has sub-folders"),
                None => (Role::Hybrid, "default: leaf folder"),
            };
            RoleRow { space: name.to_string(), role, source: source.to_string(), explicit: set }
        })
        .collect()
}

impl Store {
    fn autonomy_explicit_roles(&self, account: &str) -> Result<BTreeMap<String, Role>> {
        let mut statement = self.conn().prepare("SELECT space, explicit FROM autonomy_roles WHERE account = ?1 AND explicit IS NOT NULL")?;
        let rows = statement
            .query_map(params![account], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().filter_map(|(space, role)| Role::parse(&role).map(|role| (space, role))).collect())
    }

    /// Recomputes the roles of the account from the tree, keeping the explicit settings, and
    /// forgets the folders that are gone. The queue reads the result.
    pub fn autonomy_roles_refresh(&self, account: &str, spaces: &BTreeMap<String, Option<String>>) -> Result<Vec<RoleRow>> {
        let explicit = self.autonomy_explicit_roles(account)?;
        let rows = compute(spaces, &explicit);
        let keep: BTreeSet<&str> = rows.iter().map(|row| row.space.as_str()).collect();
        let known: Vec<String> = self
            .conn()
            .prepare("SELECT space FROM autonomy_roles WHERE account = ?1")?
            .query_map(params![account], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for space in known.iter().filter(|space| !keep.contains(space.as_str())) {
            self.conn().execute("DELETE FROM autonomy_roles WHERE account = ?1 AND space = ?2", params![account, space])?;
        }
        for row in &rows {
            self.conn().execute(
                "INSERT INTO autonomy_roles (account, space, explicit, effective, source) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(account, space) DO UPDATE SET explicit = excluded.explicit, effective = excluded.effective, source = excluded.source",
                params![account, row.space, row.explicit.map(Role::as_str), row.role.as_str(), row.source],
            )?;
        }
        Ok(rows)
    }

    /// Sets (or with `None` removes) the explicit role of a folder, then recomputes.
    pub fn autonomy_role_set(
        &self,
        account: &str,
        space: &str,
        role: Option<Role>,
        spaces: &BTreeMap<String, Option<String>>,
    ) -> Result<Vec<RoleRow>> {
        if !spaces.contains_key(space) {
            return Err(Error::NotFound("folder".into()));
        }
        self.conn().execute(
            "INSERT INTO autonomy_roles (account, space, explicit, effective, source) VALUES (?1, ?2, ?3, 'hybrid', '')
             ON CONFLICT(account, space) DO UPDATE SET explicit = excluded.explicit",
            params![account, space, role.map(Role::as_str)],
        )?;
        self.autonomy_roles_refresh(account, spaces)
    }

    /// The role that applies to a folder. A folder that was never looked at is `hybrid`.
    pub fn autonomy_role_of(&self, account: &str, space: &str) -> Result<Role> {
        Ok(self
            .conn()
            .query_row("SELECT effective FROM autonomy_roles WHERE account = ?1 AND space = ?2", params![account, space], |row| row.get::<_, String>(0))
            .optional()?
            .and_then(|role| Role::parse(&role))
            .unwrap_or(Role::Hybrid))
    }

    pub fn autonomy_roles(&self, account: &str) -> Result<Vec<RoleRow>> {
        let mut statement = self.conn().prepare("SELECT space, effective, source, explicit FROM autonomy_roles WHERE account = ?1 ORDER BY space")?;
        let rows = statement
            .query_map(params![account], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, Option<String>>(3)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(space, role, source, explicit)| {
                Some(RoleRow { space, role: Role::parse(&role)?, source, explicit: explicit.as_deref().and_then(Role::parse) })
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

    fn role(rows: &[RoleRow], space: &str) -> (Role, String) {
        let row = rows.iter().find(|row| row.space == space).unwrap();
        (row.role, row.source.clone())
    }

    #[test]
    fn the_default_comes_from_the_place_in_the_tree_and_is_not_inherited() {
        let spaces = tree(&[("root", None), ("house", Some("root")), ("garden", Some("house")), ("shed", Some("house")), ("lone", None)]);
        let rows = compute(&spaces, &BTreeMap::new());
        assert_eq!(role(&rows, "root"), (Role::Plan, "default: root folder".into()));
        assert_eq!(role(&rows, "house"), (Role::Plan, "default: has sub-folders".into()));
        // The children of a planner are not planners.
        assert_eq!(role(&rows, "garden"), (Role::Hybrid, "default: leaf folder".into()));
        assert_eq!(role(&rows, "shed").0, Role::Hybrid);
        // A root with nothing below it is still a root: a planner.
        assert_eq!(role(&rows, "lone").0, Role::Plan);
    }

    #[test]
    fn an_explicit_role_overrides_the_default_and_does_not_reach_the_children() {
        let spaces = tree(&[("root", None), ("house", Some("root")), ("garden", Some("house"))]);
        let explicit = BTreeMap::from([("house".to_string(), Role::Exec), ("garden".to_string(), Role::Plan)]);
        let rows = compute(&spaces, &explicit);
        assert_eq!(role(&rows, "house"), (Role::Exec, "explicit".into()));
        assert_eq!(role(&rows, "garden"), (Role::Plan, "explicit".into()));
        assert_eq!(role(&rows, "root").0, Role::Plan);
        assert_eq!(rows.iter().find(|r| r.space == "house").unwrap().explicit, Some(Role::Exec));
    }

    #[test]
    fn a_parent_that_is_unknown_makes_a_root() {
        let spaces = tree(&[("orphan", Some("gone")), ("self", Some("self"))]);
        let rows = compute(&spaces, &BTreeMap::new());
        assert_eq!(role(&rows, "orphan").1, "default: root folder");
        assert_eq!(role(&rows, "self").1, "default: root folder");
    }

    #[test]
    fn roles_take_the_right_tickets() {
        assert!(Role::Plan.takes("plan") && !Role::Plan.takes("exec"));
        assert!(Role::Exec.takes("exec") && !Role::Exec.takes("plan"));
        assert!(Role::Hybrid.takes("plan") && Role::Hybrid.takes("exec"));
        assert!(!Role::Plan.may_execute() && Role::Exec.may_execute() && Role::Hybrid.may_execute());
    }

    #[test]
    fn the_store_keeps_explicit_roles_through_refreshes_and_forgets_removed_folders() {
        let store = Store::in_memory().unwrap();
        let spaces = tree(&[("root", None), ("leaf", Some("root"))]);
        store.autonomy_roles_refresh("a", &spaces).unwrap();
        assert_eq!(store.autonomy_role_of("a", "leaf").unwrap(), Role::Hybrid);
        store.autonomy_role_set("a", "leaf", Some(Role::Plan), &spaces).unwrap();
        assert_eq!(store.autonomy_role_of("a", "leaf").unwrap(), Role::Plan);
        // A new folder below `leaf`: `leaf` has sub-folders now, but its own setting stays.
        let more = tree(&[("root", None), ("leaf", Some("root")), ("deep", Some("leaf"))]);
        store.autonomy_roles_refresh("a", &more).unwrap();
        assert_eq!(store.autonomy_role_of("a", "deep").unwrap(), Role::Hybrid);
        store.autonomy_role_set("a", "leaf", None, &more).unwrap();
        assert_eq!(store.autonomy_roles("a").unwrap().iter().find(|r| r.space == "leaf").unwrap().source, "default: has sub-folders");
        store.autonomy_roles_refresh("a", &spaces).unwrap();
        assert_eq!(store.autonomy_roles("a").unwrap().len(), 2);
        assert_eq!(store.autonomy_role_of("a", "never-seen").unwrap(), Role::Hybrid);
        assert!(store.autonomy_role_set("a", "nowhere", Some(Role::Exec), &spaces).is_err());
    }
}
