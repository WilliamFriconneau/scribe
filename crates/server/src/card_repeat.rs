// SPDX-License-Identifier: AGPL-3.0-only
//! Recurring tasks: when a card marked "every day", "every week" or
//! "every month" reaches "done", the next one is created with the same instruction and an
//! advanced deadline. Nothing comes back by itself if the person removes the repeat: it is
//! their decision. No other card is touched, no one else's data is read.

use arcula_core::{NewCard, Store};

use crate::civil::{civil_from_days, days_from_civil, format_date, parse_date, paris_today};

/// The three known rates, written as is in the database and in the tools.
pub(crate) const REPEATS: [&str; 3] = ["day", "week", "month"];

/// The name carried by the history of a card born from a repeat.
pub(crate) const ACTOR: &str = "répétition";

pub(crate) fn valid(repeat: &str) -> bool {
    REPEATS.contains(&repeat)
}

/// The first due date of the next period, never in the past: a task from last week
/// comes back tomorrow, not the day before yesterday.
pub(crate) fn next_due(due: Option<&str>, repeat: &str, today: i64) -> String {
    let start = due.and_then(parse_date).unwrap_or(today);
    let mut next = advance(start, repeat);
    // A very late card does not produce a very old due date.
    for _ in 0..400 {
        if next > today {
            break;
        }
        next = advance(next, repeat);
    }
    format_date(next)
}

/// A date advanced by one day, one week or one calendar month (January 31 becomes
/// February 28 or 29, never March 3).
fn advance(days: i64, repeat: &str) -> i64 {
    match repeat {
        "month" => {
            let (year, month, day) = civil_from_days(days);
            let (next_year, next_month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
            let (after_year, after_month) = if next_month == 12 {
                (next_year + 1, 1)
            } else {
                (next_year, next_month + 1)
            };
            // Length of the target month: from the 1st of this month to the 1st of the next.
            let length = days_from_civil(after_year, after_month, 1) - days_from_civil(next_year, next_month, 1);
            days_from_civil(next_year, next_month, day.min(length))
        }
        "week" => days + 7,
        _ => days + 1,
    }
}

/// Creates the next card if this one repeats; returns its identifier and its new due date.
/// A card without repeat, or removed in the meantime, creates nothing.
pub(crate) fn after_done(store: &Store, account: &str, id: &str, now: i64) -> Option<(String, String)> {
    let card = store.card(account, id, now).ok().flatten()?;
    let repeat = card.repeats.as_deref().filter(|repeat| valid(repeat))?;
    let due = next_due(card.due.as_deref(), repeat, paris_today(now));
    let new = NewCard {
        space: &card.space,
        title: &card.title,
        body: &card.body,
        priority: card.priority,
        due: Some(&due),
        repeats: Some(repeat),
    };
    let ids = store.card_add_many(account, &[(new, Vec::new())], ACTOR, now).ok()?;
    ids.into_iter().next().map(|created| (created, due))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> i64 {
        parse_date(text).expect("date d'essai")
    }

    #[test]
    fn a_week_adds_seven_days_and_a_day_adds_one() {
        let today = day("2026-12-25");
        assert_eq!(next_due(Some("2027-01-04"), "week", today), "2027-01-11");
        assert_eq!(next_due(Some("2026-12-25"), "day", today), "2026-12-26");
    }

    #[test]
    fn a_month_keeps_the_day_and_stops_at_the_end_of_a_shorter_month() {
        let today = day("2027-01-31");
        assert_eq!(next_due(Some("2027-01-31"), "month", today), "2027-02-28");
        let leap = day("2028-01-31");
        assert_eq!(next_due(Some("2028-01-31"), "month", leap), "2028-02-29");
        let march = day("2027-01-15");
        assert_eq!(next_due(Some("2027-01-15"), "month", march), "2027-02-15");
    }

    #[test]
    fn a_late_task_comes_back_after_today_never_in_the_past() {
        let today = day("2026-12-25");
        assert_eq!(next_due(Some("2026-12-15"), "day", today), "2026-12-26");
        assert_eq!(next_due(Some("2026-11-01"), "week", today), "2026-12-27");
    }

    #[test]
    fn a_task_without_a_date_starts_from_today() {
        let today = day("2026-12-25");
        assert_eq!(next_due(None, "day", today), "2026-12-26");
        assert_eq!(next_due(None, "month", today), "2027-01-25");
    }

    #[test]
    fn only_the_three_known_rhythms_are_accepted() {
        assert!(valid("day") && valid("week") && valid("month"));
        assert!(!valid("hour") && !valid("") && !valid("Day"));
    }
}
