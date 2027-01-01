// SPDX-License-Identifier: AGPL-3.0-only
//! What a data table accepts: names, columns, values and capture times. One definition for the
//! write path of the core and for the current server.

use std::collections::HashSet;

use serde_json::{Map, Value};

use crate::state::BaseColumn;

const MAX_VALUES_BYTES: usize = 20_000;
const MAX_COLUMNS: usize = 40;
const RESERVED_COLUMNS: [&str; 2] = ["id", "at"];

fn expected(kind: &str) -> &'static str {
    match kind {
        "number" => "a finite number",
        "integer" => "an integer",
        "bool" => "a bool (true or false)",
        "date" => "a date (YYYY-MM-DD)",
        _ => "text",
    }
}

fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 10
        || !bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
    {
        return false;
    }
    let number = |digits: &[u8]| digits.iter().fold(0, |total, digit| total * 10 + u32::from(digit - b'0'));
    let (year, month, day) = (number(&bytes[..4]), number(&bytes[5..7]), number(&bytes[8..]));
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

pub fn column<'a>(columns: &'a [BaseColumn], name: &str) -> Result<&'a BaseColumn, String> {
    columns
        .iter()
        .find(|column| column.name == name)
        .ok_or_else(|| format!("Unknown column \"{name}\""))
}

pub fn check_value(column: &BaseColumn, value: &Value) -> Result<(), String> {
    let valid = match column.kind.as_str() {
        "number" => value.as_f64().is_some_and(f64::is_finite),
        "integer" => value.as_i64().is_some(),
        "bool" => value.is_boolean(),
        "date" => value.as_str().is_some_and(is_date),
        _ => value.is_string(),
    };
    if valid {
        Ok(())
    } else {
        Err(format!("Column \"{}\" expects {}", column.name, expected(&column.kind)))
    }
}

/// The values of a row without its nulls, checked against the columns.
pub fn check_values(columns: &[BaseColumn], values: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let mut kept = Map::new();
    for (name, value) in values {
        let column = column(columns, name)?;
        if !value.is_null() {
            check_value(column, value)?;
            kept.insert(name.clone(), value.clone());
        }
    }
    if let Some(missing) = columns.iter().find(|column| column.required && !kept.contains_key(&column.name)) {
        return Err(format!(
            "Column \"{}\" is required and expects {}",
            missing.name,
            expected(&missing.kind)
        ));
    }
    if kept.is_empty() {
        return Err("A row needs at least one value".into());
    }
    if serde_json::to_string(&kept).map_or(0, |json| json.len()) > MAX_VALUES_BYTES {
        return Err("The values of a row cannot exceed 20,000 bytes".into());
    }
    Ok(kept)
}

/// The capture time of a row: `now` when none is given, never more than five minutes ahead.
pub fn check_time(at: Option<i64>, now: i64) -> Result<i64, String> {
    let at = at.unwrap_or(now);
    if at > now.saturating_add(300) {
        return Err("Capture time cannot be more than five minutes in the future".into());
    }
    Ok(at)
}

pub fn check_name(what: &str, name: &str, max: usize) -> Result<(), String> {
    if !(1..=max).contains(&name.chars().count()) || name.chars().any(char::is_control) {
        return Err(format!("A {what} name must be 1 to {max} characters without control characters"));
    }
    Ok(())
}

/// Names that differ only by case are the same name.
pub fn fold(name: &str) -> String {
    name.chars().flat_map(char::to_lowercase).collect()
}

pub fn check_columns(columns: &[BaseColumn]) -> Result<(), String> {
    if !(1..=MAX_COLUMNS).contains(&columns.len()) {
        return Err("A base needs 1 to 40 columns".into());
    }
    let mut taken: HashSet<String> = RESERVED_COLUMNS.iter().map(|name| fold(name)).collect();
    for column in columns {
        check_name("column", &column.name, 40)?;
        if !taken.insert(fold(&column.name)) {
            return Err(format!("Column name \"{}\" is already used or reserved", column.name));
        }
    }
    Ok(())
}
