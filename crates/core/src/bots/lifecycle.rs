// SPDX-License-Identifier: AGPL-3.0-only
//! The bot follows its space: retired with it, back when the space is declared again (ADR 0001 §3).
//!
//! Rows are only inserted or updated, never deleted: a retired bot keeps its history. Whether a
//! space is retired is read from the journal, in the same statement that writes the bot, so a
//! caller holding an older projection cannot get it wrong.

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::Result;
use crate::event::EventKind;

/// Latest event that declared or retired the space `?2` of the account `?1`, before `?3`.
const LAST_KIND: &str = "SELECT kind FROM events WHERE account = ?1 AND space = ?2 AND seq < ?3
     AND kind IN ('space_created', 'space_labeled', 'space_retired') ORDER BY seq DESC LIMIT 1";

/// Apply the journal event `seq` to the bot of its space. Runs in the transaction of the append.
pub(crate) fn follow_space(conn: &Connection, account: &str, space: &str, kind: EventKind, seq: i64, now: i64) -> Result<()> {
    match kind {
        EventKind::SpaceRetired => {
            conn.execute(
                "UPDATE bots SET retired_at = ?3, updated_at = ?3 WHERE account = ?1 AND space = ?2 AND retired_at IS NULL",
                params![account, space, now],
            )?;
        }
        // Only undoes the retirement of the space: a bot retired for another reason stays so.
        EventKind::SpaceCreated | EventKind::SpaceLabeled => {
            let previous: Option<String> =
                conn.query_row(LAST_KIND, params![account, space, seq], |row| row.get(0)).optional()?;
            if previous.as_deref() == Some(EventKind::SpaceRetired.as_str()) {
                conn.execute(
                    "UPDATE bots SET retired_at = NULL, updated_at = ?3 WHERE account = ?1 AND space = ?2 AND retired_at IS NOT NULL",
                    params![account, space, now],
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Create the bot of the space if it has none. On a retired space it is born retired.
pub(crate) fn insert_bot(conn: &Connection, account: &str, space: &str, now: i64) -> Result<()> {
    conn.execute(
        &format!(
            "INSERT OR IGNORE INTO bots (account, space, created_at, updated_at, retired_at)
             VALUES (?1, ?2, ?4, ?4, CASE WHEN ({LAST_KIND}) = 'space_retired' THEN ?4 END)"
        ),
        params![account, space, i64::MAX, now],
    )?;
    Ok(())
}

/// Retire the bot of a space the journal says is retired (left live by an earlier version).
pub(crate) fn retire_with_space(conn: &Connection, account: &str, space: &str, now: i64) -> Result<()> {
    conn.execute(
        &format!(
            "UPDATE bots SET retired_at = ?4, updated_at = ?4
             WHERE account = ?1 AND space = ?2 AND retired_at IS NULL AND ({LAST_KIND}) = 'space_retired'"
        ),
        params![account, space, i64::MAX, now],
    )?;
    Ok(())
}
