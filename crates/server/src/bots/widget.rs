// SPDX-License-Identifier: AGPL-3.0-only
//! Widgets of the chat (#241): schema of every kind, and validation of the
//! actions a client sends back.
//!
//! A widget is data. The server checks the `props` of every widget a provider
//! emits against the catalogue of `docs/bots-api-draft.md` before it reaches a
//! client or the journal; one that fails is replaced by a readable line. An
//! action is checked against the widget as it was stored, never against what the
//! client says about it: id, kind, expiry, version, values, and whether a
//! settling action was already taken.

use serde_json::{json, Map, Value};

/// Largest serialized `props` of one widget.
pub const MAX_PROPS_BYTES: usize = 16 * 1024;
/// Largest serialized `values` of one action.
pub const MAX_VALUES_BYTES: usize = 8 * 1024;

pub const TICKET_STATES: [&str; 6] = ["open", "in_progress", "waiting", "needs_you", "needs_review", "done"];

fn text<'a>(props: &'a Value, key: &str, max: usize) -> Result<&'a str, String> {
    let value = props.get(key).and_then(Value::as_str).ok_or_else(|| format!("field `{key}` is missing"))?;
    if value.is_empty() || value.chars().count() > max {
        return Err(format!("field `{key}` is empty or too long"));
    }
    Ok(value)
}

fn list<'a>(props: &'a Value, key: &str, min: usize, max: usize) -> Result<&'a Vec<Value>, String> {
    let items = props.get(key).and_then(Value::as_array).ok_or_else(|| format!("list `{key}` is missing"))?;
    if items.len() < min || items.len() > max {
        return Err(format!("list `{key}` needs {min} to {max} items"));
    }
    Ok(items)
}

/// Check the `props` of a widget of this kind.
pub fn validate(kind: &str, props: &Value) -> Result<(), String> {
    if !props.is_object() {
        return Err("`props` must be an object".into());
    }
    if props.to_string().len() > MAX_PROPS_BYTES {
        return Err("`props` is too large".into());
    }
    match kind {
        "choices" => {
            text(props, "prompt", 200)?;
            for option in list(props, "options", 1, 8)? {
                text(option, "label", 60)?;
                text(option, "value", 200)?;
            }
        }
        "approval" => {
            text(props, "tool", 80)?;
            text(props, "summary", 240)?;
            if !props.get("args").is_some_and(Value::is_object) {
                return Err("`args` must be an object".into());
            }
        }
        "ticket" => {
            // A ticket is a card: its id is text. A number is accepted for the old demo cards.
            match props.get("ticket_id") {
                Some(Value::String(id)) if !id.is_empty() && id.len() <= 64 => {}
                Some(Value::Number(number)) if number.is_i64() => {}
                _ => return Err("`ticket_id` is missing".into()),
            }
            text(props, "title", 240)?;
            if !TICKET_STATES.contains(&text(props, "state", 20)?) {
                return Err("unknown ticket state".into());
            }
        }
        "table" => {
            text(props, "title", 120)?;
            let columns = list(props, "columns", 1, 8)?;
            for row in list(props, "rows", 0, 50)? {
                if row.as_array().is_none_or(|cells| cells.len() != columns.len()) {
                    return Err("a row has the wrong width".into());
                }
            }
        }
        "bar_chart" | "line_chart" => {
            text(props, "title", 120)?;
            for point in list(props, "data", 1, 50)? {
                text(point, "label", 40)?;
                point.get("value").and_then(Value::as_f64).ok_or("a numeric `value` is expected")?;
            }
        }
        "form" => {
            text(props, "title", 120)?;
            text(props, "submit", 40)?;
            for field in list(props, "fields", 1, 8)? {
                text(field, "name", 40)?;
                text(field, "label", 120)?;
                match text(field, "type", 10)? {
                    "text" | "checkbox" => {}
                    "select" => {
                        list(field, "options", 1, 12)?;
                    }
                    other => return Err(format!("unknown field type `{other}`")),
                }
            }
        }
        "note" => {
            text(props, "title", 160)?;
            text(props, "excerpt", 600)?;
            text(props, "space", 80)?;
        }
        "tasks" => {
            text(props, "title", 120)?;
            for item in list(props, "items", 1, 20)? {
                text(item, "label", 160)?;
                item.get("done").and_then(Value::as_bool).ok_or("a boolean `done` is expected")?;
            }
        }
        "code" => {
            text(props, "title", 120)?;
            text(props, "lang", 20)?;
            text(props, "code", 4000)?;
        }
        "attachment" => {
            text(props, "name", 120)?;
            text(props, "mime", 80)?;
            text(props, "size", 20)?;
            text(props, "space", 80)?;
        }
        other => return Err(format!("unknown widget kind `{other}`")),
    }
    Ok(())
}

/// Whether an action on a widget of this kind settles it: a second one is refused.
pub fn is_settling(kind: &str, action: &str) -> bool {
    matches!((kind, action), ("choices", "choose") | ("approval", "allow") | ("approval", "deny") | ("form", "submit"))
}

/// What the provider is told after an accepted action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Feedback {
    /// The text of the option the person picked: it continues the conversation as a message.
    UserText(String),
    /// A fixed notice for the provider (approved, denied, submitted, ...).
    Notice(&'static str),
    /// Nothing: the echo is enough.
    None,
}

/// An action that passed every check.
#[derive(Clone, Debug)]
pub struct Accepted {
    pub settling: bool,
    pub values: Value,
    pub result: String,
    pub patch: Option<Value>,
    pub feedback: Feedback,
}

/// A refused action: shown next to the widget, which stays usable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// Stable class: `invalid`, `expired`, `stale`, `unknown_action`.
    pub code: &'static str,
    pub message: String,
    pub field: Option<String>,
}

impl Refused {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Refused { code, message: message.into(), field: None }
    }
    fn field(code: &'static str, message: impl Into<String>, field: &str) -> Self {
        Refused { code, message: message.into(), field: Some(field.to_string()) }
    }
}

/// Validate an action against the stored widget event.
///
/// Already-settled widgets are refused by the caller (it needs the journal);
/// this function is pure.
pub fn check_action(stored: &Value, action: &str, values: &Value, now: i64) -> Result<Accepted, Refused> {
    let kind = stored.get("kind").and_then(Value::as_str).unwrap_or("");
    let props = stored.get("props").cloned().unwrap_or(Value::Null);
    if let Some(expires) = stored.get("expires").and_then(Value::as_i64) {
        if now > expires {
            return Err(Refused::new("expired", "This component has expired."));
        }
    }
    let values = match values {
        Value::Null => Value::Object(Map::new()),
        Value::Object(_) => values.clone(),
        _ => return Err(Refused::new("invalid", "`values` must be an object.")),
    };
    if values.to_string().len() > MAX_VALUES_BYTES {
        return Err(Refused::new("invalid", "`values` is too large."));
    }
    // A widget that carries a version (an approval bound to a ticket version, for
    // instance) only accepts an action that names that same version.
    // A ticket widget is the exception: its version is checked against the live ticket by the
    // ticket service, because the stored props are a snapshot taken when the widget was sent.
    if let Some(expected) = props.get("version").filter(|_| kind != "ticket") {
        if values.get("version") != Some(expected) {
            return Err(Refused::new("stale", "This component is out of date."));
        }
    }
    let settling = is_settling(kind, action);
    let unknown = || Refused::new("unknown_action", "That action does not exist for this component.");
    match (kind, action) {
        ("choices", "choose") => {
            let value = values.get("value").and_then(Value::as_str).unwrap_or("");
            let option = props
                .get("options")
                .and_then(Value::as_array)
                .and_then(|options| options.iter().find(|o| o.get("value").and_then(Value::as_str) == Some(value)))
                .ok_or_else(|| Refused::field("invalid", "That option does not exist.", "value"))?;
            let label = option.get("label").and_then(Value::as_str).unwrap_or("").to_string();
            Ok(Accepted {
                settling,
                values: json!({ "value": value }),
                result: label,
                patch: None,
                feedback: Feedback::UserText(value.to_string()),
            })
        }
        ("approval", "allow") => Ok(Accepted {
            settling,
            values: json!({}),
            result: "Approved: the tool may run with the arguments shown.".into(),
            patch: None,
            feedback: Feedback::Notice("action-approved"),
        }),
        ("approval", "deny") => Ok(Accepted {
            settling,
            values: json!({}),
            result: "Denied: the tool does not run.".into(),
            patch: None,
            feedback: Feedback::Notice("action-denied"),
        }),
        // The ticket service decides what an action does; this only checks its shape, and the
        // patch and the sentence below are replaced by the resolved ticket.
        ("ticket", "claim") => {
            Ok(Accepted {
                settling,
                values: with_version(json!({}), &values),
                result: "Claimed: the ticket is now in progress.".into(),
                patch: Some(json!({ "claimed": true, "state": "in_progress" })),
                feedback: Feedback::None,
            })
        }
        ("ticket", "comment") => {
            let comment = values.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
            if comment.is_empty() || comment.chars().count() > 600 {
                return Err(Refused::field("invalid", "A comment has 1 to 600 characters.", "text"));
            }
            Ok(Accepted {
                settling,
                values: with_version(json!({ "text": comment }), &values),
                result: "Comment added.".into(),
                patch: Some(json!({ "comment": comment })),
                feedback: Feedback::None,
            })
        }
        ("ticket", "state") => {
            let state = values.get("state").and_then(Value::as_str).unwrap_or("");
            if !TICKET_STATES.contains(&state) {
                return Err(Refused::field("invalid", "Unknown ticket state.", "state"));
            }
            Ok(Accepted {
                settling,
                values: with_version(ticket_state_values(state, &values), &values),
                result: format!("State: {state}."),
                patch: Some(json!({ "state": state })),
                feedback: Feedback::None,
            })
        }
        ("form", "submit") => {
            let clean = check_form(&props, &values)?;
            Ok(Accepted {
                settling,
                values: Value::Object(clean),
                result: "Form received.".into(),
                patch: None,
                feedback: Feedback::Notice("action-form"),
            })
        }
        ("note", "open") => Ok(Accepted {
            settling,
            values: json!({}),
            result: "Note opened.".into(),
            patch: None,
            feedback: Feedback::None,
        }),
        _ => Err(unknown()),
    }
}

/// A ticket action keeps the version the widget showed: the ticket service compares it.
fn with_version(mut clean: Value, values: &Value) -> Value {
    if let (Some(version), Some(map)) = (values.get("version").filter(|v| v.is_i64()), clean.as_object_mut()) {
        map.insert("version".into(), version.clone());
    }
    clean
}

/// The values of a ticket state change: the state and what some states need.
fn ticket_state_values(state: &str, values: &Value) -> Value {
    let mut clean = json!({ "state": state });
    for key in ["question", "result"] {
        if let Some(text) = values.get(key).and_then(Value::as_str) {
            clean[key] = json!(text.chars().take(600).collect::<String>());
        }
    }
    if let Some(ids) = values.get("waiting_on").and_then(Value::as_array) {
        let ids: Vec<&str> = ids.iter().filter_map(Value::as_str).take(5).collect();
        clean["waiting_on"] = json!(ids);
    }
    clean
}

fn check_form(props: &Value, values: &Value) -> Result<Map<String, Value>, Refused> {
    let mut clean = Map::new();
    for field in props.get("fields").and_then(Value::as_array).into_iter().flatten() {
        let name = field.get("name").and_then(Value::as_str).unwrap_or("");
        let label = field.get("label").and_then(Value::as_str).unwrap_or(name);
        let required = field.get("required").and_then(Value::as_bool).unwrap_or(false);
        let given = values.get(name);
        match field.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" => {
                let value = given.and_then(Value::as_str).unwrap_or("").trim().to_string();
                let length = value.chars().count();
                let min = field.get("min").and_then(Value::as_u64).unwrap_or(0) as usize;
                let max = field.get("max").and_then(Value::as_u64).unwrap_or(200).min(2000) as usize;
                if required && length == 0 {
                    return Err(Refused::field("invalid", format!("{label} is required."), name));
                }
                if length > 0 && length < min {
                    return Err(Refused::field("invalid", format!("{label} is too short."), name));
                }
                if length > max {
                    return Err(Refused::field("invalid", format!("{label} is too long."), name));
                }
                clean.insert(name.into(), json!(value));
            }
            "select" => {
                let value = given.and_then(Value::as_str).unwrap_or("");
                let allowed = field.get("options").and_then(Value::as_array).is_some_and(|options| {
                    options.iter().any(|option| {
                        option.as_str() == Some(value) || option.get("value").and_then(Value::as_str) == Some(value)
                    })
                });
                if !allowed {
                    return Err(Refused::field("invalid", format!("{label}: value not allowed."), name));
                }
                clean.insert(name.into(), json!(value));
            }
            _ => {
                let checked = given.and_then(Value::as_bool).unwrap_or(false);
                if required && !checked {
                    return Err(Refused::field("invalid", format!("{label} must be checked."), name));
                }
                clean.insert(name.into(), json!(checked));
            }
        }
    }
    Ok(clean)
}

/// A readable line that stands in for a widget that was refused.
pub fn placeholder(kind: &str, reason: &str) -> String {
    let kind: String = kind.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(24).collect();
    format!("[component `{kind}` not shown: {reason}] ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(kind: &str, props: Value) -> Value {
        json!({ "type": "widget", "id": "w1", "kind": kind, "props": props })
    }

    #[test]
    fn every_kind_has_a_schema_and_bad_props_are_refused() {
        let good = [
            ("choices", json!({"prompt":"p","options":[{"label":"a","value":"a"}]})),
            ("approval", json!({"tool":"t","summary":"s","args":{}})),
            ("ticket", json!({"ticket_id":1,"title":"t","state":"open"})),
            ("table", json!({"title":"t","columns":["a"],"rows":[["x"]]})),
            ("bar_chart", json!({"title":"t","data":[{"label":"a","value":1}]})),
            ("line_chart", json!({"title":"t","data":[{"label":"a","value":1}]})),
            ("form", json!({"title":"t","submit":"go","fields":[{"name":"n","label":"N","type":"text"}]})),
            ("note", json!({"title":"t","excerpt":"e","space":"s"})),
            ("tasks", json!({"title":"t","items":[{"label":"a","done":false}]})),
            ("code", json!({"title":"t","lang":"diff","code":"+x"})),
            ("attachment", json!({"name":"n","mime":"text/plain","size":"1 KB","space":"s"})),
        ];
        for (kind, props) in &good {
            validate(kind, props).unwrap_or_else(|e| panic!("{kind}: {e}"));
            assert!(validate(kind, &json!({})).is_err(), "{kind} accepts empty props");
            assert!(validate(kind, &json!("text")).is_err());
        }
        assert!(validate("teleport", &json!({})).is_err());
        assert!(validate("table", &json!({"title":"t","columns":["a","b"],"rows":[["x"]]})).is_err());
        assert!(validate("code", &json!({"title":"t","lang":"x","code":"y".repeat(MAX_PROPS_BYTES)})).is_err());
    }

    #[test]
    fn actions_follow_the_stored_widget() {
        let choices = stored("choices", json!({"prompt":"p","options":[{"label":"Table","value":"show a table"}]}));
        let ok = check_action(&choices, "choose", &json!({"value":"show a table"}), 10).unwrap();
        assert!(ok.settling);
        assert_eq!(ok.feedback, Feedback::UserText("show a table".into()));
        assert_eq!(check_action(&choices, "choose", &json!({"value":"forged"}), 10).unwrap_err().field.as_deref(), Some("value"));
        assert_eq!(check_action(&choices, "allow", &json!({}), 10).unwrap_err().code, "unknown_action");
        assert_eq!(check_action(&choices, "choose", &json!("x"), 10).unwrap_err().code, "invalid");
        let table = stored("table", json!({"title":"t","columns":["a"],"rows":[]}));
        assert_eq!(check_action(&table, "choose", &json!({}), 10).unwrap_err().code, "unknown_action");
    }

    #[test]
    fn an_expired_or_stale_widget_refuses_actions() {
        let mut approval = stored("approval", json!({"tool":"t","summary":"s","args":{},"version":3}));
        assert_eq!(check_action(&approval, "allow", &json!({"version":2}), 10).unwrap_err().code, "stale");
        assert_eq!(check_action(&approval, "allow", &json!({}), 10).unwrap_err().code, "stale");
        assert!(check_action(&approval, "allow", &json!({"version":3}), 10).is_ok());
        approval["expires"] = json!(50);
        assert!(check_action(&approval, "allow", &json!({"version":3}), 50).is_ok());
        assert_eq!(check_action(&approval, "allow", &json!({"version":3}), 51).unwrap_err().code, "expired");
    }

    #[test]
    fn forms_are_validated_on_the_server() {
        let form = stored(
            "form",
            json!({"title":"t","submit":"go","fields":[
                {"name":"title","label":"Title","type":"text","required":true,"min":3,"max":10},
                {"name":"level","label":"Level","type":"select","options":["low","high"]},
                {"name":"ok","label":"Checked","type":"checkbox","required":true}]}),
        );
        let refuse = |values: Value| check_action(&form, "submit", &values, 1).unwrap_err();
        assert_eq!(refuse(json!({"title":"ab","level":"low","ok":true})).field.as_deref(), Some("title"));
        assert_eq!(refuse(json!({"title":"abcdefghijk","level":"low","ok":true})).field.as_deref(), Some("title"));
        assert_eq!(refuse(json!({"title":"abc","level":"huge","ok":true})).field.as_deref(), Some("level"));
        assert_eq!(refuse(json!({"title":"abc","level":"low","ok":false})).field.as_deref(), Some("ok"));
        let ok = check_action(&form, "submit", &json!({"title":" abc ","level":"low","ok":true,"extra":"dropped"}), 1).unwrap();
        assert_eq!(ok.values, json!({"title":"abc","level":"low","ok":true}));
    }

    #[test]
    fn ticket_actions_are_bounded() {
        let ticket = stored("ticket", json!({"ticket_id":1,"title":"t","state":"open"}));
        assert!(check_action(&ticket, "claim", &json!({}), 1).is_ok());
        assert!(!check_action(&ticket, "claim", &json!({}), 1).unwrap().settling);
        assert!(check_action(&ticket, "comment", &json!({"text":""}), 1).is_err());
        assert!(check_action(&ticket, "comment", &json!({"text":"x".repeat(601)}), 1).is_err());
        assert!(check_action(&ticket, "state", &json!({"state":"nope"}), 1).is_err());
        assert!(check_action(&ticket, "state", &json!({"state":"done"}), 1).is_ok());
        assert!(check_action(&ticket, "state", &json!({"state":"needs_you"}), 1).is_ok());
        // The version of a ticket widget is checked on the live ticket, not on the stored props.
        let versioned = stored("ticket", json!({"ticket_id":"abc","title":"t","state":"open","version":3}));
        assert!(check_action(&versioned, "claim", &json!({"version":9}), 1).is_ok());
        assert!(validate("ticket", &json!({"ticket_id":"abc","title":"t","state":"waiting"})).is_ok());
        assert!(validate("ticket", &json!({"ticket_id":"","title":"t","state":"open"})).is_err());
        assert!(validate("ticket", &json!({"ticket_id":"a","title":"t","state":"blocked"})).is_err());
    }
}
