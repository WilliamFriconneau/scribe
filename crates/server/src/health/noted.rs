// SPDX-License-Identifier: AGPL-3.0-only
//! Read tools of a health key for what was noted in the memory and may be copied into a health
//! app: moods, measurements, workouts and food. Entries that came from a health app or a device
//! export are never returned, so that they cannot be written back where they came from.

use std::collections::BTreeMap;

use arcula_core::{Base, BaseRow, KeyAuth};
use serde_json::{json, Map, Value};

use super::{call_space, check_object, fields, find_base, invalid, legacy, model, Fail};
use crate::App;

pub const NAMES: [&str; 4] = ["health_moods", "health_measures", "health_workouts", "health_food"];

/// The food log: one row per day, the totals of what was eaten.
const FOOD_LOG: &str = "Registre alimentaire";
/// Numeric columns of the food log that are not nutrients.
const NOT_NUTRIENTS: [&str; 3] = ["poids_kg", "proteines_g_kg", "nb_prises"];
const MAIN_NUTRIENTS: [&str; 4] = ["kcal", "proteines_g", "glucides_g", "lipides_g"];

/// Sources that are a health app or a device export (prefixes).
const DEVICE_SOURCES: [&str; 3] = ["apple", "kalios", "open-wearables"];

pub fn tools() -> Vec<Value> {
    let tool = |name: &str, what: &str| {
        json!({
            "name": name,
            "description": format!("{what} Jamais les lignes venues d'Apple Health ou d'un appareil. id reste le même après une correction, modified (secondes Unix) augmente. since (AAAA-MM-JJ), limit 1 à 200 (50 par défaut), du plus récent au plus ancien. Lecture seule ; space est facultatif quand la clé n'a qu'un espace."),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "space": { "type": "string" }, "since": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                },
                "required": [],
                "additionalProperties": false
            }
        })
    };
    vec![
        tool("health_moods", "Lit les humeurs notées : id, date, heure (locale, HH:MM), type, valence (1 à 7), valence_apple (-1 à 1), emotions_apple, associations_apple, source."),
        tool("health_measures", "Lit les mesures du jour notées : id, date, source, values (colonnes chiffrées de la journée)."),
        tool("health_workouts", "Lit les séances notées : id, date, heure_debut, heure_fin, type, duree_min, distance_km, kcal, fc_moy, fc_max, source, series (carnet d'entraînement seulement)."),
        tool("health_food", "Lit l'alimentation notée, totaux du jour : id, date, heure, libelle, kcal, proteines_g, glucides_g, lipides_g et autres nutriments notés, source."),
    ]
}

fn from_device(source: &str) -> bool {
    let source = source.trim().to_lowercase();
    DEVICE_SOURCES.iter().any(|prefix| source.starts_with(prefix))
}

fn text<'a>(row: &'a BaseRow, name: &str) -> &'a str {
    row.values.get(name).and_then(Value::as_str).unwrap_or("")
}

fn value(row: &BaseRow, name: &str) -> Value {
    row.values.get(name).cloned().unwrap_or(Value::Null)
}

/// The id of the first version of a row: it stays the same when the row is corrected.
fn first_id<'a>(base: &'a Base, row: &'a BaseRow) -> &'a str {
    let mut first = row;
    while let Some(previous) = first.replaces.as_deref().and_then(|id| base.row_by_id(id)) {
        first = previous;
    }
    &first.id
}

/// The active rows that were noted, not imported from a device.
fn noted(base: &Base) -> impl Iterator<Item = &BaseRow> + '_ {
    base.active_rows().filter(|row| !from_device(text(row, "source")))
}

fn moods(base: &Base) -> Vec<Value> {
    noted(base)
        .map(|row| {
            let mut item = Map::new();
            item.insert("id".into(), first_id(base, row).into());
            item.insert("modified".into(), row.created_at.into());
            item.insert("valence".into(), value(row, "valence"));
            for name in ["date", "heure", "type", "valence_apple", "emotions_apple", "associations_apple", "source"] {
                item.insert(name.into(), text(row, name).into());
            }
            Value::Object(item)
        })
        .collect()
}

fn measures(base: &Base) -> Vec<Value> {
    noted(base)
        .filter_map(|row| {
            let values: Map<String, Value> = row
                .values
                .iter()
                .filter(|(_, value)| value.is_number())
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            (!values.is_empty()).then(|| {
                json!({ "id": first_id(base, row), "modified": row.created_at,
                        "date": text(row, "date"), "source": text(row, "source"), "values": values })
            })
        })
        .collect()
}

const WORKOUT_NUMBERS: [&str; 5] = ["duree_min", "distance_km", "kcal", "fc_moy", "fc_max"];

fn activities(base: &Base) -> Vec<Value> {
    noted(base)
        .map(|row| {
            let mut item = json!({
                "id": first_id(base, row), "modified": row.created_at, "date": text(row, "date"),
                "heure_debut": text(row, "debut"), "heure_fin": text(row, "fin"),
                "type": text(row, "type"), "source": text(row, "source"), "series": Value::Null,
            });
            for name in WORKOUT_NUMBERS {
                item[name] = value(row, name);
            }
            item
        })
        .collect()
}

/// The training log holds one row per set: one workout per date, session and type, made of the
/// sets that were done. Times are given only when they were noted.
fn sessions(base: &Base) -> Vec<Value> {
    let mut sessions: BTreeMap<(&str, &str, &str), Vec<&BaseRow>> = BTreeMap::new();
    for row in noted(base).filter(|row| text(row, "statut") == "fait") {
        sessions
            .entry((text(row, "date"), text(row, "seance"), text(row, "type")))
            .or_default()
            .push(row);
    }
    sessions
        .into_iter()
        .map(|((date, session, kind), rows)| {
            let times = |name: &'static str| rows.iter().map(move |row| text(row, name)).filter(|t| !t.is_empty());
            // A value of the session may be repeated on each of its sets: take the largest.
            let largest = |name: &str| {
                rows.iter()
                    .filter_map(|row| row.values.get(name))
                    .filter(|value| value.is_number())
                    .max_by(|a, b| a.as_f64().unwrap_or(0.0).total_cmp(&b.as_f64().unwrap_or(0.0)))
                    .cloned()
                    .unwrap_or(Value::Null)
            };
            let mut item = json!({
                "id": format!("carnet:{date}:{session}:{kind}"),
                "modified": rows.iter().map(|row| row.created_at).max().unwrap_or(0),
                "date": date,
                "heure_debut": times("heure_debut").min().unwrap_or(""),
                "heure_fin": times("heure_fin").max().unwrap_or(""),
                "type": kind,
                "source": rows.iter().map(|row| text(row, "source")).find(|s| !s.is_empty()).unwrap_or(""),
                "series": rows.len(),
            });
            for name in WORKOUT_NUMBERS {
                item[name] = largest(name);
            }
            item
        })
        .collect()
}

fn food(base: &Base) -> Vec<Value> {
    noted(base)
        .map(|row| {
            let label = match text(row, "libelle") {
                "" => text(row, "note"),
                label => label,
            };
            let mut item = json!({
                "id": first_id(base, row), "modified": row.created_at, "date": text(row, "date"),
                "heure": text(row, "heure"), "libelle": label, "source": text(row, "source"),
            });
            for name in MAIN_NUTRIENTS {
                item[name] = value(row, name);
            }
            for (name, value) in &row.values {
                if value.is_number() && !NOT_NUTRIENTS.contains(&name.as_str()) {
                    item[name.as_str()] = value.clone();
                }
            }
            item
        })
        .collect()
}

pub fn call(app: &App, auth: &KeyAuth, name: &str, args: &Value) -> Result<Value, Fail> {
    // Same arguments as `health_symptoms`.
    check_object(fields("health_symptoms"), args, "").map_err(|detail| invalid(&detail))?;
    let since = match args.get("since").and_then(Value::as_str) {
        Some(text) => Some(
            chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d")
                .map_err(|_| invalid("since must be a date YYYY-MM-DD"))?
                .to_string(),
        ),
        None => None,
    };
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize;
    let store = app
        .memory(&auth.account)
        .ok_or(("store_unavailable", "store busy".to_string()))?;
    let state = store
        .state()
        .map_err(|_| ("internal_error", "Internal error".to_string()))?;
    let space = call_space(auth, &state, args)?;
    let base = |name: &str| find_base(&state, &auth.account, &space, name);
    let mut items = match name {
        "health_moods" => base(model::MOOD).map(moods).unwrap_or_default(),
        "health_measures" => base(model::DAILY).map(measures).unwrap_or_default(),
        "health_food" => base(FOOD_LOG).map(food).unwrap_or_default(),
        _ => {
            let mut items = base(model::ACTIVITIES).map(activities).unwrap_or_default();
            items.extend(base(legacy::TRAINING_V2).map(sessions).unwrap_or_default());
            items
        }
    };
    // An app that reads the register gets there what an entry covers: the row is not listed too.
    // Without the `entries` right the answer does not change.
    if auth.entries {
        let bases: Vec<&Base> = [model::MOOD, model::DAILY, FOOD_LOG, model::ACTIVITIES, legacy::TRAINING_V2]
            .iter()
            .filter_map(|name| base(name))
            .collect();
        // An entry may name any version of a row: the item carries the id of the first one.
        let covered: Vec<String> = super::entries::covered_rows(&state, &auth.account, &space)
            .into_iter()
            .map(|id| {
                let found = bases.iter().find_map(|base| base.row_by_id(&id).map(|row| first_id(base, row)));
                found.map(str::to_owned).unwrap_or(id)
            })
            .collect();
        items.retain(|item| !covered.iter().any(|id| item["id"] == id.as_str()));
    }
    if let Some(since) = &since {
        items.retain(|item| item["date"].as_str().unwrap_or("") >= since.as_str());
    }
    let when = |item: &Value| {
        let part = |name: &str| item[name].as_str().unwrap_or("").to_owned();
        (part("date"), part("heure"), part("heure_debut"))
    };
    items.sort_by_key(|item| std::cmp::Reverse(when(item)));
    let total = items.len();
    items.truncate(limit);
    Ok(json!({ "space": space, "total": total, "items": items }))
}
