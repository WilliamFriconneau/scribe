// SPDX-License-Identifier: AGPL-3.0-only
//! Apple Health register: facts noted by assistants, waiting for the app to write them into
//! Apple Health. Contract: `docs/health-entries.md`.
//!
//! One row per entry in the base "Apple Health entries" of a space. An assistant adds, lists and
//! cancels entries with a memory key that can write the space. The app, signed in with a health
//! token carrying the `entries` right, lists them and reports what happened on the phone. The
//! server never writes into Apple Health and never infers a value, a unit, a date or a mood.
//!
//! An entry the person refused, cancelled or undid is never proposed again. A retired source
//! note is taken into account when the register is read: nothing is written during a read.

use super::ingest::{self, Context};
use super::model::{ENTRIES, ENTRY_COLUMNS};
use super::table::{Table, WriteError};
use super::{call_space, find_base, invalid, writable, Fail, DEFAULT_SPACE};
use arcula_core::{KeyAuth, NoteStatus, State};
use chrono::{DateTime, SecondsFormat, SubsecRound, Utc};
use serde_json::{json, Map, Value};

pub const STATUSES: [&str; 8] =
    ["proposed", "written", "refused", "failed", "cancelled", "undone", "delete_requested", "deleted"];
/// What the app may report.
const REPORTS: [&str; 5] = ["written", "refused", "failed", "undone", "deleted"];
/// Why Apple Health did not take an entry.
const REASONS: [&str; 6] =
    ["permission_denied", "unsupported_type", "invalid_value", "unit_mismatch", "health_unavailable", "unknown"];
/// Set by the server when the source note of an entry was retired.
const NOTE_RETIRED: &str = "note_retired";
const QUANTITY: &str = "HKQuantityTypeIdentifier";
const CATEGORY: &str = "HKCategoryTypeIdentifier";
const STATE_OF_MIND: &str = "HKStateOfMind";
const WORKOUT: &str = "HKWorkoutType";
const BLOOD_PRESSURE: &str = "HKCorrelationTypeIdentifierBloodPressure";
const FOOD: &str = "HKCorrelationTypeIdentifierFood";
const DIETARY: &str = "HKQuantityTypeIdentifierDietary";
/// These last: without an end there is nothing to write.
const NEEDS_END: [&str; 3] = [
    WORKOUT,
    "HKCategoryTypeIdentifierSleepAnalysis",
    "HKCategoryTypeIdentifierMindfulSession",
];
/// The symptom types of Apple Health, without their prefix. A symptom has one path, the symptom
/// table of the health space, which the app already reads: noting it here would write it twice.
const SYMPTOM_TYPES: [&str; 39] = [
    "AbdominalCramps", "Acne", "AppetiteChanges", "BladderIncontinence", "Bloating", "BreastPain",
    "ChestTightnessOrPain", "Chills", "Constipation", "Coughing", "Diarrhea", "Dizziness", "DrySkin",
    "Fainting", "Fatigue", "Fever", "GeneralizedBodyAche", "HairLoss", "Headache", "Heartburn",
    "HotFlashes", "LossOfSmell", "LossOfTaste", "LowerBackPain", "MemoryLapse", "MoodChanges", "Nausea",
    "NightSweats", "PelvicPain", "RapidPoundingOrFlutteringHeartbeat", "RunnyNose", "ShortnessOfBreath",
    "SinusCongestion", "SkippedHeartbeat", "SleepChanges", "SoreThroat", "VaginalDryness", "Vomiting",
    "Wheezing",
];
/// The HealthKit unit strings accepted. The list is closed: an app that builds a unit from a
/// string it does not know stops. Whether the unit fits the type is for the app to check
/// (`unit_mismatch`). A percentage is a fraction from 0 to 1.
pub const UNITS: [&str; 59] = [
    "g", "kg", "mg", "mcg", "lb", "oz", "st", "m", "cm", "mm", "km", "in", "ft", "yd", "mi", "L",
    "mL", "cL", "dL", "fl_oz_us", "fl_oz_imp", "cup_us", "cup_imp", "pt_us", "pt_imp", "mmHg", "kPa",
    "s", "ms", "min", "hr", "d", "kcal", "cal", "J", "kJ", "degC", "degF", "count", "count/min", "%",
    "IU", "dBASPL", "dBHL", "Hz", "W", "lux", "deg", "mcS", "mg/dL", "mmol<180.1558800000541>/L",
    "g/dL", "m/s", "km/hr", "mi/hr", "ml/(kg*min)", "kcal/(kg*hr)", "L/min", "Cal",
];

pub fn handles_tool(name: &str) -> bool {
    matches!(name, "health_entry_add" | "health_entry_list" | "health_entry_cancel" | "health_entry_state")
}

pub fn is_write(name: &str) -> bool {
    matches!(name, "health_entry_add" | "health_entry_cancel" | "health_entry_state")
}

/// Which of these tools a key may call: assistants add, list and cancel; the app lists and
/// reports, only with the `entries` right.
pub fn allowed(auth: &KeyAuth, name: &str) -> bool {
    if auth.scope == arcula_core::KeyScope::Health {
        auth.entries && auth.spaces.is_some() && matches!(name, "health_entry_list" | "health_entry_state")
    } else {
        matches!(name, "health_entry_add" | "health_entry_list" | "health_entry_cancel")
    }
}

// ---- tool descriptions -----------------------------------------------------------------------

fn list_tool() -> Value {
    json!({
        "name": "health_entry_list",
        "description": "Apple Health register: entries noted for Apple Health and what became of them, latest change first. status keeps some statuses, since keeps changes from an instant, limit 100.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "space": { "type": "string" }, "since": { "type": "string" },
                "status": { "type": "array", "items": { "type": "string", "enum": STATUSES } },
                "limit": { "type": "integer", "minimum": 1, "maximum": 500 }
            },
            "required": [],
            "additionalProperties": false
        }
    })
}

/// The tools of the keys that are not health keys.
pub fn agent_tools() -> Vec<Value> {
    let add = json!({
        "name": "health_entry_add",
        "description": "After you remember a health fact the person stated, add it here: their app offers to write it into Apple Health. Only what they said: never infer or convert a value, unit, date, time, severity or mood; ask, or add nothing. type is an Apple HealthKit identifier and value uses Apple names. Quantity: number + unit (kg, count/min, degC, mL, % as 0-1). HKCorrelationTypeIdentifierBloodPressure: one entry, value {systolic, diastolic}, unit mmHg. HKCorrelationTypeIdentifierFood: label = the food, value {HKQuantityTypeIdentifierDietary...: {value, unit}}. Category: case name as text (asleepCore, present). HKStateOfMind: {kind: momentaryEmotion or dailyMood, valence: -1 to 1, labels?, associations?}, only what was said; kind and valence are both required: ask the person for both, else add nothing. HKWorkoutType: {activity, kcal, distance_m}. start is a date or an ISO 8601 instant; end is needed for workout, sleep and mindful session. Symptoms go to the symptom table, not here. To correct, reuse the same id and type. Never re-propose a refused, cancelled or undone entry. It is in Apple Health only once its status is written. source_row_id: id of the noted row this entry covers entirely.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "space": { "type": "string" }, "id": { "type": "string" }, "type": { "type": "string" },
                "value": { "type": ["number", "string", "object"] }, "unit": { "type": "string" },
                "start": { "type": "string" }, "end": { "type": "string" }, "label": { "type": "string" },
                "note_id": { "type": "string" }, "source_row_id": { "type": "string" }
            },
            "required": [],
            "additionalProperties": false
        }
    });
    let cancel = json!({
        "name": "health_entry_cancel",
        "description": "Withdraw an Apple Health entry by id: a pending one is cancelled, one already written is marked to be deleted by the app.",
        "inputSchema": {
            "type": "object",
            "properties": { "space": { "type": "string" }, "id": { "type": "string" } },
            "required": ["id"],
            "additionalProperties": false
        }
    });
    vec![add, list_tool(), cancel]
}

/// The tools of a health token with the `entries` right.
pub fn app_tools() -> Vec<Value> {
    let state = json!({
        "name": "health_entry_state",
        "description": "Report what happened to an Apple Health entry on this device: status written, refused, failed (with reason), undone or deleted, for the version that was handled.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "space": { "type": "string" }, "id": { "type": "string" },
                "version": { "type": "integer", "minimum": 1 },
                "status": { "type": "string", "enum": REPORTS },
                "reason": {
                    "type": "object",
                    "properties": { "code": { "type": "string", "enum": REASONS }, "text": { "type": "string" } },
                    "required": ["code"],
                    "additionalProperties": false
                }
            },
            "required": ["id", "version", "status"],
            "additionalProperties": false
        }
    });
    vec![list_tool(), state]
}

// ---- entry -----------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    id: String,
    version: u64,
    health_type: String,
    value: Option<Value>,
    unit: Option<String>,
    start: String,
    end: Option<String>,
    label: Option<String>,
    note_id: Option<String>,
    /// The noted row this entry covers: the app does not copy that row a second time.
    source_row_id: Option<String>,
    author: String,
    created_at: String,
    status: String,
    reason_code: Option<String>,
    reason_text: Option<String>,
    changed_at: String,
    /// The version that is in Apple Health now, as far as the app said.
    written_version: Option<u64>,
}

impl Entry {
    fn from_row(row: &Map<String, Value>) -> Self {
        let text = |key: &str| row.get(key).and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_owned);
        let number = |key: &str| row.get(key).and_then(Value::as_u64);
        Self {
            id: text("id").unwrap_or_default(),
            version: number("version").unwrap_or(1),
            health_type: text("type").unwrap_or_default(),
            value: text("value").and_then(|value| serde_json::from_str(&value).ok()),
            unit: text("unit"),
            start: text("start").unwrap_or_default(),
            end: text("end"),
            label: text("label"),
            note_id: text("note_id"),
            source_row_id: text("source_row_id"),
            author: text("author").unwrap_or_default(),
            created_at: text("created_at").unwrap_or_default(),
            status: text("status").unwrap_or_default(),
            reason_code: text("reason_code"),
            reason_text: text("reason_text"),
            changed_at: text("changed_at").unwrap_or_default(),
            written_version: number("written_version"),
        }
    }

    fn row(&self) -> Map<String, Value> {
        let mut row = Map::new();
        row.insert("id".into(), self.id.clone().into());
        row.insert("version".into(), self.version.into());
        row.insert("type".into(), self.health_type.clone().into());
        if let Some(value) = &self.value {
            row.insert("value".into(), value.to_string().into());
        }
        let optional = [
            ("unit", &self.unit),
            ("end", &self.end),
            ("label", &self.label),
            ("note_id", &self.note_id),
            ("source_row_id", &self.source_row_id),
            ("reason_code", &self.reason_code),
            ("reason_text", &self.reason_text),
        ];
        for (name, value) in optional {
            if let Some(value) = value {
                row.insert(name.into(), value.clone().into());
            }
        }
        row.insert("start".into(), self.start.clone().into());
        row.insert("author".into(), self.author.clone().into());
        row.insert("created_at".into(), self.created_at.clone().into());
        row.insert("status".into(), self.status.clone().into());
        row.insert("changed_at".into(), self.changed_at.clone().into());
        if let Some(version) = self.written_version {
            row.insert("written_version".into(), version.into());
        }
        row
    }

    fn json(&self) -> Value {
        let reason = self.reason_code.as_ref().map(|code| json!({ "code": code, "text": self.reason_text }));
        json!({
            "id": self.id, "version": self.version, "type": self.health_type, "value": self.value,
            "unit": self.unit, "start": self.start, "end": self.until(), "label": self.label,
            "note_id": self.note_id, "source_row_id": self.source_row_id, "author": self.author, "status": self.status, "reason": reason,
            "created_at": self.created_at, "changed_at": self.changed_at,
            "written_version": self.written_version,
        })
    }

    /// The end, which is the start for what has no duration.
    fn until(&self) -> &str {
        self.end.as_deref().unwrap_or(&self.start)
    }

    /// The same fact: what an assistant would note twice. The label and the note may differ.
    fn same_fact(&self, other: &Self) -> bool {
        self.health_type == other.health_type
            && match (&self.value, &other.value) {
                (Some(a), Some(b)) => super::table::same(a, b),
                (a, b) => a == b,
            }
            && self.unit == other.unit
            && self.start == other.start
            && self.until() == other.until()
    }

    /// Nothing proposes this entry again.
    fn closed(&self) -> bool {
        matches!(self.status.as_str(), "refused" | "cancelled" | "undone" | "deleted" | "delete_requested")
    }

    /// Withdraws the entry: what is in Apple Health has to be deleted there, what is not is
    /// cancelled.
    fn withdraw(&mut self) {
        match self.status.as_str() {
            "undone" | "deleted" | "delete_requested" | "cancelled" => {}
            _ if self.written_version.is_some() => self.status = "delete_requested".into(),
            "proposed" | "failed" => self.status = "cancelled".into(),
            _ => {}
        }
    }
}

// ---- source note -----------------------------------------------------------------------------

/// When the source note was retired since the entry was made, if it was.
fn note_retired_at(state: &State, account: &str, note_id: &str, since: i64) -> Option<i64> {
    // A moved note has one copy per space it went through, the old ones retired.
    let copies: Vec<_> = state
        .spaces
        .keys()
        .filter(|(owner, _)| owner == account)
        .filter_map(|(_, space)| state.notes.get(&(account.to_owned(), space.clone(), note_id.to_owned())))
        .collect();
    if copies.iter().all(|note| note.status == NoteStatus::Retracted) {
        return copies.iter().map(|note| note.updated_at).max();
    }
    // A note retired then restored stays retired for the register.
    copies
        .iter()
        .flat_map(|note| note.history.iter())
        .filter(|version| version.status == NoteStatus::Retracted && version.at >= since)
        .map(|version| version.at)
        .max()
}

/// The entry as it stands: the stored row, corrected when its source note was retired.
fn effective(state: &State, account: &str, mut entry: Entry) -> Entry {
    let Some(note_id) = entry.note_id.as_deref() else { return entry };
    let since = parse_instant(&entry.created_at).map_or(0, |at| at.timestamp());
    let Some(retired) = note_retired_at(state, account, note_id, since) else { return entry };
    let before = entry.status.clone();
    entry.withdraw();
    if entry.status != before {
        entry.reason_code = Some(NOTE_RETIRED.into());
        entry.reason_text = None;
        if let Some(at) = DateTime::from_timestamp(retired, 999_000_000) {
            if parse_instant(&entry.changed_at).is_none_or(|changed| changed < at) {
                entry.changed_at = stamp(&at);
            }
        }
    }
    entry
}

// ---- values ----------------------------------------------------------------------------------

fn stamp(at: &DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn now_stamp() -> String {
    stamp(&Utc::now().trunc_subsecs(3))
}

fn parse_instant(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text).ok().map(|at| at.with_timezone(&Utc))
}

/// A date is kept as a date: the time of day was not said. An instant is stored in UTC.
fn when(text: &str, field: &str) -> Result<String, Fail> {
    if crate::civil::parse_date(text).is_some() {
        return Ok(text.to_owned());
    }
    parse_instant(text)
        .map(|at| at.to_rfc3339_opts(SecondsFormat::AutoSi, true))
        .ok_or_else(|| invalid(&format!("{field} must be a date YYYY-MM-DD or an ISO 8601 instant with its offset")))
}

/// Where a bound of a period falls, to compare a date with an instant.
fn seconds_of(text: &str, end_of_day: bool) -> i64 {
    match crate::civil::parse_date(text) {
        Some(days) => crate::civil::paris_day_start(days + i64::from(end_of_day)),
        None => parse_instant(text).map_or(0, |at| at.timestamp()),
    }
}

fn check_id(id: &str) -> Result<(), Fail> {
    if (1..=48).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
        Ok(())
    } else {
        Err(invalid("id is 1 to 48 characters of a-z, A-Z, 0-9 or - (a UUID fits)"))
    }
}

fn short(text: &str, field: &str, max: usize) -> Result<(), Fail> {
    if text.trim().is_empty() || text.chars().count() > max || text.chars().any(char::is_control) {
        return Err(invalid(&format!("{field} is 1 to {max} characters on one line")));
    }
    Ok(())
}

/// `name` after `prefix`, letters and digits only.
fn identifier(health_type: &str, prefix: &str) -> bool {
    health_type.strip_prefix(prefix).is_some_and(|name| {
        !name.is_empty() && name.len() <= 60 && name.bytes().all(|byte| byte.is_ascii_alphanumeric())
    })
}

fn check_type(health_type: &str) -> Result<(), Fail> {
    if health_type.strip_prefix(CATEGORY).is_some_and(|name| SYMPTOM_TYPES.contains(&name)) {
        return Err(invalid(
            "a symptom is not noted here: put it in the symptom table (health_ingest, kind symptom)",
        ));
    }
    if identifier(health_type, QUANTITY)
        || identifier(health_type, CATEGORY)
        || [STATE_OF_MIND, WORKOUT, BLOOD_PRESSURE, FOOD].contains(&health_type)
    {
        Ok(())
    } else {
        Err(invalid(
            "type is an Apple identifier: HKQuantityTypeIdentifier..., HKCategoryTypeIdentifier..., HKStateOfMind, HKWorkoutType, or the blood pressure or food correlation",
        ))
    }
}

/// The name of an Apple enumeration case, as written in Swift.
fn case_name(text: &str) -> bool {
    text.len() <= 40
        && text.bytes().next().is_some_and(|byte| byte.is_ascii_lowercase())
        && text.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn check_unit(unit: &str, number: &Value) -> Result<(), Fail> {
    if !UNITS.contains(&unit) {
        return Err(invalid(&format!("unit must be a HealthKit unit: {}", UNITS.join(" "))));
    }
    if unit == "%" && !number.as_f64().is_some_and(|number| (0.0..=1.0).contains(&number)) {
        return Err(invalid("a percentage is a fraction from 0 to 1"));
    }
    Ok(())
}

fn check_state_of_mind(value: &Map<String, Value>) -> Result<(), Fail> {
    // Apps cannot write a state of mind without its kind and valence.
    let missing: Vec<&str> =
        [("kind", "value.kind"), ("valence", "value.valence")].iter().filter(|(key, _)| !value.contains_key(*key)).map(|(_, name)| *name).collect();
    if !missing.is_empty() {
        let missing = missing.join(" and ");
        return Err(invalid(&format!("a state of mind needs {missing}: ask the person, or add nothing; never infer")));
    }
    for (key, item) in value {
        let good = match key.as_str() {
            "kind" => matches!(item.as_str(), Some("momentaryEmotion" | "dailyMood")),
            "valence" => item.as_f64().is_some_and(|number| (-1.0..=1.0).contains(&number)),
            "labels" | "associations" => item.as_array().is_some_and(|items| {
                (1..=20).contains(&items.len()) && items.iter().all(|word| word.as_str().is_some_and(case_name))
            }),
            _ => false,
        };
        if !good {
            return Err(invalid(&format!("value.{key} is not valid for a state of mind")));
        }
    }
    Ok(())
}

fn check_blood_pressure(value: &Map<String, Value>) -> bool {
    value.len() == 2 && ["systolic", "diastolic"].iter().all(|key| value.get(*key).is_some_and(Value::is_number))
}

fn check_food(value: &Map<String, Value>) -> Result<(), Fail> {
    if value.is_empty() {
        return Err(invalid("value of a food holds at least one nutrient"));
    }
    for (nutrient, amount) in value {
        let parts = amount.as_object().filter(|amount| amount.len() == 2);
        let number = parts.and_then(|amount| amount.get("value")).filter(|number| number.is_number());
        let unit = parts.and_then(|amount| amount.get("unit")).and_then(Value::as_str);
        let (true, Some(number), Some(unit)) = (identifier(nutrient, DIETARY), number, unit) else {
            return Err(invalid("a food value is {HKQuantityTypeIdentifierDietary...: {value, unit}}"));
        };
        check_unit(unit, number)?;
    }
    Ok(())
}

fn check_workout(value: &Map<String, Value>) -> bool {
    value.get("activity").and_then(Value::as_str).is_some_and(case_name)
        && value.iter().all(|(key, item)| match key.as_str() {
            "activity" => true,
            "kcal" | "distance_m" => item.as_f64().is_some_and(|number| number >= 0.0),
            _ => false,
        })
}

/// The value and the unit fit the type. Apple Health has the last word (`invalid_value`,
/// `unit_mismatch`): only the shape is checked here.
fn check_value(health_type: &str, value: Option<&Value>, unit: Option<&str>) -> Result<(), Fail> {
    if health_type.starts_with(QUANTITY) {
        let Some(number) = value.filter(|value| value.is_number()) else {
            return Err(invalid("a quantity needs a number in value"));
        };
        return check_unit(unit.ok_or_else(|| invalid("a quantity needs its unit"))?, number);
    }
    let object = value.and_then(Value::as_object);
    if health_type == BLOOD_PRESSURE {
        return if unit == Some("mmHg") && object.is_some_and(check_blood_pressure) {
            Ok(())
        } else {
            Err(invalid("blood pressure is value {systolic, diastolic} with unit mmHg"))
        };
    }
    if unit.is_some() {
        return Err(invalid("this type has no unit"));
    }
    if health_type.starts_with(CATEGORY) {
        return match value {
            None => Ok(()),
            Some(value) if value.as_str().is_some_and(case_name) => Ok(()),
            Some(_) => Err(invalid("value of a category is the Apple case name, such as asleepCore or present")),
        };
    }
    if health_type == STATE_OF_MIND {
        // No value at all is refused the same way, naming what is missing.
        return check_state_of_mind(object.unwrap_or(&Map::new()));
    }
    let Some(object) = object else {
        return Err(invalid("value of this type is an object"));
    };
    match health_type {
        FOOD => check_food(object),
        _ if check_workout(object) => Ok(()),
        _ => Err(invalid("value of a workout is {activity, kcal?, distance_m?}")),
    }
}

// ---- calls -----------------------------------------------------------------------------------

fn check_args(args: &Value, names: &[&str]) -> Result<(), Fail> {
    let object = args.as_object().ok_or_else(|| invalid("arguments must be an object"))?;
    if let Some(key) = object.keys().find(|key| !names.contains(&key.as_str())) {
        return Err(invalid(&format!("unknown field `{key}`")));
    }
    Ok(())
}

fn text_arg<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, Fail> {
    match args.get(key) {
        None => Ok(None),
        Some(value) => value.as_str().map(Some).ok_or_else(|| invalid(&format!("`{key}` must be a string"))),
    }
}

/// The spaces an app with the `entries` right is signed in to.
pub(crate) fn read_spaces(app: &crate::App, account: &str) -> Vec<String> {
    let aliases = crate::daily::aliases_of(app, account);
    let Ok(store) = app.store.lock() else { return Vec::new() };
    let spaces = store.oauth_entry_spaces(account).unwrap_or_default();
    spaces.iter().map(|space| crate::vaults::canonical(&aliases, space)).collect()
}

/// The space of a call: the one named, else the one the app reads, else the default health
/// space, else the only one the key can write. Every call needs a write grant on it.
fn space_of(auth: &KeyAuth, state: &State, args: &Value, read_by_app: &[String]) -> Result<String, Fail> {
    if auth.scope == arcula_core::KeyScope::Health {
        return call_space(auth, state, args);
    }
    if let Some(space) = text_arg(args, "space")? {
        writable(auth, state, space)?;
        return Ok(space.to_owned());
    }
    let mut spaces: Vec<&str> = state
        .spaces
        .keys()
        .filter(|(owner, _)| owner == &auth.account)
        .map(|(_, space)| space.as_str())
        .filter(|space| writable(auth, state, space).is_ok())
        .collect();
    spaces.sort_unstable();
    let read: Vec<&&str> = spaces.iter().filter(|space| read_by_app.iter().any(|read| read == *space)).collect();
    if let [only] = read.as_slice() {
        return Ok((**only).to_owned());
    }
    if spaces.contains(&DEFAULT_SPACE) {
        return Ok(DEFAULT_SPACE.to_owned());
    }
    match spaces.as_slice() {
        [only] => Ok((*only).to_owned()),
        [] => Err(("space_not_allowed", super::WRITE_REQUIRED.into())),
        _ => Err(invalid("space is required when several spaces fit")),
    }
}

/// Every entry of the register, retired rows of the base set apart.
fn load(state: &State, account: &str, space: &str) -> (Vec<Entry>, Vec<Entry>) {
    let Some(base) = find_base(state, account, space, ENTRIES) else { return (Vec::new(), Vec::new()) };
    let table = Table::from_base(base);
    let active = table.rows().map(|row| effective(state, account, Entry::from_row(&row))).collect();
    let retired = table.retired_rows().map(|row| Entry::from_row(&row)).collect();
    (active, retired)
}

/// The noted rows that entries of the register cover, whatever became of the entry: a refused
/// fact must not come back through the row it came from.
pub(super) fn covered_rows(state: &State, account: &str, space: &str) -> Vec<String> {
    let (active, retired) = load(state, account, space);
    active.into_iter().chain(retired).filter_map(|entry| entry.source_row_id).collect()
}

fn store_entry(ctx: &mut Context<'_>, entry: &Entry) -> Result<(), Fail> {
    let failed = |error: WriteError| match error {
        WriteError::Invalid(message) => ("invalid_argument", message),
        WriteError::Internal => ("internal_error", "Internal error".to_string()),
    };
    let mut table = ingest::ensure_table(ctx, ENTRIES, ENTRY_COLUMNS).map_err(failed)?;
    let row = entry.row();
    let id = entry.id.clone();
    table.upsert(
        move |row| row.get("id").and_then(Value::as_str) == Some(id.as_str()),
        move |_| row.clone(),
    );
    ingest::flush(ctx, Some(&mut table)).map_err(failed)
}

fn answer(space: &str, entry: &Entry, outcome: &str, reason: Option<&str>) -> Value {
    let mut out = json!({
        "space": space, "id": entry.id, "version": entry.version, "outcome": outcome,
        "applied": matches!(outcome, "created" | "updated"), "entry": entry.json(),
    });
    if let Some(reason) = reason {
        out["reason"] = reason.into();
    }
    out
}

const ADD_FIELDS: &[&str] =
    &["space", "id", "type", "value", "unit", "start", "end", "label", "note_id", "source_row_id"];

/// What the assistant says, over what is stored for the id.
fn asked(state: &State, auth: &KeyAuth, args: &Value, stored: Option<&Entry>) -> Result<Entry, Fail> {
    let id = match text_arg(args, "id")? {
        Some(id) => id.to_owned(),
        None => uuid::Uuid::new_v4().to_string(),
    };
    check_id(&id)?;
    let health_type = text_arg(args, "type")?
        .map(str::to_owned)
        .or_else(|| stored.map(|entry| entry.health_type.clone()))
        .ok_or_else(|| invalid("missing field `type`"))?;
    check_type(&health_type)?;
    if stored.is_some_and(|entry| entry.health_type != health_type) {
        return Err(invalid("type cannot change: cancel this entry and add another"));
    }
    let value = args.get("value").cloned().or_else(|| stored.and_then(|entry| entry.value.clone()));
    let unit = text_arg(args, "unit")?
        .map(str::to_owned)
        .or_else(|| stored.and_then(|entry| entry.unit.clone()));
    check_value(&health_type, value.as_ref(), unit.as_deref())?;
    let start = match text_arg(args, "start")? {
        Some(text) => when(text, "start")?,
        None => stored.map(|entry| entry.start.clone()).ok_or_else(|| invalid("missing field `start`"))?,
    };
    let end = match text_arg(args, "end")? {
        Some(text) => Some(when(text, "end")?),
        None => stored.and_then(|entry| entry.end.clone()),
    };
    if end.is_none() && NEEDS_END.contains(&health_type.as_str()) {
        return Err(invalid("this type needs its end"));
    }
    if end.as_deref().is_some_and(|end| seconds_of(end, true) < seconds_of(&start, false)) {
        return Err(invalid("end is before start"));
    }
    let label = text_arg(args, "label")?
        .map(str::to_owned)
        .or_else(|| stored.and_then(|entry| entry.label.clone()));
    if let Some(label) = &label {
        short(label, "label", 200)?;
    } else if health_type == FOOD {
        return Err(invalid("a food needs its label: what was eaten"));
    }
    let source_row_id = text_arg(args, "source_row_id")?
        .map(str::to_owned)
        .or_else(|| stored.and_then(|entry| entry.source_row_id.clone()));
    if let Some(row) = &source_row_id {
        short(row, "source_row_id", 200)?;
    }
    let note_id = match text_arg(args, "note_id")? {
        Some(wanted) => {
            let note = crate::compat::resolve(state, auth, wanted)?;
            if note.status == NoteStatus::Retracted {
                return Err(("note_not_active", note.id.clone()));
            }
            Some(note.id.clone())
        }
        None => stored.and_then(|entry| entry.note_id.clone()),
    };
    let now = now_stamp();
    Ok(Entry {
        id,
        version: 1,
        health_type,
        value,
        unit,
        start,
        end,
        label,
        note_id,
        source_row_id,
        author: auth.name.clone(),
        created_at: now.clone(),
        status: "proposed".into(),
        reason_code: None,
        reason_text: None,
        changed_at: now,
        written_version: None,
    })
}

fn add(ctx: &mut Context<'_>, auth: &KeyAuth, args: &Value) -> Result<Value, Fail> {
    check_args(args, ADD_FIELDS)?;
    let (entries, retired) = load(ctx.state, ctx.account, ctx.space);
    let id = text_arg(args, "id")?;
    let stored = id.and_then(|id| entries.iter().find(|entry| entry.id == id));
    if stored.is_none() {
        if let Some(gone) = id.and_then(|id| retired.iter().rev().find(|entry| entry.id == id)) {
            return Ok(answer(ctx.space, gone, "ignored", Some("retired")));
        }
    }
    if let Some(closed) = stored.filter(|entry| entry.closed()) {
        return Ok(answer(ctx.space, closed, "ignored", Some(&closed.status)));
    }
    let mut next = asked(ctx.state, auth, args, stored)?;
    let others = || entries.iter().filter(|entry| entry.id != next.id);
    // The same fact under another id: a refusal holds, and a retry adds nothing twice.
    if stored.is_none_or(|stored| !stored.same_fact(&next)) {
        if let Some(closed) = others().find(|entry| entry.closed() && entry.same_fact(&next)) {
            return Ok(answer(ctx.space, closed, "ignored", Some(&closed.status)));
        }
        if let Some(gone) = retired.iter().rev().find(|entry| entry.same_fact(&next)) {
            return Ok(answer(ctx.space, gone, "ignored", Some("retired")));
        }
        if let Some(open) = others().find(|entry| entry.same_fact(&next)) {
            return Ok(answer(ctx.space, open, "unchanged", None));
        }
    }
    let Some(stored) = stored else {
        store_entry(ctx, &next)?;
        return Ok(answer(ctx.space, &next, "created", None));
    };
    if stored.same_fact(&next)
        && stored.label == next.label
        && stored.note_id == next.note_id
        && stored.source_row_id == next.source_row_id
    {
        return Ok(answer(ctx.space, stored, "unchanged", None));
    }
    // A correction: a new version to accept, what is already in Apple Health stays known.
    next.version = stored.version + 1;
    next.created_at = stored.created_at.clone();
    next.written_version = stored.written_version;
    store_entry(ctx, &next)?;
    Ok(answer(ctx.space, &next, "updated", None))
}

fn cancel(ctx: &mut Context<'_>, args: &Value) -> Result<Value, Fail> {
    check_args(args, &["space", "id"])?;
    let id = text_arg(args, "id")?.ok_or_else(|| invalid("missing field `id`"))?;
    let (entries, _) = load(ctx.state, ctx.account, ctx.space);
    let mut entry = entries
        .into_iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| invalid("no entry with this id"))?;
    let before = entry.status.clone();
    entry.withdraw();
    if entry.status == before {
        return Ok(answer(ctx.space, &entry, "unchanged", Some(&before)));
    }
    entry.reason_code = None;
    entry.reason_text = None;
    entry.changed_at = now_stamp();
    store_entry(ctx, &entry)?;
    Ok(answer(ctx.space, &entry, "updated", None))
}

/// What the app says happened, applied to the entry. `None`: the report does not apply.
fn report(current: &Entry, version: u64, status: &str, reason: Option<(String, Option<String>)>) -> Option<Entry> {
    let mut next = current.clone();
    let latest = version == current.version;
    // The version the report talks about is the one in Apple Health.
    let in_health = current.written_version == Some(version);
    match status {
        "written" => {
            // A removed sample stays removed: an older report replayed does not bring it back.
            if matches!(current.status.as_str(), "undone" | "deleted") {
                return None;
            }
            next.written_version = Some(current.written_version.unwrap_or(0).max(version));
            match current.status.as_str() {
                "cancelled" => next.status = "delete_requested".into(),
                "proposed" | "failed" | "refused" if latest => {
                    next.status = "written".into();
                    next.reason_code = None;
                    next.reason_text = None;
                }
                _ => {}
            }
        }
        "refused" | "failed" => {
            let open = matches!(current.status.as_str(), "proposed" | "failed");
            let deletion_failed = status == "failed" && current.status == "delete_requested";
            if !(latest && (open || deletion_failed)) {
                return (latest && current.status == status).then_some(next);
            }
            if !deletion_failed {
                next.status = status.into();
            }
            let (code, text) = reason.unzip();
            next.reason_code = code;
            next.reason_text = text.flatten();
        }
        _ => {
            // undone or deleted: the sample is gone from Apple Health.
            if matches!(current.status.as_str(), "undone" | "deleted") {
                return Some(next);
            }
            match current.status.as_str() {
                "written" if latest || in_health => next.status = status.into(),
                "delete_requested" if latest || in_health => next.status = "deleted".into(),
                _ if in_health => {}
                _ => return None,
            }
            next.written_version = None;
            if next.status != current.status {
                next.reason_code = None;
                next.reason_text = None;
            }
        }
    }
    Some(next)
}

fn report_state(ctx: &mut Context<'_>, args: &Value) -> Result<Value, Fail> {
    check_args(args, &["space", "id", "version", "status", "reason"])?;
    let id = text_arg(args, "id")?.ok_or_else(|| invalid("missing field `id`"))?;
    let version = args
        .get("version")
        .and_then(Value::as_u64)
        .filter(|version| *version >= 1)
        .ok_or_else(|| invalid("version must be a whole number from 1"))?;
    let status = text_arg(args, "status")?
        .filter(|status| REPORTS.contains(status))
        .ok_or_else(|| invalid(&format!("status must be one of: {}", REPORTS.join(", "))))?;
    let reason = match args.get("reason") {
        None => None,
        Some(reason) => {
            check_args(reason, &["code", "text"])?;
            let code = text_arg(reason, "code")?
                .filter(|code| REASONS.contains(code))
                .ok_or_else(|| invalid(&format!("reason.code must be one of: {}", REASONS.join(", "))))?;
            let text = text_arg(reason, "text")?;
            if let Some(text) = text {
                short(text, "reason.text", 200)?;
            }
            Some((code.to_owned(), text.map(str::to_owned)))
        }
    };
    if status == "failed" && reason.is_none() {
        return Err(invalid("a failed entry needs its reason"));
    }
    let (entries, _) = load(ctx.state, ctx.account, ctx.space);
    let current = entries
        .into_iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| invalid("no entry with this id"))?;
    if version > current.version {
        return Err(invalid("this version does not exist"));
    }
    let stale = (version < current.version).then_some("stale_version");
    let Some(mut next) = report(&current, version, status, reason) else {
        return Ok(answer(ctx.space, &current, "ignored", stale.or(Some(&current.status))));
    };
    if next == current {
        return Ok(answer(ctx.space, &current, "unchanged", stale));
    }
    next.changed_at = now_stamp();
    store_entry(ctx, &next)?;
    Ok(answer(ctx.space, &next, "updated", stale))
}

fn list(state: &State, account: &str, space: &str, args: &Value) -> Result<Value, Fail> {
    check_args(args, &["space", "since", "status", "limit"])?;
    let since = match text_arg(args, "since")? {
        Some(text) => Some(match crate::civil::parse_date(text) {
            Some(days) => crate::civil::paris_day_start(days) * 1000,
            None => parse_instant(text)
                .ok_or_else(|| invalid("since must be a date YYYY-MM-DD or an ISO 8601 instant"))?
                .timestamp_millis(),
        }),
        None => None,
    };
    let wanted: Option<Vec<&str>> = match args.get("status") {
        None => None,
        Some(value) => Some(
            value
                .as_array()
                .and_then(|items| {
                    items.iter().map(|item| item.as_str().filter(|status| STATUSES.contains(status))).collect()
                })
                .ok_or_else(|| invalid(&format!("status must be a list of: {}", STATUSES.join(", "))))?,
        ),
    };
    let limit = match args.get("limit") {
        None => 100,
        Some(value) => value
            .as_u64()
            .filter(|limit| (1..=500).contains(limit))
            .ok_or_else(|| invalid("limit must be an integer from 1 to 500"))?,
    } as usize;
    let (mut entries, _) = load(state, account, space);
    let changed = |entry: &Entry| parse_instant(&entry.changed_at).map_or(0, |at| at.timestamp_millis());
    entries.retain(|entry| {
        wanted.as_ref().is_none_or(|wanted| wanted.contains(&entry.status.as_str()))
            && since.is_none_or(|since| changed(entry) >= since)
    });
    entries.sort_by(|a, b| (changed(b), &b.id).cmp(&(changed(a), &a.id)));
    let total = entries.len();
    entries.truncate(limit);
    Ok(json!({ "space": space, "total": total, "items": entries.iter().map(Entry::json).collect::<Vec<_>>() }))
}

pub fn call(app: &crate::App, auth: &KeyAuth, name: &str, args: &Value) -> Result<Value, Fail> {
    if !args.is_object() {
        return Err(invalid("arguments must be an object"));
    }
    // Read before the memory is held.
    let read_by_app = match args.get("space") {
        None if auth.scope != arcula_core::KeyScope::Health => read_spaces(app, &auth.account),
        _ => Vec::new(),
    };
    let mut store = app
        .memory(&auth.account)
        .ok_or(("store_unavailable", "store busy".to_string()))?;
    let state = store.state().map_err(|_| ("internal_error", "Internal error".to_string()))?;
    let space = space_of(auth, &state, args, &read_by_app)?;
    if name == "health_entry_list" {
        return list(&state, &auth.account, &space, args);
    }
    let mut ctx = Context {
        store: &mut store,
        state: &state,
        account: &auth.account,
        space: &space,
        source: "entries",
        author: &auth.name,
    };
    match name {
        "health_entry_add" => add(&mut ctx, auth, args),
        "health_entry_cancel" => cancel(&mut ctx, args),
        _ => report_state(&mut ctx, args),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(status: &str, version: u64, written: Option<u64>) -> Entry {
        Entry {
            id: "e1".into(),
            version,
            health_type: "HKQuantityTypeIdentifierBodyMass".into(),
            value: Some(json!(70.5)),
            unit: Some("kg".into()),
            start: "2026-01-05".into(),
            end: None,
            label: None,
            note_id: None,
            source_row_id: None,
            author: "assistant".into(),
            created_at: "2026-01-05T08:00:00.000Z".into(),
            status: status.into(),
            reason_code: None,
            reason_text: None,
            changed_at: "2026-01-05T08:00:00.000Z".into(),
            written_version: written,
        }
    }

    fn after(status: &str, version: u64, written: Option<u64>, said: (u64, &str)) -> Option<(String, Option<u64>)> {
        let reason = matches!(said.1, "failed").then(|| ("unknown".to_string(), None));
        report(&entry(status, version, written), said.0, said.1, reason).map(|e| (e.status, e.written_version))
    }

    fn is(status: &str, written: Option<u64>) -> Option<(String, Option<u64>)> {
        Some((status.into(), written))
    }

    #[test]
    fn the_app_reports_move_an_entry_forward_only() {
        assert_eq!(after("proposed", 1, None, (1, "written")), is("written", Some(1)));
        assert_eq!(after("proposed", 1, None, (1, "refused")), is("refused", None));
        assert_eq!(after("proposed", 1, None, (1, "failed")), is("failed", None));
        assert_eq!(after("failed", 1, None, (1, "written")), is("written", Some(1)));
        assert_eq!(after("written", 1, Some(1), (1, "undone")), is("undone", None));
        assert_eq!(after("written", 1, Some(1), (1, "deleted")), is("deleted", None));
        assert_eq!(after("delete_requested", 1, Some(1), (1, "deleted")), is("deleted", None));
        assert_eq!(after("delete_requested", 1, Some(1), (1, "failed")), is("delete_requested", Some(1)));
        assert_eq!(after("delete_requested", 2, Some(1), (1, "deleted")), is("deleted", None));
        // Cancelled while the app was writing it: it has to be removed.
        assert_eq!(after("cancelled", 1, None, (1, "written")), is("delete_requested", Some(1)));
        // Replayed or late reports change nothing.
        assert_eq!(after("undone", 1, None, (1, "written")), None);
        assert_eq!(after("deleted", 1, None, (1, "written")), None);
        assert_eq!(after("written", 1, Some(1), (1, "refused")), None);
        assert_eq!(after("cancelled", 1, None, (1, "refused")), None);
        assert_eq!(after("refused", 1, None, (1, "refused")), is("refused", None));
        assert_eq!(after("proposed", 1, None, (1, "undone")), None);
    }

    #[test]
    fn a_late_report_on_an_older_version_keeps_what_is_in_health() {
        assert_eq!(after("proposed", 2, None, (1, "written")), is("proposed", Some(1)));
        assert_eq!(after("cancelled", 2, None, (1, "written")), is("delete_requested", Some(1)));
        assert_eq!(after("proposed", 2, Some(1), (1, "undone")), is("proposed", None));
        assert_eq!(after("refused", 2, Some(1), (1, "deleted")), is("refused", None));
        assert_eq!(after("proposed", 2, None, (1, "refused")), None);
    }

    #[test]
    fn withdrawing_asks_for_a_deletion_only_for_what_is_in_health() {
        for (status, written, expected) in [
            ("proposed", None, "cancelled"),
            ("failed", None, "cancelled"),
            ("proposed", Some(1), "delete_requested"),
            ("written", Some(1), "delete_requested"),
            ("refused", Some(1), "delete_requested"),
            ("refused", None, "refused"),
            ("undone", None, "undone"),
        ] {
            let mut entry = entry(status, 2, written);
            entry.withdraw();
            assert_eq!(entry.status, expected, "{status} {written:?}");
        }
    }

    #[test]
    fn a_value_fits_its_type_and_nothing_is_completed() {
        let check = |health_type: &str, value: Value, unit: Option<&str>| {
            let value = (!value.is_null()).then_some(value);
            check_value(health_type, value.as_ref(), unit).is_ok()
        };
        let mass = "HKQuantityTypeIdentifierBodyMass";
        assert!(check(mass, json!(70), Some("kg")));
        assert!(!check(mass, json!(70), None));
        assert!(!check(mass, json!(70), Some("kilos")));
        assert!(!check(mass, json!("70"), Some("kg")));
        assert!(!check(mass, Value::Null, Some("kg")));
        let saturation = "HKQuantityTypeIdentifierOxygenSaturation";
        assert!(check(saturation, json!(0.97), Some("%")));
        assert!(!check(saturation, json!(97), Some("%")));
        let sleep = "HKCategoryTypeIdentifierSleepAnalysis";
        assert!(check(sleep, json!("asleepCore"), None));
        assert!(check(sleep, Value::Null, None));
        assert!(!check(sleep, json!(2), None));
        assert!(!check(sleep, json!("deep sleep"), None));
        assert!(!check(sleep, json!("asleepCore"), Some("min")));
        assert!(check(BLOOD_PRESSURE, json!({ "systolic": 120, "diastolic": 80 }), Some("mmHg")));
        assert!(!check(BLOOD_PRESSURE, json!({ "systolic": 120 }), Some("mmHg")));
        assert!(!check(BLOOD_PRESSURE, json!({ "systolic": 120, "diastolic": 80 }), None));
        let food = json!({ "HKQuantityTypeIdentifierDietaryEnergyConsumed": { "value": 90, "unit": "kcal" } });
        assert!(check(FOOD, food, None));
        assert!(!check(FOOD, json!({ "HKQuantityTypeIdentifierBodyMass": { "value": 90, "unit": "kg" } }), None));
        assert!(!check(FOOD, json!({}), None));
        let said = json!({ "kind": "momentaryEmotion", "valence": -0.4 });
        assert!(check(STATE_OF_MIND, said.clone(), None));
        let detailed = json!({ "kind": "dailyMood", "valence": 1, "labels": ["anxious"], "associations": ["work"] });
        assert!(check(STATE_OF_MIND, detailed, None));
        assert!(!check(STATE_OF_MIND, said, Some("count")));
        assert!(!check(STATE_OF_MIND, json!({ "kind": "momentaryEmotion", "valence": 2 }), None));
        assert!(!check(STATE_OF_MIND, json!({ "kind": "mood", "valence": 0 }), None));
        assert!(!check(STATE_OF_MIND, json!({ "kind": "dailyMood", "valence": Value::Null }), None));
        assert!(!check(STATE_OF_MIND, json!({ "kind": "dailyMood", "valence": 0, "score": 1 }), None));
        let refusal = |value: Value| check_value(STATE_OF_MIND, Some(&value), None).unwrap_err().1;
        let both = "needs value.kind and value.valence";
        assert!(refusal(json!({ "labels": ["anxious"] })).contains(both));
        assert!(refusal(json!({})).contains(both));
        assert!(refusal(json!("anxious")).contains(both));
        assert!(check_value(STATE_OF_MIND, None, None).unwrap_err().1.contains(both));
        let no_kind = refusal(json!({ "valence": 0.5 }));
        assert!(no_kind.contains("needs value.kind:"), "{no_kind}");
        let no_valence = refusal(json!({ "kind": "dailyMood", "labels": ["calm"] }));
        assert!(no_valence.contains("needs value.valence:"), "{no_valence}");
        assert!(check(WORKOUT, json!({ "activity": "running", "distance_m": 5000 }), None));
        assert!(!check(WORKOUT, json!("running"), None));
        assert!(!check(WORKOUT, json!({ "kcal": 200 }), None));
        assert!(check_type("HKQuantityTypeIdentifierHeartRate").is_ok());
        assert!(check_type("HKQuantityTypeIdentifier").is_err());
        assert!(check_type("weight").is_err());
        assert!(check_type("HKCategoryTypeIdentifierHeadache").is_err());
    }

    #[test]
    fn a_row_gives_its_entry_back() {
        let mut full = entry("failed", 3, Some(2));
        full.end = Some("2026-01-06".into());
        full.label = Some("weighed".into());
        full.note_id = Some("abc".into());
        full.source_row_id = Some("row".into());
        full.reason_code = Some("unit_mismatch".into());
        full.reason_text = Some("kg expected".into());
        assert_eq!(Entry::from_row(&full.row()), full);
        for (column, _, _) in ENTRY_COLUMNS {
            assert!(full.row().contains_key(*column), "{column}");
        }
        assert_eq!(full.row().len(), ENTRY_COLUMNS.len());
    }

    #[test]
    fn a_date_stays_a_date_and_an_instant_goes_to_utc() {
        assert_eq!(when("2026-01-05", "start").unwrap(), "2026-01-05");
        assert_eq!(when("2026-01-05T09:00:00+01:00", "start").unwrap(), "2026-01-05T08:00:00Z");
        assert!(when("2026-01-05T09:00:00", "start").is_err());
        assert!(when("yesterday", "start").is_err());
    }
}
