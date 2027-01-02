// SPDX-License-Identifier: AGPL-3.0-only
//! Write side of the bot tables, used by the chat.
//!
//! Like the read side, every statement is keyed by the account and the space,
//! so a caller can only change rows of the bot it names. Text and JSON written
//! here is bounded by the caller; the limits below are a second line of defence.

use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

use crate::bots::exchanges::{self, Exchange};
use crate::error::Result;
use crate::store::Store;

/// Largest `events` document of one message, in bytes.
pub const MAX_EVENTS_BYTES: usize = 512 * 1024;
/// Largest message text, in bytes.
pub const MAX_CONTENT_BYTES: usize = 128 * 1024;
/// Largest audit detail, in bytes.
pub const MAX_AUDIT_DETAIL_BYTES: usize = 4 * 1024;

fn clip(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// One run of a bot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunRow {
    pub id: i64,
    pub parent: Option<i64>,
    pub state: String,
    pub provider: String,
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunEnd {
    Succeeded,
    Failed,
    Cancelled,
}

impl RunEnd {
    fn state(self) -> &'static str {
        match self {
            RunEnd::Succeeded => "succeeded",
            RunEnd::Failed => "failed",
            RunEnd::Cancelled => "cancelled",
        }
    }
}

pub(crate) fn add_message_in(
    conn: &Connection,
    account: &str,
    space: &str,
    run_id: Option<i64>,
    role: &str,
    content: &str,
    events: &str,
    now: i64,
) -> Result<i64> {
    let events = if events.len() > MAX_EVENTS_BYTES { "[]" } else { events };
    conn.execute(
        "INSERT INTO bot_messages (account, space, run_id, role, content, events, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![account, space, run_id, role, clip(content, MAX_CONTENT_BYTES), events, now],
    )?;
    Ok(conn.last_insert_rowid())
}

pub(crate) fn run_start_in(
    conn: &Connection,
    account: &str,
    space: &str,
    parent: Option<i64>,
    provider: &str,
    model: Option<&str>,
    now: i64,
) -> Result<i64> {
    conn.execute(
        "INSERT INTO bot_runs (account, space, parent_run_id, state, provider, model, created_at, started_at)
         VALUES (?1, ?2, ?3, 'running', ?4, ?5, ?6, ?6)",
        params![account, space, parent, provider, model, now],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Returns whether the account has this run.
pub(crate) fn run_finish_in(
    conn: &Connection,
    account: &str,
    run: i64,
    end: RunEnd,
    input_tokens: u64,
    output_tokens: u64,
    error: Option<&str>,
    now: i64,
) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE bot_runs SET state = ?1, input_tokens = ?2, output_tokens = ?3, error = ?4,
                finished_at = max(?5, coalesce(started_at, ?5))
         WHERE id = ?6 AND account = ?7",
        params![
            end.state(),
            input_tokens.min(i64::MAX as u64) as i64,
            output_tokens.min(i64::MAX as u64) as i64,
            error.map(|text| clip(text, 500)),
            now,
            run,
            account
        ],
    )?;
    Ok(changed == 1)
}

/// Returns the id of the decision, or `None` when one was already recorded for this widget.
pub(crate) fn widget_settle_in(
    conn: &Connection,
    account: &str,
    space: &str,
    widget: &str,
    detail: &serde_json::Value,
    now: i64,
) -> Result<Option<i64>> {
    let changed = conn.execute(
        "INSERT OR IGNORE INTO bot_audit (account, space, kind, subject, detail, created_at)
         VALUES (?1, ?2, 'widget_settled', ?3, ?4, ?5)",
        params![account, space, clip(widget, 200), clip(&detail.to_string(), MAX_AUDIT_DETAIL_BYTES), now],
    )?;
    Ok((changed == 1).then(|| conn.last_insert_rowid()))
}

impl Store {
    /// One chat write and the events of what it wrote, in one transaction.
    fn chat_write<T>(&self, body: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let tx = Transaction::new_unchecked(self.conn(), TransactionBehavior::Immediate)?;
        let answer = body(&tx)?;
        tx.commit()?;
        Ok(answer)
    }

    /// Make sure a live bot exists for the space. Returns false when the bot
    /// was retired (it is never revived here).
    pub fn bot_ensure(&self, account: &str, space: &str, now: i64) -> Result<bool> {
        crate::bots::lifecycle::insert_bot(&self.conn, account, space, now)?;
        let retired: Option<i64> = self.conn.query_row(
            "SELECT retired_at FROM bots WHERE account = ?1 AND space = ?2",
            params![account, space],
            |row| row.get(0),
        )?;
        Ok(retired.is_none())
    }

    /// Bind a space to a provider: the provider, model and effort of its settings row.
    /// The bot is created when it does not exist; the other settings are kept. Returns
    /// false when the bot of the space was retired.
    pub fn bot_settings_bind(
        &self,
        account: &str,
        space: &str,
        provider: &str,
        model: Option<&str>,
        effort: Option<&str>,
        now: i64,
    ) -> Result<bool> {
        if !self.bot_ensure(account, space, now)? {
            return Ok(false);
        }
        self.conn.execute(
            "INSERT INTO bot_settings (account, space, provider, model, effort, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (account, space) DO UPDATE SET
                provider = excluded.provider, model = excluded.model,
                effort = excluded.effort, updated_at = excluded.updated_at",
            params![account, space, provider, model, effort, now],
        )?;
        Ok(true)
    }

    /// Remove the binding of a space: provider, model and effort become unset, so that the
    /// space follows its nearest bound ancestor again. Returns whether a row existed.
    pub fn bot_settings_unbind(&self, account: &str, space: &str, now: i64) -> Result<bool> {
        let changed = self.conn.execute(
            "UPDATE bot_settings SET provider = NULL, model = NULL, effort = NULL, updated_at = ?3
             WHERE account = ?1 AND space = ?2",
            params![account, space, now],
        )?;
        Ok(changed == 1)
    }

    /// Set the permanent roles worn by a folder (`Some(&[])` wears none, overriding the ancestors;
    /// `None` clears the setting so that the folder inherits). Role names are not checked here:
    /// the resolver reports a role that does not exist. Returns false when the bot was retired.
    pub fn bot_settings_set_roles(&self, account: &str, space: &str, roles: Option<&[String]>, now: i64) -> Result<bool> {
        self.set_json_setting(account, space, "roles", roles, now)
    }

    /// Set the tool ceiling of a role folder (`None` clears it: no ceiling).
    pub fn bot_settings_set_tool_ceiling(&self, account: &str, space: &str, tools: Option<&[String]>, now: i64) -> Result<bool> {
        self.set_json_setting(account, space, "tool_ceiling", tools, now)
    }

    fn set_json_setting(&self, account: &str, space: &str, column: &str, list: Option<&[String]>, now: i64) -> Result<bool> {
        if !self.bot_ensure(account, space, now)? {
            return Ok(false);
        }
        let value = list.map(|items| serde_json::to_string(items)).transpose()?;
        // `column` is one of two constants above, never input.
        let sql = format!(
            "INSERT INTO bot_settings (account, space, {column}, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (account, space) DO UPDATE SET {column} = excluded.{column}, updated_at = excluded.updated_at"
        );
        self.conn.execute(&sql, params![account, space, value, now])?;
        Ok(true)
    }

    /// Append a message and return its id. Oversized text or events are cut
    /// (events that cannot be cut safely are replaced by an empty list).
    #[allow(clippy::too_many_arguments)]
    pub fn bot_add_message(
        &self,
        account: &str,
        space: &str,
        run_id: Option<i64>,
        role: &str,
        content: &str,
        events: &str,
        now: i64,
    ) -> Result<i64> {
        self.chat_write(|conn| {
            let id = add_message_in(conn, account, space, run_id, role, content, events, now)?;
            exchanges::write_through(conn, account, Exchange::Message, id)?;
            Ok(id)
        })
    }

    /// Replace the text and events of a message of the bot.
    pub fn bot_update_message(
        &self,
        account: &str,
        space: &str,
        id: i64,
        content: &str,
        events: &str,
    ) -> Result<()> {
        let events = if events.len() > MAX_EVENTS_BYTES { "[]" } else { events };
        self.chat_write(|conn| {
            let changed = conn.execute(
                "UPDATE bot_messages SET content = ?1, events = ?2
                 WHERE id = ?3 AND account = ?4 AND space = ?5 AND (content IS NOT ?1 OR events IS NOT ?2)",
                params![clip(content, MAX_CONTENT_BYTES), events, id, account, space],
            )?;
            if changed == 1 {
                exchanges::write_through(conn, account, Exchange::Message, id)?;
            }
            Ok(())
        })
    }

    /// Open a run in the `running` state.
    #[allow(clippy::too_many_arguments)]
    pub fn bot_run_start(
        &self,
        account: &str,
        space: &str,
        parent: Option<i64>,
        provider: &str,
        model: Option<&str>,
        now: i64,
    ) -> Result<i64> {
        self.chat_write(|conn| {
            let id = run_start_in(conn, account, space, parent, provider, model, now)?;
            exchanges::write_through(conn, account, Exchange::Run, id)?;
            Ok(id)
        })
    }

    /// Close a run.
    #[allow(clippy::too_many_arguments)]
    pub fn bot_run_finish(
        &self,
        account: &str,
        run: i64,
        end: RunEnd,
        input_tokens: u64,
        output_tokens: u64,
        error: Option<&str>,
        now: i64,
    ) -> Result<()> {
        self.chat_write(|conn| {
            if run_finish_in(conn, account, run, end, input_tokens, output_tokens, error, now)? {
                exchanges::write_through(conn, account, Exchange::Run, run)?;
            }
            Ok(())
        })
    }

    /// State of a run (`queued`, `running`, ...).
    pub fn bot_run_state(&self, account: &str, run: i64) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT state FROM bot_runs WHERE id = ?1 AND account = ?2",
                params![run, account],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Runs that were left `running` by a process that no longer exists are
    /// marked failed. Called once at start-up of the chat.
    pub fn bot_runs_fail_stale(&self, account: &str, now: i64) -> Result<usize> {
        self.chat_write(|conn| {
            let stale: Vec<i64> = conn
                .prepare("SELECT id FROM bot_runs WHERE account = ?1 AND state IN ('queued', 'running') ORDER BY id")?
                .query_map(params![account], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            conn.execute(
                "UPDATE bot_runs SET state = 'failed', error = 'interrupted', finished_at = max(?2, started_at)
                 WHERE account = ?1 AND state IN ('queued', 'running')",
                params![account, now],
            )?;
            for run in &stale {
                exchanges::write_through(conn, account, Exchange::Run, *run)?;
            }
            Ok(stale.len())
        })
    }

    /// Append an audit row. `detail` must be a JSON document; it is bounded.
    #[allow(clippy::too_many_arguments)]
    pub fn bot_audit(
        &self,
        account: &str,
        space: &str,
        run_id: Option<i64>,
        kind: &str,
        subject: &str,
        detail: &serde_json::Value,
        now: i64,
    ) -> Result<i64> {
        let mut text = detail.to_string();
        if text.len() > MAX_AUDIT_DETAIL_BYTES {
            text = serde_json::json!({ "truncated": true }).to_string();
        }
        self.conn.execute(
            "INSERT INTO bot_audit (account, space, run_id, kind, subject, detail, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![account, space, run_id, kind, clip(subject, 200), text, now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Record that a settling action was taken on a widget. Returns false when
    /// one was already recorded (a replay): the unique index decides, so two
    /// concurrent attempts cannot both succeed.
    pub fn bot_widget_settle(
        &self,
        account: &str,
        space: &str,
        widget: &str,
        detail: &serde_json::Value,
        now: i64,
    ) -> Result<bool> {
        self.chat_write(|conn| {
            let Some(id) = widget_settle_in(conn, account, space, widget, detail, now)? else { return Ok(false) };
            exchanges::write_through(conn, account, Exchange::Decision, id)?;
            Ok(true)
        })
    }

    /// Undo [`Store::bot_widget_settle`] when the action failed after the
    /// claim (the widget stays usable).
    pub fn bot_widget_unsettle(&self, account: &str, space: &str, widget: &str) -> Result<()> {
        const SETTLED: &str = "account = ?1 AND space = ?2 AND kind = 'widget_settled' AND subject = ?3";
        self.chat_write(|conn| {
            if exchanges::logged(conn, account)? {
                let id: Option<i64> = conn
                    .query_row(&format!("SELECT id FROM bot_audit WHERE {SETTLED}"), params![account, space, widget], |row| {
                        row.get(0)
                    })
                    .optional()?;
                if let Some(id) = id {
                    if let Some(pending) = exchanges::withdrawal_of(conn, account, id)? {
                        exchanges::append(conn, pending)?;
                    }
                }
            }
            conn.execute(&format!("DELETE FROM bot_audit WHERE {SETTLED}"), params![account, space, widget])?;
            Ok(())
        })
    }

    /// Whether a settling action was already taken on the widget.
    pub fn bot_widget_is_settled(&self, account: &str, space: &str, widget: &str) -> Result<bool> {
        let found: i64 = self.conn.query_row(
            "SELECT count(*) FROM bot_audit WHERE account = ?1 AND space = ?2 AND kind = 'widget_settled' AND subject = ?3",
            params![account, space, widget],
            |row| row.get(0),
        )?;
        Ok(found > 0)
    }

    /// The stored `widget` event with this id in the conversation of the bot,
    /// as JSON text. A widget of another space or account is never found.
    pub fn bot_widget(&self, account: &str, space: &str, widget: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT e.value FROM bot_messages m, json_each(m.events) e
                 WHERE m.account = ?1 AND m.space = ?2
                   AND json_extract(e.value, '$.type') = 'widget' AND json_extract(e.value, '$.id') = ?3
                 ORDER BY m.id DESC LIMIT 1",
                params![account, space, widget],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Audit rows of a bot, newest first: `(kind, subject, detail)`.
    pub fn bot_audit_rows(&self, account: &str, space: &str, limit: usize) -> Result<Vec<(String, String, String)>> {
        let mut statement = self.conn.prepare(
            "SELECT kind, subject, detail FROM bot_audit WHERE account = ?1 AND space = ?2 ORDER BY id DESC LIMIT ?3",
        )?;
        let rows = statement.query_map(params![account, space, limit as i64], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// The state of the latest run of each bot of an account, by space (a bot that never ran is absent).
    pub fn bot_last_run_states(&self, account: &str) -> Result<std::collections::BTreeMap<String, String>> {
        let mut statement = self.conn.prepare(
            "SELECT space, state FROM bot_runs AS run
             WHERE account = ?1 AND id = (SELECT max(id) FROM bot_runs WHERE account = run.account AND space = run.space)",
        )?;
        let rows = statement.query_map(params![account], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
        rows.collect::<std::result::Result<_, _>>().map_err(Into::into)
    }

    /// Runs of a bot, oldest first.
    pub fn bot_runs_of(&self, account: &str, space: &str) -> Result<Vec<RunRow>> {
        let mut statement = self.conn.prepare(
            "SELECT id, parent_run_id, state, provider FROM bot_runs WHERE account = ?1 AND space = ?2 ORDER BY id",
        )?;
        let rows = statement.query_map(params![account, space], |row| {
            Ok(RunRow { id: row.get(0)?, parent: row.get(1)?, state: row.get(2)?, provider: row.get(3)? })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }
}

/// The binding of a bot to a harness, a model and an effort (#264). `None`
/// means "not set on this bot": the value is inherited from the parent space.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Binding {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

impl Store {
    /// Replace the provider, model and effort of a bot, keeping its token limits.
    /// The bot is created when it does not exist yet. Returns false when it was
    /// retired. A binding with every field empty removes the override.
    pub fn bot_binding_set(&self, account: &str, space: &str, binding: &Binding, now: i64) -> Result<bool> {
        if !self.bot_ensure(account, space, now)? {
            return Ok(false);
        }
        self.conn.execute(
            "INSERT INTO bot_settings (account, space, provider, model, effort, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (account, space) DO UPDATE SET
                 provider = excluded.provider, model = excluded.model,
                 effort = excluded.effort, updated_at = excluded.updated_at",
            params![account, space, binding.provider, binding.model, binding.effort, now],
        )?;
        Ok(true)
    }
}
