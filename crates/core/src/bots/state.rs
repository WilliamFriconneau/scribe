// SPDX-License-Identifier: AGPL-3.0-only
//! Per-bot activity for the folder tree (#337): the latest run, its task, the last activity
//! time, the approvals waiting for the owner and the tickets waiting on someone else.
//!
//! Read only. Every query is scoped to the account.

use std::collections::BTreeMap;

use rusqlite::params;

use crate::error::Result;
use crate::store::Store;

/// Latest run of one bot, with the task title of a root turn when it can be found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunActivity {
    pub state: String,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub task_title: Option<String>,
}

/// An unfinished ticket of the account that waits for someone else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitingTicket {
    pub space: String,
    pub title: String,
    pub card_state: String,
    pub hold: Option<String>,
    pub question: Option<String>,
    pub blocked_reason: Option<String>,
    pub waited_titles: Vec<String>,
    pub updated_at: i64,
}

/// Everything the tree needs to tell the state of the bots of one account.
#[derive(Clone, Debug, Default)]
pub struct BotActivity {
    pub runs: BTreeMap<String, RunActivity>,
    pub last_activity: BTreeMap<String, i64>,
    pub waiting_tickets: Vec<WaitingTicket>,
}

impl Store {
    /// Latest runs, last activity and waiting tickets of the account.
    pub fn bot_activity(&self, account: &str) -> Result<BotActivity> {
        let mut runs = BTreeMap::new();
        {
            let mut statement = self.conn.prepare(
                "SELECT r.space, r.state, COALESCE(r.started_at, r.created_at), r.finished_at,
                        CASE WHEN r.parent_run_id IS NULL THEN (
                            SELECT substr(m.content, 1, 400) FROM bot_messages m
                            WHERE m.account = r.account AND m.space = r.space AND m.role = 'user'
                              AND m.created_at <= COALESCE(r.started_at, r.created_at)
                            ORDER BY m.id DESC LIMIT 1
                        ) END
                 FROM bot_runs r
                 WHERE r.account = ?1 AND r.id = (
                    SELECT max(id) FROM bot_runs x WHERE x.account = r.account AND x.space = r.space
                 )",
            )?;
            let rows = statement.query_map(params![account], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    RunActivity {
                        state: row.get(1)?,
                        started_at: row.get(2)?,
                        finished_at: row.get(3)?,
                        task_title: row.get(4)?,
                    },
                ))
            })?;
            for row in rows {
                let (space, run) = row?;
                runs.insert(space, run);
            }
        }
        let mut last_activity = BTreeMap::new();
        {
            let mut statement = self.conn.prepare(
                "SELECT space, max(at) FROM (
                    SELECT space, created_at AS at FROM bot_messages WHERE account = ?1
                    UNION ALL
                    SELECT space, COALESCE(finished_at, started_at, created_at) FROM bot_runs WHERE account = ?1
                    UNION ALL
                    SELECT space, created_at AS at FROM bot_audit WHERE account = ?1
                 ) GROUP BY space",
            )?;
            let rows = statement.query_map(params![account], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))?;
            for row in rows {
                let (space, at) = row?;
                last_activity.insert(space, at);
            }
        }
        let mut waiting_tickets = Vec::new();
        {
            let mut statement = self.conn.prepare(
                "SELECT c.space, c.title, c.state, m.hold, m.question, c.blocked_reason, c.updated_at,
                        COALESCE((
                            SELECT group_concat(o.title, char(10))
                            FROM json_each(COALESCE(m.waits_on, '[]')) j
                            JOIN cards o ON o.id = j.value AND o.account = c.account AND o.retired_reason IS NULL
                        ), '')
                 FROM cards c
                 LEFT JOIN ticket_meta m ON m.card_id = c.id AND m.account = c.account
                 WHERE c.account = ?1 AND c.retired_reason IS NULL AND c.state <> 'fait'
                   AND (c.state = 'a_controler' OR m.hold IN ('waiting', 'needs_you') OR c.blocked_reason IS NOT NULL)
                 ORDER BY c.updated_at DESC, c.id DESC",
            )?;
            let rows = statement.query_map(params![account], |row| {
                let waited: String = row.get(7)?;
                Ok(WaitingTicket {
                    space: row.get(0)?,
                    title: row.get(1)?,
                    card_state: row.get(2)?,
                    hold: row.get(3)?,
                    question: row.get(4)?,
                    blocked_reason: row.get(5)?,
                    updated_at: row.get(6)?,
                    waited_titles: waited.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_string).collect(),
                })
            })?;
            for row in rows {
                waiting_tickets.push(row?);
            }
        }
        Ok(BotActivity { runs, last_activity, waiting_tickets })
    }
}
