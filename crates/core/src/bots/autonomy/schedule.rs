// SPDX-License-Identifier: AGPL-3.0-only
//! Persisted triggers: interval, cron and event.
//!
//! A trigger is a row with its next fire time. The loop reads the rows that are due, so a
//! restart loses nothing: whatever came due while the process was down is found due when it
//! comes back, and the trigger's missed-run policy says what to do about it.
//!
//! - **interval**: every N seconds (`300`, `5m`, `2h`).
//! - **cron**: five fields (minute hour day-of-month month day-of-week), evaluated in UTC.
//! - **event**: fires when an event of its kind came in since the last look: `ticket_created`,
//!   `ticket_changed` (a person or the system moved a ticket; the bots' own moves are not
//!   counted, the `run_finished` event covers them), `run_finished`, `note_changed`, or
//!   `webhook:<name>` for a call to the webhook route.
//!
//! Missed runs: `run_once` fires once however many occurrences were missed; `skip` fires only
//! when the trigger is at most [`GRACE_SECS`] late and otherwise just moves to the next one.
//!
//! An action is `pass` (run one pass of the queue, optionally for one folder) or `ticket`
//! (create a ticket from the payload, like a routine that has work to do on a schedule).

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::store::Store;
use crate::tickets::{Actor, TicketState};

/// How late a `skip` trigger may still fire, in seconds.
pub const GRACE_SECS: i64 = 120;
/// Occurrences counted when work out how many were missed.
const COUNT_LIMIT: u32 = 10_000;
const SAFETY_NET_SECS: i64 = 300;

// ---- cron ----------------------------------------------------------------------------

/// A parsed five-field cron expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cron {
    minutes: u64,
    hours: u32,
    days: u32,
    months: u16,
    weekdays: u8,
    days_any: bool,
    weekdays_any: bool,
}

fn field(text: &str, low: u32, high: u32, name: &str) -> std::result::Result<(u64, bool), String> {
    let mut bits = 0u64;
    let mut any = false;
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (range, step.parse::<u32>().map_err(|_| format!("bad step in {name}"))?),
            None => (part, 1),
        };
        if step == 0 {
            return Err(format!("step 0 in {name}"));
        }
        let (start, end) = if range == "*" {
            if step == 1 && text == "*" {
                any = true;
            }
            (low, high)
        } else if let Some((a, b)) = range.split_once('-') {
            (
                a.parse::<u32>().map_err(|_| format!("bad value in {name}"))?,
                b.parse::<u32>().map_err(|_| format!("bad value in {name}"))?,
            )
        } else {
            let value = range.parse::<u32>().map_err(|_| format!("bad value in {name}"))?;
            (value, if part.contains('/') { high } else { value })
        };
        if start < low || end > high || start > end {
            return Err(format!("{name} out of range {low}-{high}"));
        }
        let mut value = start;
        while value <= end {
            bits |= 1 << value;
            value += step;
        }
    }
    Ok((bits, any))
}

impl Cron {
    pub fn parse(text: &str) -> std::result::Result<Cron, String> {
        let parts: Vec<&str> = text.split_whitespace().collect();
        if parts.len() != 5 {
            return Err("a cron expression has five fields".into());
        }
        let (minutes, _) = field(parts[0], 0, 59, "minute")?;
        let (hours, _) = field(parts[1], 0, 23, "hour")?;
        let (days, days_any) = field(parts[2], 1, 31, "day of month")?;
        let (months, _) = field(parts[3], 1, 12, "month")?;
        // Sunday is 0 or 7.
        let (mut weekdays, weekdays_any) = field(parts[4], 0, 7, "day of week")?;
        if weekdays & (1 << 7) != 0 {
            weekdays |= 1;
        }
        Ok(Cron {
            minutes,
            hours: hours as u32,
            days: days as u32,
            months: months as u16,
            weekdays: (weekdays & 0x7f) as u8,
            days_any,
            weekdays_any,
        })
    }

    fn day_matches(&self, month: u32, day: u32, weekday: u32) -> bool {
        if self.months & (1 << month) == 0 {
            return false;
        }
        let by_day = self.days & (1 << day) != 0;
        let by_weekday = self.weekdays & (1 << weekday) != 0;
        match (self.days_any, self.weekdays_any) {
            (true, true) => true,
            (true, false) => by_weekday,
            (false, true) => by_day,
            (false, false) => by_day || by_weekday,
        }
    }

    /// The first matching minute strictly after `after` (seconds, UTC), within about five years.
    pub fn next_after(&self, after: i64) -> Option<i64> {
        let first_minute = (after.div_euclid(60) + 1) * 60;
        let first_day = first_minute.div_euclid(86_400);
        for offset in 0..(366 * 5) {
            let day = first_day + offset;
            let (_, month, dom) = civil(day);
            let weekday = (day + 4).rem_euclid(7) as u32;
            if !self.day_matches(month, dom, weekday) {
                continue;
            }
            let day_start = day * 86_400;
            for hour in 0..24u32 {
                if self.hours & (1 << hour) == 0 {
                    continue;
                }
                for minute in 0..60u32 {
                    if self.minutes & (1 << minute) == 0 {
                        continue;
                    }
                    let at = day_start + hour as i64 * 3600 + minute as i64 * 60;
                    if at >= first_minute {
                        return Some(at);
                    }
                }
            }
        }
        None
    }
}

/// Civil date `(year, month, day)` of a day number since 1970-01-01.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Seconds of an interval spec: `300`, `90s`, `5m`, `2h`, `1d`.
pub fn parse_interval(text: &str) -> std::result::Result<i64, String> {
    let text = text.trim();
    let (digits, unit) = match text.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((at, _)) => text.split_at(at),
        None => (text, "s"),
    };
    let number: i64 = digits.parse().map_err(|_| "an interval is a number with an optional s, m, h or d".to_string())?;
    let factor = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        _ => return Err("an interval unit is s, m, h or d".into()),
    };
    let seconds = number.checked_mul(factor).ok_or("the interval is too long")?;
    if !(10..=30 * 86_400).contains(&seconds) {
        return Err("an interval is between 10 seconds and 30 days".into());
    }
    Ok(seconds)
}

/// What to do with a trigger that is due. Pure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    /// Fire now.
    pub fire: bool,
    /// Occurrences that were missed (not counting the one that fires).
    pub missed: u32,
    /// The next fire time to store, `None` when the trigger has no more occurrences.
    pub next: Option<i64>,
}

/// Decides for a trigger whose stored next fire time is `due_at`, at time `now`.
pub fn decide(kind: &str, spec: &str, due_at: i64, now: i64, run_once: bool) -> std::result::Result<Decision, String> {
    if now < due_at {
        return Ok(Decision { fire: false, missed: 0, next: Some(due_at) });
    }
    let (count, next) = match kind {
        "interval" => {
            let step = parse_interval(spec)?;
            let count = ((now - due_at) / step + 1).min(COUNT_LIMIT as i64) as u32;
            (count, Some(due_at + (((now - due_at) / step) + 1) * step))
        }
        "cron" => {
            let cron = Cron::parse(spec)?;
            let mut count = 0u32;
            let mut at = due_at;
            let mut next = None;
            while count < COUNT_LIMIT {
                count += 1;
                match cron.next_after(at) {
                    Some(following) if following <= now => at = following,
                    other => {
                        next = other;
                        break;
                    }
                }
            }
            (count, next)
        }
        _ => return Err("only interval and cron triggers have times".into()),
    };
    let late = now - due_at;
    let fire = run_once || late <= GRACE_SECS;
    let missed = if fire { count - 1 } else { count };
    Ok(Decision { fire, missed: if run_once { count - 1 } else { missed }, next })
}

// ---- storage ---------------------------------------------------------------------------

/// A trigger to add.
#[derive(Clone, Debug)]
pub struct NewTrigger<'a> {
    pub name: &'a str,
    pub kind: &'a str,
    pub spec: &'a str,
    pub action: &'a str,
    pub space: Option<&'a str>,
    pub payload: Value,
    pub run_once_when_missed: bool,
}

/// A trigger that fired.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fired {
    pub id: i64,
    pub name: String,
    pub action: String,
    pub space: Option<String>,
    pub payload: Value,
    /// `interval`, `cron` or the event kind.
    pub reason: String,
    pub missed: u32,
}

/// The task of a planning pass: a planner orders and clarifies, it never does the work.
pub fn planning_body(space: &str) -> String {
    format!(
        "Planning pass for folder {space}. You are a planner: you do not do the work, run commands or write files.\n\
         1. Read the open tickets of your folder and of the folders below it (ticket_list).\n\
         2. Order them by priority, dependencies, age and budget. Express a dependency by moving the ticket that has to wait to `waiting` on the one it needs; say the order you suggest in a comment.\n\
         3. Split a ticket that is too large into smaller child tickets (ticket_create with the parent set) that one bot can finish.\n\
         4. Flag a ticket that has not moved for a month, and a duplicate, with a comment; close a duplicate only if it is identical, as `done` with the result `duplicate of <id>`.\n\
         5. Finish with one comment on this ticket that proposes the next three actions, then move it to `done`."
    )
}

/// Events that triggers can listen to, besides `webhook:<name>`.
pub const EVENT_KINDS: [&str; 5] = ["ticket_created", "ticket_changed", "run_finished", "note_changed", "wake"];

fn event_known(spec: &str) -> bool {
    EVENT_KINDS.contains(&spec) || spec.strip_prefix("webhook:").is_some_and(|name| !name.is_empty() && name.len() <= 60)
}

impl Store {
    /// Adds a trigger. The name is unique per account.
    pub fn autonomy_trigger_add(&self, account: &str, new: &NewTrigger<'_>, now: i64) -> Result<i64> {
        let invalid = |message: &str| Error::Invalid(message.to_string());
        let next = match new.kind {
            "interval" => Some(now + parse_interval(new.spec).map_err(|m| invalid(&m))?),
            "cron" => Some(Cron::parse(new.spec).map_err(|m| invalid(&m))?.next_after(now).ok_or_else(|| invalid("the expression never fires"))?),
            "event" => {
                if !event_known(new.spec) {
                    return Err(invalid("unknown event"));
                }
                None
            }
            _ => return Err(invalid("a trigger is interval, cron or event")),
        };
        if new.action == "ticket" {
            let ok = new.space.is_some()
                && new.payload.get("title").and_then(Value::as_str).is_some_and(|t| !t.trim().is_empty());
            if !ok {
                return Err(invalid("a ticket trigger needs a folder and a title"));
            }
        }
        self.conn().execute(
            "INSERT INTO autonomy_triggers (account, name, kind, spec, action, space, payload, missed, next_fire_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                account,
                new.name,
                new.kind,
                new.spec,
                new.action,
                new.space,
                new.payload.to_string(),
                if new.run_once_when_missed { "run_once" } else { "skip" },
                next,
                now
            ],
        )?;
        Ok(self.conn().last_insert_rowid())
    }

    /// Removes a trigger by name.
    pub fn autonomy_trigger_remove(&self, account: &str, name: &str) -> Result<bool> {
        Ok(self.conn().execute("DELETE FROM autonomy_triggers WHERE account = ?1 AND name = ?2", params![account, name])? == 1)
    }

    /// The default triggers: a safety-net interval and the ticket and run events. Safe to repeat.
    pub fn autonomy_ensure_defaults(&self, account: &str, now: i64) -> Result<()> {
        let exists: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM autonomy_triggers WHERE account = ?1 AND name = 'safety-net'",
            params![account],
            |row| row.get(0),
        )?;
        if exists > 0 {
            return Ok(());
        }
        let secs = SAFETY_NET_SECS.to_string();
        for (name, kind, spec) in [
            ("safety-net", "interval", secs.as_str()),
            ("ticket-created", "event", "ticket_created"),
            ("ticket-changed", "event", "ticket_changed"),
            ("run-finished", "event", "run_finished"),
            ("wake-requested", "event", "wake"),
        ] {
            self.autonomy_trigger_add(
                account,
                &NewTrigger { name, kind, spec, action: "pass", space: None, payload: json!({}), run_once_when_missed: true },
                now,
            )?;
        }
        // Planning passes for the plan bots: every morning, and when tickets were created.
        for (name, kind, spec) in [("planning-daily", "cron", "0 6 * * *"), ("planning-on-new-tickets", "event", "ticket_created")] {
            self.autonomy_trigger_add(
                account,
                &NewTrigger { name, kind, spec, action: "planning", space: None, payload: json!({}), run_once_when_missed: false },
                now,
            )?;
        }
        Ok(())
    }

    /// Lists the triggers: `(name, kind, spec, action, enabled, next_fire_at, last_fire_at, fires)`.
    #[allow(clippy::type_complexity)]
    pub fn autonomy_triggers(&self, account: &str) -> Result<Vec<(String, String, String, String, bool, Option<i64>, Option<i64>, i64)>> {
        let mut statement = self.conn().prepare(
            "SELECT name, kind, spec, action, enabled, next_fire_at, last_fire_at, fires
             FROM autonomy_triggers WHERE account = ?1 ORDER BY id",
        )?;
        let rows = statement
            .query_map(params![account], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get::<_, i64>(4)? == 1, row.get(5)?, row.get(6)?, row.get(7)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Records an event for the event triggers (a run that finished, a webhook).
    pub fn autonomy_emit(&self, account: &str, kind: &str, subject: &str, payload: &Value, now: i64) -> Result<()> {
        self.conn().execute(
            "INSERT INTO autonomy_events (account, kind, subject, payload, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![account, kind, subject.chars().take(120).collect::<String>(), payload.to_string(), now],
        )?;
        Ok(())
    }

    /// Reads what changed since the last look in the card journal and the event journal and
    /// turns it into events. The first look only sets the cursors.
    pub fn autonomy_poll_sources(&self, account: &str, now: i64) -> Result<usize> {
        let control = self.autonomy_control(account)?;
        let max_history: i64 = self.conn().query_row(
            "SELECT COALESCE(MAX(id), 0) FROM card_history WHERE account = ?1",
            params![account],
            |row| row.get(0),
        )?;
        let max_journal: i64 = self.conn().query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM events WHERE account = ?1",
            params![account],
            |row| row.get(0),
        )?;
        if control.last_tick_at.is_none() {
            self.autonomy_set_cursors(account, max_history, max_journal, now)?;
            return Ok(0);
        }
        let mut emitted = 0;
        {
            let mut statement = self.conn().prepare(
                "SELECT card_id, action, actor FROM card_history WHERE account = ?1 AND id > ?2 ORDER BY id LIMIT 2000",
            )?;
            let rows = statement
                .query_map(params![account, control.history_cursor], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut created = std::collections::BTreeSet::new();
            let mut changed = std::collections::BTreeSet::new();
            for (card, action, actor) in rows {
                if action == "created" {
                    created.insert(card);
                } else if !actor.starts_with("bot:") && actor != "system" {
                    changed.insert(card);
                }
            }
            for card in &created {
                self.autonomy_emit(account, "ticket_created", card, &json!({}), now)?;
                emitted += 1;
            }
            for card in changed.difference(&created) {
                self.autonomy_emit(account, "ticket_changed", card, &json!({}), now)?;
                emitted += 1;
            }
        }
        let notes: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM events WHERE account = ?1 AND seq > ?2 AND kind LIKE 'note\\_%' ESCAPE '\\'",
            params![account, control.journal_cursor],
            |row| row.get(0),
        )?;
        if notes > 0 {
            self.autonomy_emit(account, "note_changed", "", &json!({ "count": notes }), now)?;
            emitted += 1;
        }
        self.autonomy_set_cursors(account, max_history, max_journal, now)?;
        Ok(emitted)
    }

    /// The triggers that fire now: due interval and cron triggers (moved to their next time, with
    /// the missed-run policy applied) and event triggers with an event waiting. Events are then
    /// marked consumed, so a restart does not fire them twice.
    pub fn autonomy_triggers_due(&self, account: &str, now: i64) -> Result<Vec<Fired>> {
        type Row = (i64, String, String, String, String, Option<String>, String, String, Option<i64>);
        let rows: Vec<Row> = self
            .conn()
            .prepare(
                "SELECT id, name, kind, spec, action, space, payload, missed, next_fire_at
                 FROM autonomy_triggers WHERE account = ?1 AND enabled = 1 ORDER BY id",
            )?
            .query_map(params![account], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?, row.get(8)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let events: Vec<(i64, String, String)> = self
            .conn()
            .prepare("SELECT id, kind, subject FROM autonomy_events WHERE account = ?1 AND consumed_at IS NULL ORDER BY id LIMIT 5000")?
            .query_map(params![account], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut fired = Vec::new();
        for (id, name, kind, spec, action, space, payload, missed_policy, next) in rows {
            let payload: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
            let make = |reason: &str, missed: u32| Fired {
                id,
                name: name.clone(),
                action: action.clone(),
                space: space.clone(),
                payload: payload.clone(),
                reason: reason.to_string(),
                missed,
            };
            if kind == "event" {
                if events.iter().any(|(_, event, _)| *event == spec) {
                    fired.push(make(&spec, 0));
                    self.conn().execute(
                        "UPDATE autonomy_triggers SET last_fire_at = ?2, fires = fires + 1 WHERE id = ?1",
                        params![id, now],
                    )?;
                }
                continue;
            }
            let Some(due_at) = next else { continue };
            let decision = match decide(&kind, &spec, due_at, now, missed_policy == "run_once") {
                Ok(decision) => decision,
                Err(error) => {
                    self.autonomy_journal(account, now, "trigger", &name, &format!("Trigger disabled: {error}."))?;
                    self.conn().execute("UPDATE autonomy_triggers SET enabled = 0 WHERE id = ?1", params![id])?;
                    continue;
                }
            };
            if decision.next == Some(due_at) {
                continue;
            }
            self.conn().execute(
                "UPDATE autonomy_triggers SET next_fire_at = ?2 WHERE id = ?1",
                params![id, decision.next],
            )?;
            if decision.fire {
                self.conn().execute(
                    "UPDATE autonomy_triggers SET last_fire_at = ?2, fires = fires + 1 WHERE id = ?1",
                    params![id, now],
                )?;
                if decision.missed > 0 {
                    self.autonomy_journal(
                        account,
                        now,
                        "catch_up",
                        &name,
                        &format!("Caught up {} missed run(s) of the trigger with one run.", decision.missed),
                    )?;
                }
                fired.push(make(&kind, decision.missed));
            } else {
                self.autonomy_journal(
                    account,
                    now,
                    "skipped",
                    &name,
                    &format!("Skipped {} missed run(s): the trigger was {} s late.", decision.missed, now - due_at),
                )?;
            }
        }
        if let Some((last, _, _)) = events.last() {
            self.conn().execute(
                "UPDATE autonomy_events SET consumed_at = ?2 WHERE account = ?1 AND consumed_at IS NULL AND id <= ?3",
                params![account, now, last],
            )?;
        }
        self.conn().execute(
            "DELETE FROM autonomy_events WHERE account = ?1 AND consumed_at IS NOT NULL AND consumed_at < ?2",
            params![account, now - 86_400],
        )?;
        Ok(fired)
    }

    /// Creates the ticket of a `ticket` trigger, unless the one it made last time is still open.
    pub fn autonomy_fire_ticket(&self, account: &str, fired: &Fired, now: i64) -> Result<Option<String>> {
        let Some(space) = fired.space.as_deref() else { return Ok(None) };
        let scope = vec![space.to_string()];
        let last: Option<String> = self
            .conn()
            .query_row("SELECT last_card_id FROM autonomy_triggers WHERE id = ?1", params![fired.id], |row| row.get(0))
            .optional()?
            .flatten();
        if let Some(last) = last {
            if let Ok(detail) = self.ticket_get(account, &scope, &last, now) {
                if detail.ticket.state != TicketState::Done {
                    return Ok(None);
                }
            }
        }
        let title = fired.payload.get("title").and_then(Value::as_str).unwrap_or("");
        let body = fired.payload.get("body").and_then(Value::as_str).unwrap_or("");
        let ticket = self
            .ticket_create(account, &scope, space, title, body, None, &Actor::Bot(space.to_string()), now)
            .map_err(|error| Error::Invalid(format!("the trigger could not create its ticket: {error:?}")))?;
        self.conn().execute("UPDATE autonomy_triggers SET last_card_id = ?2 WHERE id = ?1", params![fired.id, ticket.id])?;
        Ok(Some(ticket.id))
    }

    /// Creates the planning-pass ticket of each folder in `folders` (the folders of plan bots,
    /// chosen by the caller from the roles), unless one is still open or the last one is less than
    /// `min_gap` seconds old. Returns the tickets created.
    pub fn autonomy_fire_planning(&self, account: &str, folders: &[String], min_gap: i64, now: i64) -> Result<Vec<String>> {
        let mut made = Vec::new();
        for space in folders {
            let recent: i64 = self.conn().query_row(
                "SELECT COUNT(*) FROM cards c JOIN autonomy_tickets t ON t.card_id = c.id
                 WHERE c.account = ?1 AND c.space = ?2 AND t.kind = 'plan' AND c.title LIKE 'Planning pass%'
                   AND (c.state <> 'fait' OR c.created_at > ?3)",
                params![account, space, now - min_gap],
                |row| row.get(0),
            )?;
            if recent > 0 {
                continue;
            }
            let open: i64 = self.conn().query_row(
                "SELECT COUNT(*) FROM cards WHERE account = ?1 AND space = ?2 AND retired_reason IS NULL AND state <> 'fait'",
                params![account, space],
                |row| row.get(0),
            )?;
            if open == 0 {
                continue;
            }
            let ticket = self
                .ticket_create(account, &[space.clone()], space, "Planning pass", &planning_body(space), None, &Actor::Bot(space.clone()), now)
                .map_err(|error| Error::Invalid(format!("the planning pass could not be created: {error:?}")))?;
            self.autonomy_ticket_set(account, &ticket.id, &super::queue::TicketFlags { kind: Some("plan".into()), ..Default::default() }, now)?;
            self.autonomy_journal(account, now, "planning", &ticket.id, &format!("Planning pass created in {space}."))?;
            made.push(ticket.id);
        }
        Ok(made)
    }

    /// The next things that will wake the engine, soonest first.
    pub fn autonomy_next_wakeups(&self, account: &str, now: i64, limit: usize) -> Result<Vec<Value>> {
        let mut out: Vec<(i64, Value)> = Vec::new();
        for (name, kind, _, _, enabled, next, _, _) in self.autonomy_triggers(account)? {
            if let (true, Some(at)) = (enabled, next) {
                out.push((at, json!({ "at": at, "what": "trigger", "name": name, "kind": kind })));
            }
        }
        let mut statement = self.conn().prepare(
            "SELECT card_id, wake_at, not_before FROM autonomy_tickets
             WHERE account = ?1 AND (wake_at IS NOT NULL OR not_before > ?2)",
        )?;
        for row in statement
            .query_map(params![account, now], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?, row.get::<_, Option<i64>>(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
        {
            let (card, wake, not_before) = row;
            if let Some(at) = wake {
                out.push((at, json!({ "at": at, "what": "ticket_wake", "ticket": card })));
            }
            if let Some(at) = not_before.filter(|at| *at > now) {
                out.push((at, json!({ "at": at, "what": "ticket_retry", "ticket": card })));
            }
        }
        let mut statement = self.conn().prepare(
            "SELECT card_id, expires_at FROM card_claims WHERE account = ?1 AND expires_at > ?2",
        )?;
        for (card, at) in statement
            .query_map(params![account, now], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
        {
            out.push((at, json!({ "at": at, "what": "lease_expiry", "ticket": card })));
        }
        out.sort_by_key(|(at, _)| *at);
        Ok(out.into_iter().take(limit).map(|(_, value)| value).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-01-05 is a Monday; this is its midnight, UTC.
    const MONDAY: i64 = 1_767_571_200;

    #[test]
    fn cron_finds_the_next_minute() {
        let every_5 = Cron::parse("*/5 * * * *").unwrap();
        assert_eq!(every_5.next_after(MONDAY), Some(MONDAY + 300));
        assert_eq!(every_5.next_after(MONDAY + 299), Some(MONDAY + 300));
        assert_eq!(every_5.next_after(MONDAY + 300), Some(MONDAY + 600));
        let daily = Cron::parse("30 2 * * *").unwrap();
        assert_eq!(daily.next_after(MONDAY), Some(MONDAY + 2 * 3600 + 30 * 60));
        assert_eq!(daily.next_after(MONDAY + 3 * 3600), Some(MONDAY + 86_400 + 2 * 3600 + 30 * 60));
        // Day of week: Mondays only at 09:00 (the next one after this Monday is in a week).
        let monday = Cron::parse("0 9 * * 1").unwrap();
        assert_eq!(monday.next_after(MONDAY), Some(MONDAY + 9 * 3600));
        assert_eq!(monday.next_after(MONDAY + 10 * 3600), Some(MONDAY + 7 * 86_400 + 9 * 3600));
        // Sunday as 0 and as 7.
        let sunday0 = Cron::parse("0 0 * * 0").unwrap();
        let sunday7 = Cron::parse("0 0 * * 7").unwrap();
        assert_eq!(sunday0, sunday7);
        assert_eq!(sunday0.next_after(MONDAY), Some(MONDAY + 6 * 86_400));
        // Day of month and day of week together: either matches.
        let either = Cron::parse("0 0 15 * 1").unwrap();
        assert_eq!(either.next_after(MONDAY), Some(MONDAY + 7 * 86_400));
        // A month: February 1st at midnight, from January.
        let feb = Cron::parse("0 0 1 2 *").unwrap();
        assert_eq!(feb.next_after(MONDAY), Some(MONDAY + 27 * 86_400));
    }

    #[test]
    fn cron_refuses_nonsense() {
        for bad in ["", "* * * *", "61 * * * *", "* 24 * * *", "* * 0 * *", "* * * 13 *", "*/0 * * * *", "a * * * *", "5-1 * * * *"] {
            assert!(Cron::parse(bad).is_err(), "{bad:?}");
        }
        assert!(Cron::parse("1,2,3 1-5 * * 1-5").is_ok());
    }

    #[test]
    fn intervals_parse_with_units_and_bounds() {
        assert_eq!(parse_interval("300"), Ok(300));
        assert_eq!(parse_interval("5m"), Ok(300));
        assert_eq!(parse_interval("2h"), Ok(7200));
        assert_eq!(parse_interval("1d"), Ok(86_400));
        for bad in ["", "m", "5x", "9", "99d", "-5"] {
            assert!(parse_interval(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_trigger_that_is_not_due_does_nothing() {
        let d = decide("interval", "5m", 1000, 999, true).unwrap();
        assert_eq!(d, Decision { fire: false, missed: 0, next: Some(1000) });
    }

    #[test]
    fn missed_interval_runs_follow_the_policy() {
        // Due at 1000, every 300 s, looked at 1000 + 10 * 300 + 5: eleven occurrences passed.
        let late = 1000 + 3005;
        let once = decide("interval", "300", 1000, late, true).unwrap();
        assert!(once.fire);
        assert_eq!(once.missed, 10);
        assert_eq!(once.next, Some(1000 + 11 * 300));
        let skip = decide("interval", "300", 1000, late, false).unwrap();
        assert!(!skip.fire);
        assert_eq!(skip.missed, 11);
        assert_eq!(skip.next, once.next);
        // Slightly late fires under either policy.
        let near = decide("interval", "300", 1000, 1060, false).unwrap();
        assert!(near.fire);
        assert_eq!((near.missed, near.next), (0, Some(1300)));
    }

    #[test]
    fn missed_cron_runs_are_counted_and_caught_up_once() {
        // Hourly, due at MONDAY, looked at three and a half hours later: four occurrences.
        let decision = decide("cron", "0 * * * *", MONDAY, MONDAY + 3 * 3600 + 1800, true).unwrap();
        assert!(decision.fire);
        assert_eq!(decision.missed, 3);
        assert_eq!(decision.next, Some(MONDAY + 4 * 3600));
        let skipped = decide("cron", "0 * * * *", MONDAY, MONDAY + 3 * 3600 + 1800, false).unwrap();
        assert!(!skipped.fire);
        assert_eq!(skipped.missed, 4);
    }

    fn store() -> Store {
        Store::in_memory().unwrap()
    }

    #[test]
    fn triggers_are_persisted_and_catch_up_after_a_restart() {
        let store = store();
        store
            .autonomy_trigger_add(
                "a",
                &NewTrigger { name: "t", kind: "interval", spec: "5m", action: "pass", space: None, payload: json!({}), run_once_when_missed: true },
                1000,
            )
            .unwrap();
        assert!(store.autonomy_triggers_due("a", 1100).unwrap().is_empty());
        // The process was down for an hour: one run catches up, and the next time moves ahead of now.
        let fired = store.autonomy_triggers_due("a", 1000 + 3600).unwrap();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].missed, 11);
        let next = store.autonomy_triggers("a").unwrap()[0].5.unwrap();
        assert!(next > 1000 + 3600);
        assert!(store.autonomy_triggers_due("a", 1000 + 3601).unwrap().is_empty());
        let tail = store.autonomy_journal_tail("a", 5).unwrap();
        assert!(tail.iter().any(|line| line.1 == "catch_up"));
    }

    #[test]
    fn a_skip_trigger_that_was_missed_is_journaled_not_fired() {
        let store = store();
        store
            .autonomy_trigger_add(
                "a",
                &NewTrigger { name: "t", kind: "cron", spec: "0 * * * *", action: "pass", space: None, payload: json!({}), run_once_when_missed: false },
                MONDAY,
            )
            .unwrap();
        assert!(store.autonomy_triggers_due("a", MONDAY + 5 * 3600).unwrap().is_empty());
        assert!(store.autonomy_journal_tail("a", 5).unwrap().iter().any(|line| line.1 == "skipped"));
    }

    #[test]
    fn event_triggers_fire_once_per_event_and_survive_a_restart() {
        let store = store();
        store.autonomy_ensure_defaults("a", 1000).unwrap();
        store.autonomy_ensure_defaults("a", 1001).unwrap();
        assert_eq!(store.autonomy_triggers("a").unwrap().len(), 7);
        store.autonomy_emit("a", "run_finished", "r1", &json!({}), 1010).unwrap();
        store.autonomy_emit("a", "run_finished", "r2", &json!({}), 1011).unwrap();
        let fired = store.autonomy_triggers_due("a", 1012).unwrap();
        assert_eq!(fired.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["run-finished"]);
        assert!(store.autonomy_triggers_due("a", 1013).unwrap().is_empty());
    }

    #[test]
    fn ticket_and_note_events_are_read_from_the_journals() {
        let store = store();
        store.autonomy_ensure_defaults("a", 1000).unwrap();
        store.autonomy_heartbeat("a", 1000, "start").unwrap();
        store.autonomy_set_cursors("a", 0, 0, 1000).unwrap();
        let ticket = store
            .ticket_create("a", &["s".into()], "s", "t", "", None, &Actor::Person("a".into()), 1001)
            .unwrap();
        assert_eq!(store.autonomy_poll_sources("a", 1002).unwrap(), 1);
        let fired = store.autonomy_triggers_due("a", 1003).unwrap();
        assert!(fired.iter().any(|f| f.name == "ticket-created"));
        // A move by the person is a change; a move by a bot is not (run_finished covers it).
        store.ticket_comment("a", &["s".into()], &ticket.id, &Actor::Person("a".into()), "hello", None, 1004).unwrap();
        store.ticket_claim("a", &["s".into()], &ticket.id, &Actor::Bot("s".into()), None, 1005).unwrap();
        assert_eq!(store.autonomy_poll_sources("a", 1006).unwrap(), 1);
        let fired = store.autonomy_triggers_due("a", 1007).unwrap();
        assert!(fired.iter().any(|f| f.name == "ticket-changed"));
        assert_eq!(store.autonomy_poll_sources("a", 1008).unwrap(), 0);
    }

    #[test]
    fn the_first_look_sets_cursors_without_replaying_history() {
        let store = store();
        store.ticket_create("a", &["s".into()], "s", "old", "", None, &Actor::Person("a".into()), 10).unwrap();
        assert_eq!(store.autonomy_poll_sources("a", 20).unwrap(), 0);
        store.autonomy_heartbeat("a", 20, "first").unwrap();
        assert_eq!(store.autonomy_poll_sources("a", 21).unwrap(), 0);
    }

    #[test]
    fn a_ticket_trigger_creates_one_ticket_until_it_is_done() {
        let store = store();
        let id = store
            .autonomy_trigger_add(
                "a",
                &NewTrigger {
                    name: "nightly",
                    kind: "interval",
                    spec: "1h",
                    action: "ticket",
                    space: Some("s"),
                    payload: json!({ "title": "Check the build", "body": "Look at the last run." }),
                    run_once_when_missed: true,
                },
                0,
            )
            .unwrap();
        let fired = Fired { id, name: "nightly".into(), action: "ticket".into(), space: Some("s".into()), payload: json!({ "title": "Check the build" }), reason: "interval".into(), missed: 0 };
        let first = store.autonomy_fire_ticket("a", &fired, 10).unwrap().unwrap();
        assert!(store.autonomy_fire_ticket("a", &fired, 11).unwrap().is_none());
        let version = store.ticket_get("a", &["s".into()], &first, 12).unwrap().ticket.version;
        store
            .ticket_transition("a", &["s".into()], &first, TicketState::Done, version, &Actor::Person("a".into()), &Default::default(), 12)
            .unwrap();
        assert!(store.autonomy_fire_ticket("a", &fired, 13).unwrap().is_some());
    }

    #[test]
    fn a_planning_pass_is_made_once_and_only_where_there_is_something_to_plan() {
        let store = store();
        let folders = vec!["boss".to_string(), "empty".to_string()];
        assert!(store.autonomy_fire_planning("a", &folders, 3600, 10).unwrap().is_empty(), "nothing open, nothing to plan");
        store.ticket_create("a", &["boss".into()], "boss", "work", "", None, &Actor::Person("a".into()), 11).unwrap();
        let made = store.autonomy_fire_planning("a", &folders, 3600, 12).unwrap();
        assert_eq!(made.len(), 1);
        assert_eq!(store.autonomy_ticket(&made[0]).unwrap().kind, "plan");
        // Still open: no second one. Done a minute ago: not before the gap is over.
        assert!(store.autonomy_fire_planning("a", &folders, 3600, 13).unwrap().is_empty());
        let version = store.ticket_get("a", &["boss".into()], &made[0], 14).unwrap().ticket.version;
        store
            .ticket_transition("a", &["boss".into()], &made[0], TicketState::Done, version, &Actor::Bot("boss".into()), &Default::default(), 14)
            .unwrap();
        assert!(store.autonomy_fire_planning("a", &folders, 3600, 100).unwrap().is_empty());
        assert_eq!(store.autonomy_fire_planning("a", &folders, 3600, 4000).unwrap().len(), 1);
    }

    #[test]
    fn bad_triggers_are_refused() {
        let store = store();
        let add = |kind: &str, spec: &str, action: &str, space: Option<&str>| {
            store.autonomy_trigger_add(
                "a",
                &NewTrigger { name: "x", kind, spec, action, space, payload: json!({}), run_once_when_missed: true },
                0,
            )
        };
        assert!(add("cron", "nope", "pass", None).is_err());
        assert!(add("interval", "1s", "pass", None).is_err());
        assert!(add("event", "unknown_event", "pass", None).is_err());
        assert!(add("event", "webhook:", "pass", None).is_err());
        assert!(add("event", "webhook:deploy", "pass", None).is_ok());
        assert!(add("interval", "1h", "ticket", None).is_err());
    }
}
