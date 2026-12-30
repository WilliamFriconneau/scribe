// SPDX-License-Identifier: AGPL-3.0-only
//! Read side of the bot tables, used by the read-only HTTP API.
//!
//! Every query is keyed by the account and, where it concerns one bot, by the
//! space: a caller can only reach rows of the account it names. Nothing here
//! writes.

use std::collections::BTreeMap;

use rusqlite::{params, OptionalExtension};

use crate::error::Result;
use crate::store::Store;

/// One bot, as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotRow {
    pub space: String,
    pub instructions: String,
    pub inherits: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub retired_at: Option<i64>,
}

/// Settings of one bot. A `None` field means "not set on this bot".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsRow {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Explicit mode (`plan`, `exec`, `hybrid`); `None` means the default of the place in the tree.
    pub mode: Option<String>,
    /// JSON array of permanent role names worn by the folder; `None` follows the ancestors.
    pub roles: Option<Vec<String>>,
    /// Tool ceiling of a role folder.
    pub tool_ceiling: Option<Vec<String>>,
    pub context_tokens: Option<i64>,
    pub budget_tokens: Option<i64>,
    pub updated_at: i64,
}

/// One message of a bot conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageRow {
    pub id: i64,
    pub role: String,
    pub content: String,
    /// JSON array, validated by the table.
    pub events: String,
    pub created_at: i64,
}

impl Store {
    /// The bots of an account by space, retired ones included.
    pub fn bots_of(&self, account: &str) -> Result<BTreeMap<String, BotRow>> {
        let mut statement = self.conn.prepare(
            "SELECT space, instructions, inherits, created_at, updated_at, retired_at
             FROM bots WHERE account = ?1",
        )?;
        let rows = statement.query_map(params![account], |row| {
            Ok(BotRow {
                space: row.get(0)?,
                instructions: row.get(1)?,
                inherits: row.get::<_, i64>(2)? != 0,
                created_at: row.get(3)?,
                updated_at: row.get(4)?,
                retired_at: row.get(5)?,
            })
        })?;
        let mut found = BTreeMap::new();
        for row in rows {
            let row = row?;
            found.insert(row.space.clone(), row);
        }
        Ok(found)
    }

    /// The settings of every bot of an account, by space. The explicit mode is a view of
    /// `autonomy_modes` (what the engine enforces); the `bot_settings.mode` column is not read.
    pub fn bot_settings_of(&self, account: &str) -> Result<BTreeMap<String, SettingsRow>> {
        let mut statement = self.conn.prepare(
            "SELECT space, provider, model, effort, context_tokens, budget_tokens, updated_at,
                    (SELECT am.explicit FROM autonomy_modes am WHERE am.account = bot_settings.account AND am.space = bot_settings.space),
                    roles, tool_ceiling
             FROM bot_settings WHERE account = ?1",
        )?;
        let rows = statement.query_map(params![account], |row| {
            Ok((
                row.get::<_, String>(0)?,
                SettingsRow {
                    provider: row.get(1)?,
                    model: row.get(2)?,
                    effort: row.get(3)?,
                    context_tokens: row.get(4)?,
                    budget_tokens: row.get(5)?,
                    updated_at: row.get(6)?,
                    mode: row.get(7)?,
                    roles: json_list(row.get(8)?),
                    tool_ceiling: json_list(row.get(9)?),
                },
            ))
        })?;
        let mut found = BTreeMap::new();
        for row in rows {
            let (space, settings) = row?;
            found.insert(space, settings);
        }
        Ok(found)
    }

    /// One bot of an account.
    pub fn bot(&self, account: &str, space: &str) -> Result<Option<BotRow>> {
        Ok(self
            .conn
            .query_row(
                "SELECT space, instructions, inherits, created_at, updated_at, retired_at
                 FROM bots WHERE account = ?1 AND space = ?2",
                params![account, space],
                |row| {
                    Ok(BotRow {
                        space: row.get(0)?,
                        instructions: row.get(1)?,
                        inherits: row.get::<_, i64>(2)? != 0,
                        created_at: row.get(3)?,
                        updated_at: row.get(4)?,
                        retired_at: row.get(5)?,
                    })
                },
            )
            .optional()?)
    }

    /// Up to `limit` messages of a bot, newest first, older than `before` when given.
    pub fn bot_messages_before(
        &self,
        account: &str,
        space: &str,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<MessageRow>> {
        let mut statement = self.conn.prepare(
            "SELECT id, role, content, events, created_at FROM bot_messages
             WHERE account = ?1 AND space = ?2 AND id < ?3
             ORDER BY id DESC LIMIT ?4",
        )?;
        let rows = statement.query_map(
            params![account, space, before.unwrap_or(i64::MAX), limit as i64],
            |row| {
                Ok(MessageRow {
                    id: row.get(0)?,
                    role: row.get(1)?,
                    content: row.get(2)?,
                    events: row.get(3)?,
                    created_at: row.get(4)?,
                })
            },
        )?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }
}

/// A JSON array of strings stored in a settings column; anything else reads as unset.
fn json_list(raw: Option<String>) -> Option<Vec<String>> {
    serde_json::from_str::<Vec<String>>(&raw?).ok()
}
