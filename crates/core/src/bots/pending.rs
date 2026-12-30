// SPDX-License-Identifier: AGPL-3.0-only
//! Approvals waiting for the owner, across every folder of an account.
//!
//! A pending approval is a stored `approval` widget with no settling action in the audit
//! journal (the same rule as [`Store::bot_widget_is_settled`]). Read only.

use rusqlite::params;

use crate::error::Result;
use crate::store::Store;

/// One approval widget still waiting for an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingApproval {
    pub space: String,
    pub message_id: i64,
    pub at: i64,
    /// The stored `widget` event, as JSON text.
    pub widget: String,
}

impl Store {
    /// Unsettled approval widgets of the account, newest first, at most `limit`.
    pub fn bot_pending_approvals(&self, account: &str, limit: usize) -> Result<Vec<PendingApproval>> {
        let mut statement = self.conn.prepare(
            "SELECT m.space, m.id, m.created_at, e.value
             FROM bot_messages m, json_each(m.events) e
             WHERE m.account = ?1 AND m.role = 'assistant'
               AND json_extract(e.value, '$.type') = 'widget'
               AND json_extract(e.value, '$.kind') = 'approval'
               AND NOT EXISTS (
                 SELECT 1 FROM bot_audit a
                 WHERE a.account = m.account AND a.space = m.space
                   AND a.kind = 'widget_settled' AND a.subject = json_extract(e.value, '$.id'))
             ORDER BY m.id DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![account, limit as i64], |row| {
            Ok(PendingApproval { space: row.get(0)?, message_id: row.get(1)?, at: row.get(2)?, widget: row.get(3)? })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }
}
