// SPDX-License-Identifier: AGPL-3.0-only
//! Pacing and budgets (#251, #225): counters, caps, and the decision go, slow down or stop.
//!
//! **What is counted.** Every finished autonomous run writes one ledger row: the harness
//! (the provider bound to the folder), the credential (the account of that harness, the
//! `credential_ref` of the provider, empty when none), the tokens in and out, and a cost.
//!
//! **What the cost is.** An *estimate*: tokens times a rate that the owner configured for the
//! harness (`autonomy_rates`, in millionths of a dollar per million tokens). It is not what a
//! subscription is billed: a flat subscription costs the same whatever is used. When no rate is
//! configured the cost of the row is unknown (`NULL`), never zero.
//!
//! **Caps.** A limit applies to a scope (`global`, one `harness`, one `credential`) and a period
//! (`day` or `week`, UTC calendar windows: the day starts at 00:00 UTC, the week on Monday at
//! 00:00 UTC), and caps tokens, cost, or both. Reaching `soft_percent` of a cap slows the engine
//! down (one run at a time, a pause between starts). Reaching the cap stops it for the scope
//! until the window ends. A cost cap with unknown cost stops the scope (`unpriced`): a cap that
//! cannot be measured must not be treated as met.
//!
//! **Quota of a subscription.** A harness that can tell how much of its own quota is used
//! reports it through a [`QuotaSource`] as a [`QuotaReading`] (permille used, reset time). The
//! reading is as strong as a cap: at or over 100 % the harness stops until the reset (or for
//! 15 minutes when the reset is unknown); over the soft threshold it slows down. A reading older
//! than [`QUOTA_STALE_SECS`] is ignored and the configured caps decide alone.
//!
//! **Failures.** A harness that fails (unavailable, rate limited) is held back with a doubling
//! delay (10 minutes, up to 4 hours) and released by its next success.

use std::collections::BTreeMap;

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::store::Store;

pub const DAY_SECS: i64 = 86_400;
pub const WEEK_SECS: i64 = 7 * DAY_SECS;
/// Pause between two run starts while slowed down, in seconds.
pub const SLOW_GAP_SECS: i64 = 600;
/// A quota reading older than this is ignored, in seconds.
pub const QUOTA_STALE_SECS: i64 = 3600;
/// How long a full quota with no known reset keeps a harness stopped, in seconds.
pub const QUOTA_RECHECK_SECS: i64 = 15 * 60;
/// First hold after a failure of a harness, in seconds. It doubles with each failure.
pub const FAILURE_HOLD_BASE_SECS: i64 = 600;
pub const FAILURE_HOLD_MAX_SECS: i64 = 4 * 3600;

/// A window of the caps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Period {
    Day,
    Week,
}

impl Period {
    pub fn as_str(self) -> &'static str {
        match self {
            Period::Day => "day",
            Period::Week => "week",
        }
    }

    pub fn parse(text: &str) -> Option<Period> {
        match text {
            "day" => Some(Period::Day),
            "week" => Some(Period::Week),
            _ => None,
        }
    }

    /// Start of the window that holds `now` (UTC).
    pub fn start(self, now: i64) -> i64 {
        let day = now.div_euclid(DAY_SECS) * DAY_SECS;
        match self {
            Period::Day => day,
            // 1970-01-01 was a Thursday: Monday is three days later in the week count.
            Period::Week => {
                let days = now.div_euclid(DAY_SECS);
                let since_monday = (days + 3).rem_euclid(7);
                day - since_monday * DAY_SECS
            }
        }
    }

    /// End of the window that holds `now`.
    pub fn end(self, now: i64) -> i64 {
        self.start(now)
            + match self {
                Period::Day => DAY_SECS,
                Period::Week => WEEK_SECS,
            }
    }
}

/// What a scope has used in a window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Usage {
    pub tokens: u64,
    /// Estimated cost, millionths of a dollar, of the rows that have a cost.
    pub cost_micro: u64,
    /// False when some row had no rate, so the cost above is a lower bound.
    pub priced: bool,
}

/// One cap.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Limit {
    pub scope: String,
    pub key: String,
    pub period: Period,
    pub max_tokens: Option<u64>,
    pub max_cost_micro: Option<u64>,
    pub soft_percent: u32,
}

/// The decision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "pace", rename_all = "snake_case")]
pub enum Pace {
    Go,
    /// One run at a time, at least `gap_secs` between starts.
    Slow { reason: String, gap_secs: i64 },
    /// Nothing starts, running work is stopped. `until` is when the scope may run again.
    Stop { reason: String, until: Option<i64> },
}

impl Pace {
    pub fn is_stop(&self) -> bool {
        matches!(self, Pace::Stop { .. })
    }
}

/// The worst of several decisions: a stop wins over a slowdown, which wins over go. Among
/// stops the latest `until` wins (the scope that frees last decides); an unknown end wins
/// over a known one. Pure.
pub fn worst(paces: impl IntoIterator<Item = Pace>) -> Pace {
    let mut out = Pace::Go;
    for pace in paces {
        out = match (out, pace) {
            (Pace::Stop { reason, until: a }, Pace::Stop { until: b, .. }) => {
                let until = match (a, b) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    _ => None,
                };
                Pace::Stop { reason, until }
            }
            (stop @ Pace::Stop { .. }, _) => stop,
            (_, stop @ Pace::Stop { .. }) => stop,
            (Pace::Slow { reason, gap_secs: a }, Pace::Slow { reason: other, gap_secs: b }) => {
                if b > a {
                    Pace::Slow { reason: other, gap_secs: b }
                } else {
                    Pace::Slow { reason, gap_secs: a }
                }
            }
            (slow @ Pace::Slow { .. }, Pace::Go) => slow,
            (Pace::Go, other) => other,
        };
    }
    out
}

fn percent(used: u64, max: u64) -> u64 {
    if max == 0 {
        return u64::MAX;
    }
    (used as u128 * 100 / max as u128).min(u64::MAX as u128) as u64
}

/// Evaluates one cap against what was used in its window. Pure.
pub fn evaluate(limit: &Limit, usage: &Usage, now: i64) -> Pace {
    let until = Some(limit.period.end(now));
    let name = format!("{} {} {}", limit.scope, limit.key, limit.period.as_str());
    let name = name.replace("  ", " ");
    let mut ratio = 0u64;
    if let Some(max) = limit.max_tokens {
        ratio = ratio.max(percent(usage.tokens, max));
    }
    if let Some(max) = limit.max_cost_micro {
        if !usage.priced && usage.tokens > 0 {
            return Pace::Stop { reason: format!("{name}: cost cap but no rate for some usage (unpriced)"), until: None };
        }
        ratio = ratio.max(percent(usage.cost_micro, max));
    }
    if ratio >= 100 {
        Pace::Stop { reason: format!("{name}: cap reached"), until }
    } else if ratio >= limit.soft_percent as u64 {
        Pace::Slow { reason: format!("{name}: {ratio}% of the cap"), gap_secs: SLOW_GAP_SECS }
    } else {
        Pace::Go
    }
}

/// What a harness tells about its own quota.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct QuotaReading {
    /// Used share in thousandths: 1000 is all of it.
    pub used_permille: u32,
    pub resets_at: Option<i64>,
    pub observed_at: i64,
}

/// Where quota readings come from. A harness adapter that can read its quota implements this;
/// the engine asks, and a missing answer means "unknown", never "unlimited".
pub trait QuotaSource {
    fn reading(&self, harness: &str, credential: &str) -> Option<QuotaReading>;
}

/// Evaluates a quota reading. Pure.
pub fn evaluate_quota(reading: &QuotaReading, soft_percent: u32, now: i64) -> Pace {
    if now - reading.observed_at > QUOTA_STALE_SECS {
        return Pace::Go;
    }
    let used = reading.used_permille as u64;
    if used >= 1000 {
        let until = reading.resets_at.filter(|at| *at > now).or(Some(now + QUOTA_RECHECK_SECS));
        Pace::Stop { reason: "subscription quota used up".into(), until }
    } else if used >= soft_percent as u64 * 10 {
        Pace::Slow { reason: format!("subscription quota at {}%", used / 10), gap_secs: SLOW_GAP_SECS }
    } else {
        Pace::Go
    }
}

/// Hold after `failures` failures of a harness, in seconds. Pure.
pub fn failure_hold_secs(failures: i64) -> i64 {
    let shift = (failures.max(1) - 1).min(10) as u32;
    (FAILURE_HOLD_BASE_SECS << shift).min(FAILURE_HOLD_MAX_SECS)
}

/// Cost in millionths of a dollar. Pure.
pub fn cost_micro(input_tokens: u64, output_tokens: u64, input_rate: u64, output_rate: u64) -> u64 {
    let total = input_tokens as u128 * input_rate as u128 + output_tokens as u128 * output_rate as u128;
    (total / 1_000_000).min(u64::MAX as u128) as u64
}

/// Tokens of a run that is going and not yet in the ledger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveUsage {
    pub space: String,
    pub harness: String,
    pub credential: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// A quota source over the table `autonomy_quota`, which an adapter or a probe fills with
/// [`Store::autonomy_quota_report`].
pub struct DbQuota<'a> {
    pub store: &'a Store,
    pub account: &'a str,
}

impl QuotaSource for DbQuota<'_> {
    fn reading(&self, harness: &str, credential: &str) -> Option<QuotaReading> {
        self.store
            .conn()
            .query_row(
                "SELECT used_permille, resets_at, observed_at FROM autonomy_quota
                 WHERE account = ?1 AND harness = ?2 AND credential = ?3",
                params![self.account, harness, credential],
                |row| Ok(QuotaReading { used_permille: row.get::<_, i64>(0)? as u32, resets_at: row.get(1)?, observed_at: row.get(2)? }),
            )
            .optional()
            .ok()
            .flatten()
    }
}

/// One line of the pacing report.
#[derive(Clone, Debug, Serialize)]
pub struct PaceLine {
    pub limit: Limit,
    pub usage: Usage,
    #[serde(flatten)]
    pub pace: Pace,
}

/// The report as JSON for the status.
pub fn describe(lines: &[PaceLine]) -> Value {
    json!(lines)
}

impl Store {
    /// Sets (or replaces) a cap. `None` for both maxima removes the cap.
    pub fn autonomy_limit_set(
        &self,
        account: &str,
        scope: &str,
        key: &str,
        period: Period,
        max_tokens: Option<u64>,
        max_cost_micro: Option<u64>,
        soft_percent: u32,
    ) -> Result<()> {
        if !matches!(scope, "global" | "harness" | "credential") {
            return Err(Error::Invalid("a scope is global, harness or credential".into()));
        }
        if scope != "global" && key.trim().is_empty() {
            return Err(Error::Invalid("a harness or credential cap names its key".into()));
        }
        let key = if scope == "global" { "" } else { key };
        if max_tokens.is_none() && max_cost_micro.is_none() {
            self.conn().execute(
                "DELETE FROM autonomy_limits WHERE account = ?1 AND scope = ?2 AND key = ?3 AND period = ?4",
                params![account, scope, key, period.as_str()],
            )?;
            return Ok(());
        }
        self.conn().execute(
            "INSERT INTO autonomy_limits (account, scope, key, period, max_tokens, max_cost_micro, soft_percent)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(account, scope, key, period) DO UPDATE SET max_tokens = excluded.max_tokens,
                max_cost_micro = excluded.max_cost_micro, soft_percent = excluded.soft_percent",
            params![
                account,
                scope,
                key,
                period.as_str(),
                max_tokens.map(|v| v.min(i64::MAX as u64) as i64),
                max_cost_micro.map(|v| v.min(i64::MAX as u64) as i64),
                soft_percent.clamp(1, 100)
            ],
        )?;
        Ok(())
    }

    pub fn autonomy_limits(&self, account: &str) -> Result<Vec<Limit>> {
        let mut statement = self.conn().prepare(
            "SELECT scope, key, period, max_tokens, max_cost_micro, soft_percent FROM autonomy_limits
             WHERE account = ?1 ORDER BY scope, key, period",
        )?;
        let rows = statement
            .query_map(params![account], |row| {
                let period: String = row.get(2)?;
                Ok(Limit {
                    scope: row.get(0)?,
                    key: row.get(1)?,
                    period: Period::parse(&period).unwrap_or(Period::Day),
                    max_tokens: row.get::<_, Option<i64>>(3)?.map(|v| v as u64),
                    max_cost_micro: row.get::<_, Option<i64>>(4)?.map(|v| v as u64),
                    soft_percent: row.get::<_, i64>(5)? as u32,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Sets the rate of a harness, in millionths of a dollar per million tokens.
    pub fn autonomy_rate_set(&self, account: &str, harness: &str, input_micro_per_mtok: u64, output_micro_per_mtok: u64) -> Result<()> {
        self.conn().execute(
            "INSERT INTO autonomy_rates (account, harness, input_micro_per_mtok, output_micro_per_mtok)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(account, harness) DO UPDATE SET input_micro_per_mtok = excluded.input_micro_per_mtok,
                output_micro_per_mtok = excluded.output_micro_per_mtok",
            params![account, harness, input_micro_per_mtok.min(i64::MAX as u64) as i64, output_micro_per_mtok.min(i64::MAX as u64) as i64],
        )?;
        Ok(())
    }

    /// The rates: `(harness, input, output)` in millionths per million tokens.
    pub fn autonomy_rates(&self, account: &str) -> Result<Vec<(String, u64, u64)>> {
        let mut statement = self.conn().prepare(
            "SELECT harness, input_micro_per_mtok, output_micro_per_mtok FROM autonomy_rates WHERE account = ?1 ORDER BY harness",
        )?;
        let rows = statement
            .query_map(params![account], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64, row.get::<_, i64>(2)? as u64)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub(super) fn autonomy_rate(&self, account: &str, harness: &str) -> Result<Option<(u64, u64)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT input_micro_per_mtok, output_micro_per_mtok FROM autonomy_rates WHERE account = ?1 AND harness = ?2",
                params![account, harness],
                |row| Ok((row.get::<_, i64>(0)? as u64, row.get::<_, i64>(1)? as u64)),
            )
            .optional()?)
    }

    /// Writes the ledger row of a finished run. Returns the estimated cost, `None` when the
    /// harness has no rate.
    pub fn autonomy_ledger_add(
        &self,
        account: &str,
        run_id: Option<i64>,
        card_id: Option<&str>,
        space: Option<&str>,
        harness: &str,
        credential: &str,
        input_tokens: u64,
        output_tokens: u64,
        now: i64,
    ) -> Result<Option<u64>> {
        let cost = self.autonomy_rate(account, harness)?.map(|(i, o)| cost_micro(input_tokens, output_tokens, i, o));
        self.conn().execute(
            "INSERT INTO autonomy_ledger (account, run_id, card_id, space, harness, credential, at, input_tokens, output_tokens, cost_micro)
             VALUES (?1, ?2, ?9, ?10, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                account,
                run_id,
                harness,
                credential,
                now,
                input_tokens.min(i64::MAX as u64) as i64,
                output_tokens.min(i64::MAX as u64) as i64,
                cost.map(|v| v.min(i64::MAX as u64) as i64),
                card_id,
                space
            ],
        )?;
        Ok(cost)
    }

    /// What a scope used in the window of `period` that holds `now`.
    pub fn autonomy_usage(&self, account: &str, scope: &str, key: &str, period: Period, now: i64) -> Result<Usage> {
        let column = match scope {
            "harness" => "harness = ?3",
            "credential" => "credential = ?3",
            _ => "?3 = ?3",
        };
        let (tokens, cost, unpriced): (i64, i64, i64) = self.conn().query_row(
            &format!(
                "SELECT COALESCE(SUM(input_tokens + output_tokens), 0), COALESCE(SUM(cost_micro), 0),
                        COALESCE(SUM(cost_micro IS NULL AND input_tokens + output_tokens > 0), 0)
                 FROM autonomy_ledger WHERE account = ?1 AND at >= ?2 AND {column}"
            ),
            params![account, period.start(now), key],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        Ok(Usage { tokens: tokens as u64, cost_micro: cost as u64, priced: unpriced == 0 })
    }

    /// Decision for a harness and credential now. `live` is the tokens of the runs that are
    /// going and not yet in the ledger; each counts against the caps of its own scope, so a run
    /// can be stopped while it runs. `include_holds` adds the hold after failures of the harness:
    /// it keeps new runs from starting but does not stop the ones going.
    pub fn autonomy_pace(
        &self,
        account: &str,
        harness: &str,
        credential: &str,
        now: i64,
        live: &[LiveUsage],
        quota: Option<&dyn QuotaSource>,
        include_holds: bool,
    ) -> Result<Pace> {
        let mut paces = Vec::new();
        if let Some(state) = self.autonomy_harness_state(account, harness)?.filter(|_| include_holds) {
            if let Some(until) = state.1.filter(|until| *until > now) {
                paces.push(Pace::Stop { reason: format!("harness {harness} held back after failures"), until: Some(until) });
            }
        }
        for limit in self.autonomy_limits(account)? {
            let applies = match limit.scope.as_str() {
                "global" => true,
                "harness" => limit.key == harness,
                "credential" => limit.key == credential,
                _ => false,
            };
            if !applies {
                continue;
            }
            let mut usage = self.autonomy_usage(account, &limit.scope, &limit.key, limit.period, now)?;
            for run in live.iter().filter(|run| match limit.scope.as_str() {
                "harness" => run.harness == limit.key,
                "credential" => run.credential == limit.key,
                _ => true,
            }) {
                let tokens = run.input_tokens + run.output_tokens;
                usage.tokens += tokens;
                match self.autonomy_rate(account, &run.harness)? {
                    Some((i, o)) => usage.cost_micro += cost_micro(run.input_tokens, run.output_tokens, i, o),
                    None if tokens > 0 => usage.priced = false,
                    None => {}
                }
            }
            paces.push(evaluate(&limit, &usage, now));
        }
        if let Some(source) = quota {
            if let Some(reading) = source.reading(harness, credential) {
                paces.push(evaluate_quota(&reading, 80, now));
            }
        }
        Ok(worst(paces))
    }

    /// Every cap with its usage and decision, for the status.
    pub fn autonomy_pace_all(&self, account: &str, now: i64) -> Result<Vec<PaceLine>> {
        let mut lines = Vec::new();
        for limit in self.autonomy_limits(account)? {
            let usage = self.autonomy_usage(account, &limit.scope, &limit.key, limit.period, now)?;
            let pace = evaluate(&limit, &usage, now);
            lines.push(PaceLine { limit, usage, pace });
        }
        Ok(lines)
    }

    /// Tokens and estimated cost since the start of the day, per harness, and for the week.
    pub fn autonomy_spend_today(&self, account: &str, now: i64) -> Result<Value> {
        let mut per_harness: BTreeMap<String, Value> = BTreeMap::new();
        for (period, label) in [(Period::Day, "day"), (Period::Week, "week")] {
            let mut statement = self.conn().prepare(
                "SELECT harness, COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0),
                        COALESCE(SUM(cost_micro), 0), COALESCE(SUM(cost_micro IS NULL AND input_tokens + output_tokens > 0), 0),
                        COUNT(*)
                 FROM autonomy_ledger WHERE account = ?1 AND at >= ?2 GROUP BY harness",
            )?;
            let rows = statement
                .query_map(params![account, period.start(now)], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?, row.get::<_, i64>(3)?, row.get::<_, i64>(4)?, row.get::<_, i64>(5)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (harness, input, output, cost, unpriced, runs) in rows {
                let entry = per_harness.entry(harness).or_insert_with(|| json!({}));
                entry[label] = json!({
                    "runs": runs, "input_tokens": input, "output_tokens": output,
                    "estimated_cost_micro_usd": cost, "cost_complete": unpriced == 0,
                });
            }
        }
        Ok(json!({ "window_start": Period::Day.start(now), "by_harness": per_harness }))
    }

    /// Stores a reading of the quota of a harness (called by an adapter or a probe).
    pub fn autonomy_quota_report(&self, account: &str, harness: &str, credential: &str, reading: &QuotaReading) -> Result<()> {
        self.conn().execute(
            "INSERT INTO autonomy_quota (account, harness, credential, used_permille, resets_at, observed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(account, harness, credential) DO UPDATE SET used_permille = excluded.used_permille,
                resets_at = excluded.resets_at, observed_at = excluded.observed_at",
            params![account, harness, credential, reading.used_permille as i64, reading.resets_at, reading.observed_at],
        )?;
        Ok(())
    }

    /// `(failures, hold_until)` of a harness, if it ever failed.
    pub fn autonomy_harness_state(&self, account: &str, harness: &str) -> Result<Option<(i64, Option<i64>)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT failures, hold_until FROM autonomy_harness_state WHERE account = ?1 AND harness = ?2",
                params![account, harness],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    /// A harness failed: hold it back, doubling each time. Returns the end of the hold.
    pub fn autonomy_harness_failure(&self, account: &str, harness: &str, error: &str, now: i64) -> Result<i64> {
        let failures = self.autonomy_harness_state(account, harness)?.map_or(0, |state| state.0) + 1;
        let until = now + failure_hold_secs(failures);
        let error: String = error.chars().take(200).collect();
        self.conn().execute(
            "INSERT INTO autonomy_harness_state (account, harness, failures, hold_until, last_error)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(account, harness) DO UPDATE SET failures = excluded.failures, hold_until = excluded.hold_until,
                last_error = excluded.last_error",
            params![account, harness, failures, until, error],
        )?;
        Ok(until)
    }

    /// A harness worked: forget its failures.
    pub fn autonomy_harness_ok(&self, account: &str, harness: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE autonomy_harness_state SET failures = 0, hold_until = NULL, last_error = '' WHERE account = ?1 AND harness = ?2",
            params![account, harness],
        )?;
        Ok(())
    }

    /// When the last run of a harness started (for the slow-down gap).
    pub fn autonomy_last_start(&self, account: &str, harness: Option<&str>) -> Result<Option<i64>> {
        Ok(self.conn().query_row(
            "SELECT MAX(started_at) FROM autonomy_runs WHERE account = ?1 AND (?2 IS NULL OR harness = ?2)",
            params![account, harness],
            |row| row.get(0),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Monday 2026-01-05, midnight UTC.
    const MONDAY: i64 = 1_767_571_200;

    fn live(harness: &str, input: u64, output: u64) -> LiveUsage {
        LiveUsage { space: String::new(), harness: harness.into(), credential: "c".into(), input_tokens: input, output_tokens: output }
    }

    fn limit(max_tokens: Option<u64>, max_cost: Option<u64>) -> Limit {
        Limit { scope: "harness".into(), key: "pi".into(), period: Period::Day, max_tokens, max_cost_micro: max_cost, soft_percent: 80 }
    }

    fn used(tokens: u64, cost: u64, priced: bool) -> Usage {
        Usage { tokens, cost_micro: cost, priced }
    }

    #[test]
    fn windows_are_calendar_days_and_weeks_from_monday() {
        let wednesday_noon = MONDAY + 2 * DAY_SECS + 12 * 3600;
        assert_eq!(Period::Day.start(wednesday_noon), MONDAY + 2 * DAY_SECS);
        assert_eq!(Period::Week.start(wednesday_noon), MONDAY);
        assert_eq!(Period::Week.end(wednesday_noon), MONDAY + WEEK_SECS);
        assert_eq!(Period::Week.start(MONDAY), MONDAY);
        assert_eq!(Period::Week.start(MONDAY - 1), MONDAY - WEEK_SECS);
        assert_eq!(Period::Day.end(wednesday_noon), MONDAY + 3 * DAY_SECS);
    }

    #[test]
    fn a_cap_goes_slow_at_the_soft_threshold_and_stops_at_the_cap() {
        let l = limit(Some(1000), None);
        let now = MONDAY + 100;
        assert_eq!(evaluate(&l, &used(799, 0, true), now), Pace::Go);
        assert!(matches!(evaluate(&l, &used(800, 0, true), now), Pace::Slow { gap_secs: SLOW_GAP_SECS, .. }));
        match evaluate(&l, &used(1000, 0, true), now) {
            Pace::Stop { until, .. } => assert_eq!(until, Some(MONDAY + DAY_SECS)),
            other => panic!("{other:?}"),
        }
        assert!(evaluate(&l, &used(5000, 0, true), now).is_stop());
        // A cap of zero stops everything.
        assert!(evaluate(&limit(Some(0), None), &used(0, 0, true), now).is_stop());
    }

    #[test]
    fn a_cost_cap_with_unknown_cost_stops_instead_of_passing() {
        let l = limit(None, Some(1_000_000));
        let now = MONDAY;
        assert_eq!(evaluate(&l, &used(0, 0, true), now), Pace::Go);
        assert!(evaluate(&l, &used(500, 0, false), now).is_stop());
        assert!(matches!(evaluate(&l, &used(500, 850_000, true), now), Pace::Slow { .. }));
        assert!(evaluate(&l, &used(500, 1_000_000, true), now).is_stop());
    }

    #[test]
    fn the_worst_decision_wins_and_stops_wait_for_the_latest_end() {
        let slow = Pace::Slow { reason: "a".into(), gap_secs: 600 };
        let slower = Pace::Slow { reason: "b".into(), gap_secs: 900 };
        let stop_a = Pace::Stop { reason: "a".into(), until: Some(100) };
        let stop_b = Pace::Stop { reason: "b".into(), until: Some(200) };
        assert_eq!(worst([]), Pace::Go);
        assert_eq!(worst([Pace::Go, slow.clone()]), slow);
        assert_eq!(worst([slow.clone(), slower.clone()]), slower);
        assert!(matches!(worst([slow, stop_a.clone(), Pace::Go]), Pace::Stop { until: Some(100), .. }));
        assert!(matches!(worst([stop_a.clone(), stop_b.clone()]), Pace::Stop { until: Some(200), .. }));
        assert!(matches!(worst([stop_b, Pace::Stop { reason: "x".into(), until: None }]), Pace::Stop { until: None, .. }));
    }

    #[test]
    fn a_quota_reading_stops_slows_and_goes_stale() {
        let now = 10_000;
        let reading = |permille, resets, observed| QuotaReading { used_permille: permille, resets_at: resets, observed_at: observed };
        assert_eq!(evaluate_quota(&reading(500, None, now), 80, now), Pace::Go);
        assert!(matches!(evaluate_quota(&reading(800, None, now), 80, now), Pace::Slow { .. }));
        assert!(matches!(evaluate_quota(&reading(1000, Some(now + 500), now), 80, now), Pace::Stop { until: Some(t), .. } if t == now + 500));
        // No known reset: look again in a quarter of an hour.
        assert!(matches!(evaluate_quota(&reading(1000, None, now), 80, now), Pace::Stop { until: Some(t), .. } if t == now + QUOTA_RECHECK_SECS));
        // A reset in the past is not a reset to wait for.
        assert!(matches!(evaluate_quota(&reading(1000, Some(now - 5), now), 80, now), Pace::Stop { until: Some(t), .. } if t == now + QUOTA_RECHECK_SECS));
        // An old reading is ignored.
        assert_eq!(evaluate_quota(&reading(1000, None, now - QUOTA_STALE_SECS - 1), 80, now), Pace::Go);
    }

    #[test]
    fn failure_holds_double_up_to_a_cap() {
        assert_eq!(failure_hold_secs(1), 600);
        assert_eq!(failure_hold_secs(2), 1200);
        assert_eq!(failure_hold_secs(20), FAILURE_HOLD_MAX_SECS);
    }

    #[test]
    fn cost_is_tokens_times_the_rate_per_million() {
        // 2 million input at $3 and 1 million output at $15: $21.
        assert_eq!(cost_micro(2_000_000, 1_000_000, 3_000_000, 15_000_000), 21_000_000);
        assert_eq!(cost_micro(0, 0, 3, 15), 0);
    }

    #[test]
    fn the_ledger_counts_per_scope_and_window() {
        let store = Store::in_memory().unwrap();
        let a = "alice";
        store.autonomy_rate_set(a, "pi", 3_000_000, 15_000_000).unwrap();
        assert_eq!(store.autonomy_ledger_add(a, None, None, None, "pi", "acct1", 1_000_000, 100_000, MONDAY + 10).unwrap(), Some(4_500_000));
        assert_eq!(store.autonomy_ledger_add(a, None, None, None, "demo", "", 50, 50, MONDAY + 20).unwrap(), None);
        // Yesterday's usage counts for the week, not for the day.
        store.autonomy_ledger_add(a, None, None, None, "pi", "acct1", 10, 10, MONDAY - 3600).unwrap();
        let day = store.autonomy_usage(a, "harness", "pi", Period::Day, MONDAY + 30).unwrap();
        assert_eq!((day.tokens, day.cost_micro, day.priced), (1_100_000, 4_500_000, true));
        let global = store.autonomy_usage(a, "global", "", Period::Day, MONDAY + 30).unwrap();
        assert_eq!((global.tokens, global.priced), (1_100_100, false));
        let credential = store.autonomy_usage(a, "credential", "acct1", Period::Day, MONDAY + 30).unwrap();
        assert_eq!(credential.tokens, 1_100_000);
        let spend = store.autonomy_spend_today(a, MONDAY + 30).unwrap();
        assert_eq!(spend["by_harness"]["pi"]["day"]["runs"], 1);
        assert_eq!(spend["by_harness"]["demo"]["day"]["cost_complete"], false);
    }

    #[test]
    fn the_pace_combines_caps_live_tokens_failures_and_quota() {
        let store = Store::in_memory().unwrap();
        let a = "alice";
        let now = MONDAY + 1000;
        assert_eq!(store.autonomy_pace(a, "pi", "c", now, &[], None, true).unwrap(), Pace::Go);
        store.autonomy_limit_set(a, "harness", "pi", Period::Day, Some(1000), None, 80).unwrap();
        store.autonomy_limit_set(a, "global", "", Period::Week, Some(10_000), None, 90).unwrap();
        assert_eq!(store.autonomy_pace(a, "pi", "c", now, &[], None, true).unwrap(), Pace::Go);
        // A running turn counts before it is in the ledger: it can be stopped while it runs.
        assert!(matches!(store.autonomy_pace(a, "pi", "c", now, &[live("pi", 500, 300)], None, true).unwrap(), Pace::Slow { .. }));
        assert!(store.autonomy_pace(a, "pi", "c", now, &[live("pi", 900, 200)], None, true).unwrap().is_stop());
        // Another harness is not held by the cap of pi.
        assert_eq!(store.autonomy_pace(a, "other", "c", now, &[live("pi", 900, 200)], None, true).unwrap(), Pace::Go);
        // Failures hold a harness back, and a success frees it.
        let until = store.autonomy_harness_failure(a, "other", "unavailable", now).unwrap();
        assert_eq!(until, now + 600);
        assert!(store.autonomy_pace(a, "other", "c", now + 1, &[], None, true).unwrap().is_stop());
        // The hold keeps new runs from starting; it does not stop the ones going.
        assert_eq!(store.autonomy_pace(a, "other", "c", now + 1, &[], None, false).unwrap(), Pace::Go);
        assert_eq!(store.autonomy_pace(a, "other", "c", until + 1, &[], None, true).unwrap(), Pace::Go);
        store.autonomy_harness_ok(a, "other").unwrap();
        assert_eq!(store.autonomy_harness_state(a, "other").unwrap(), Some((0, None)));
        // A quota reading from the database source.
        store.autonomy_quota_report(a, "other", "c", &QuotaReading { used_permille: 1000, resets_at: Some(now + 900), observed_at: now }).unwrap();
        let source = DbQuota { store: &store, account: a };
        let pace = store.autonomy_pace(a, "other", "c", now, &[], Some(&source), true).unwrap();
        assert!(matches!(pace, Pace::Stop { until: Some(t), .. } if t == now + 900));
        // Removing the cap removes its effect.
        store.autonomy_limit_set(a, "harness", "pi", Period::Day, None, None, 80).unwrap();
        assert_eq!(store.autonomy_limits(a).unwrap().len(), 1);
    }

    #[test]
    fn bad_limits_are_refused() {
        let store = Store::in_memory().unwrap();
        assert!(store.autonomy_limit_set("a", "planet", "", Period::Day, Some(1), None, 80).is_err());
        assert!(store.autonomy_limit_set("a", "harness", " ", Period::Day, Some(1), None, 80).is_err());
    }
}
