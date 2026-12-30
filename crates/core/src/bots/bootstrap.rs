// SPDX-License-Identifier: AGPL-3.0-only
//! Bootstrap of the bots on an existing memory (#226, #227, #228).
//!
//! Every live folder gets its bot row (key `(account, space)`) and a settings row naming the
//! default provider. Nothing else is written: notes, cards and the journal are never touched,
//! and a second run changes nothing. The same function serves the command line
//! (`scribe bots bootstrap [--dry-run]`) and the lazy path of the server.
//!
//! The report also measures what the migration leaves alone: the legacy pinned notes seen as
//! laws, truths and todo through the resolver, and the cards seen as tickets.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::params;
use serde::Serialize;

use crate::error::Result;
use crate::laws::{self, Budget, LegacyKind, Tree};
use crate::state::{NoteStatus, State};
use crate::store::Store;
use crate::tickets::TicketState;

/// Folders of the account that are not retired, with their parent. A folder that only has
/// notes and was never declared is listed too, as the memory interface does.
pub fn live_spaces(state: &State, account: &str) -> BTreeMap<String, Option<String>> {
    let mut found: BTreeMap<String, Option<String>> = state
        .spaces
        .iter()
        .filter(|((owner, name), _)| owner == account && !state.is_retired(account, name))
        .map(|((_, name), space)| (name.clone(), space.parent.clone()))
        .collect();
    for note in state.notes.values() {
        if note.account == account
            && matches!(note.status, NoteStatus::Active | NoteStatus::Confirmed)
            && !state.is_retired(account, &note.space)
        {
            found.entry(note.space.clone()).or_insert(None);
        }
    }
    found
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct SpacesReport {
    pub live: usize,
    pub bots_before: usize,
    pub created: Vec<String>,
    /// Bots retired while their folder is live again: reported, never revived here.
    pub retired_bot_on_live_space: Vec<String>,
    /// Bots whose folder is gone or retired: kept with their history.
    pub orphan_bots: usize,
    pub settings_created: usize,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct LawsReport {
    pub general: Option<String>,
    pub spaces_with_own_items: usize,
    pub laws: usize,
    pub truths: usize,
    pub links: usize,
    pub exceptions: usize,
    pub legacy_instructions: usize,
    pub legacy_rules: usize,
    pub legacy_todo: usize,
    pub spaces_with_legacy: usize,
    /// Folders whose whole chain holds nothing at all (no item, no legacy note, no todo).
    pub spaces_with_empty_chain: usize,
    /// Folders whose chain holds legacy notes only: the bot reads them as they are.
    pub spaces_legacy_only: usize,
    pub spaces_multiple_todo: Vec<String>,
    pub spaces_over_budget: Vec<String>,
    /// Pinned notes with no known tag: not part of the chain.
    pub pinned_unclassified: usize,
    pub pinned_profile: usize,
    pub largest_legacy_tokens: usize,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct CardsReport {
    pub total: usize,
    pub retired: usize,
    /// Cards that appear as tickets in a live folder.
    pub visible_as_tickets: usize,
    /// Cards of a retired or unknown folder: kept, listed nowhere until the folder is back.
    pub in_other_spaces: usize,
    pub by_state: BTreeMap<String, usize>,
    pub with_metadata: usize,
    pub active_claims: usize,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub account: String,
    pub dry_run: bool,
    pub provider: String,
    pub events: usize,
    pub spaces: SpacesReport,
    pub laws: LawsReport,
    pub cards: CardsReport,
}

impl Store {
    fn event_count(&self) -> Result<usize> {
        Ok(self.conn.query_row("SELECT COUNT(*) FROM events", [], |row| row.get::<_, i64>(0))? as usize)
    }

    /// The lazy path: give every live folder without a bot its bot and default settings, retire
    /// a bot left live on a retired folder, and nothing else. Cheap enough to run before a read.
    /// Returns the number of bots created.
    pub fn bots_ensure_missing(&self, state: &State, account: &str, provider: &str, now: i64) -> Result<usize> {
        let spaces = live_spaces(state, account);
        let mut bots = self.bots_of(account)?;
        // A space retired by a version that left its bot live is repaired here.
        let stale: Vec<String> = bots
            .iter()
            .filter(|(space, bot)| bot.retired_at.is_none() && state.is_retired(account, space))
            .map(|(space, _)| space.clone())
            .collect();
        for space in &stale {
            crate::bots::lifecycle::retire_with_space(&self.conn, account, space, now)?;
        }
        if !stale.is_empty() {
            bots = self.bots_of(account)?;
        }
        let settings = self.bot_settings_of(account)?;
        let missing: Vec<&String> = spaces.keys().filter(|space| !bots.contains_key(*space)).collect();
        let unset: Vec<&String> = spaces
            .keys()
            .filter(|space| bots.get(*space).is_none_or(|bot| bot.retired_at.is_none()) && !settings.contains_key(*space))
            .collect();
        if missing.is_empty() && unset.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        for space in &missing {
            crate::bots::lifecycle::insert_bot(&tx, account, space, now)?;
        }
        for space in &unset {
            tx.execute(
                "INSERT OR IGNORE INTO bot_settings (account, space, provider, updated_at) VALUES (?1, ?2, ?3, ?4)",
                params![account, space, provider, now],
            )?;
        }
        tx.commit()?;
        Ok(missing.len())
    }

    /// Create the missing bots and their default settings. Idempotent; `dry_run` only reports.
    pub fn bots_bootstrap(
        &self,
        state: &State,
        account: &str,
        provider: &str,
        general: Option<&str>,
        dry_run: bool,
        now: i64,
    ) -> Result<Report> {
        let events_before = self.event_count()?;
        let spaces = live_spaces(state, account);
        let bots = self.bots_of(account)?;
        let mut report = Report { account: account.to_string(), dry_run, provider: provider.to_string(), ..Report::default() };
        report.spaces.live = spaces.len();
        report.spaces.bots_before = bots.values().filter(|bot| bot.retired_at.is_none()).count();
        report.spaces.orphan_bots = bots.keys().filter(|space| !spaces.contains_key(*space)).count();
        let settings = self.bot_settings_of(account)?;
        let mut missing_settings = Vec::new();
        for space in spaces.keys() {
            match bots.get(space) {
                None => report.spaces.created.push(space.clone()),
                Some(bot) if bot.retired_at.is_some() => report.spaces.retired_bot_on_live_space.push(space.clone()),
                Some(_) => {}
            }
            let will_have_bot = bots.get(space).is_none_or(|bot| bot.retired_at.is_none());
            if will_have_bot && !settings.contains_key(space) {
                missing_settings.push(space.clone());
            }
        }
        report.spaces.settings_created = missing_settings.len();
        if !dry_run {
            let tx = self.conn.unchecked_transaction()?;
            for space in &report.spaces.created {
                crate::bots::lifecycle::insert_bot(&tx, account, space, now)?;
            }
            for space in &missing_settings {
                tx.execute(
                    "INSERT OR IGNORE INTO bot_settings (account, space, provider, updated_at) VALUES (?1, ?2, ?3, ?4)",
                    params![account, space, provider, now],
                )?;
            }
            tx.commit()?;
        }
        report.laws = laws_report(state, account, &spaces, general);
        report.cards = self.cards_report(account, &spaces)?;
        report.events = self.event_count()?;
        debug_assert!(dry_run || report.events == events_before);
        if report.events != events_before {
            // The bootstrap never writes the journal; if it did, say so loudly.
            return Err(crate::error::Error::Invalid("bootstrap changed the journal".into()));
        }
        Ok(report)
    }

    /// Cards seen as tickets: how many appear, in which state, and what is left out.
    pub fn cards_report(&self, account: &str, spaces: &BTreeMap<String, Option<String>>) -> Result<CardsReport> {
        let mut report = CardsReport::default();
        let mut statement = self.conn.prepare(
            "SELECT c.space, c.state, c.blocked_reason IS NOT NULL, c.retired_reason IS NOT NULL, m.hold, m.card_id IS NOT NULL
             FROM cards c LEFT JOIN ticket_meta m ON m.card_id = c.id WHERE c.account = ?1",
        )?;
        let rows = statement.query_map(params![account], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
                row.get::<_, bool>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, bool>(5)?,
            ))
        })?;
        for row in rows {
            let (space, state, blocked, retired, hold, meta) = row?;
            report.total += 1;
            if retired {
                report.retired += 1;
                continue;
            }
            if meta {
                report.with_metadata += 1;
            }
            if spaces.contains_key(&space) {
                report.visible_as_tickets += 1;
                *report.by_state.entry(TicketState::of_card(&state, hold.as_deref(), blocked).as_str().to_string()).or_default() += 1;
            } else {
                report.in_other_spaces += 1;
            }
        }
        report.active_claims = self.conn.query_row(
            "SELECT COUNT(*) FROM card_claims WHERE account = ?1 AND expires_at > ?2",
            params![account, crate::store::now()],
            |row| row.get::<_, i64>(0),
        )? as usize;
        Ok(report)
    }
}

fn laws_report(state: &State, account: &str, spaces: &BTreeMap<String, Option<String>>, general: Option<&str>) -> LawsReport {
    let tree = Tree::new(spaces.clone(), general);
    let mut report = LawsReport { general: tree.general.clone(), ..LawsReport::default() };
    let mut with_notes = BTreeSet::new();
    for space in spaces.keys() {
        let held = laws::own(state, account, space);
        if !held.items.is_empty() || !held.links.is_empty() {
            report.spaces_with_own_items += 1;
        }
        report.laws += held.items.iter().filter(|item| item.kind == laws::ItemKind::Law).count();
        report.truths += held.items.iter().filter(|item| item.kind == laws::ItemKind::Truth).count();
        report.links += held.links.len();
        report.exceptions += held.exceptions.len();
        let effective = laws::effective(state, account, &tree, space, Budget::default());
        for note in effective.legacy.iter().chain(&effective.todo).filter(|note| note.space == *space) {
            with_notes.insert(space.clone());
            match note.kind {
                LegacyKind::Instructions => report.legacy_instructions += 1,
                LegacyKind::Rules => report.legacy_rules += 1,
                LegacyKind::Todo => report.legacy_todo += 1,
            }
            report.largest_legacy_tokens = report.largest_legacy_tokens.max(note.full_tokens);
        }
        let nothing = effective.laws.is_empty()
            && effective.truths.is_empty()
            && effective.legacy.is_empty()
            && effective.todo.is_empty()
            && effective.excepted.is_empty();
        if nothing {
            report.spaces_with_empty_chain += 1;
        } else if effective.laws.is_empty() && effective.truths.is_empty() {
            report.spaces_legacy_only += 1;
        }
        if effective.notices.iter().any(|notice| notice.code == "multiple_todo" && notice.space == *space) {
            report.spaces_multiple_todo.push(space.clone());
        }
        if effective.notices.iter().any(|notice| notice.code == "over_budget" || notice.code == "note_truncated") {
            report.spaces_over_budget.push(space.clone());
        }
    }
    report.spaces_with_legacy = with_notes.len();
    for note in state.notes.values() {
        let pinned = note.account == account && note.pinned && matches!(note.status, NoteStatus::Active | NoteStatus::Confirmed);
        if pinned && spaces.contains_key(&note.space) && laws::legacy_kind(&note.tags).is_none() {
            if note.tags.iter().any(|tag| tag.to_lowercase().starts_with("profil")) {
                report.pinned_profile += 1;
            } else {
                report.pinned_unclassified += 1;
            }
        }
    }
    report
}
