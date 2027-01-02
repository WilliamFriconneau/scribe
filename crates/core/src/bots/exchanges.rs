// SPDX-License-Identifier: AGPL-3.0-only
//! Exchanges in the log (ADR 0002 §2, #387): chat messages, run results and decisions.
//!
//! The log holds identifiers and a salted fingerprint of each text, never the text. The text stays
//! in the chat tables, outside the log, and the salt of each row in `exchange_salts`. Removing a
//! text together with its salt leaves the chain valid, and what the log keeps can no longer be
//! matched against a guess. Nothing removes them today.
//!
//! As for tasks, an account keeps its exchanges in the log once they are imported
//! ([`Store::reconcile_exchanges`], or its first exchange command): before that, no event of a new
//! kind is written. Token streams and tool traces are never logged.

use std::collections::BTreeMap;

use rusqlite::{params, types::ValueRef, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::error::Result;
use crate::event::{hex, EventKind};
use crate::store::{insert_event, now, Draft, Store};
use crate::tasks::{differing, Pending};

/// Author of the events a reconciliation appends.
const RECONCILER: &str = "reconcile";

const SALTS: &str = "CREATE TABLE IF NOT EXISTS exchange_salts (
    account TEXT NOT NULL,
    source TEXT NOT NULL,
    row INTEGER NOT NULL,
    salt TEXT NOT NULL,
    PRIMARY KEY (account, source, row)
)";

/// The three kinds of exchange, runs first since messages name them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Exchange {
    Run,
    Message,
    /// A settled widget: an approval or an answer.
    Decision,
}

impl Exchange {
    const ALL: [Exchange; 3] = [Exchange::Run, Exchange::Message, Exchange::Decision];

    fn table(self) -> &'static str {
        match self {
            Exchange::Run => "bot_runs",
            Exchange::Message => "bot_messages",
            Exchange::Decision => "bot_audit",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Exchange::Run => "run",
            Exchange::Message => "message",
            Exchange::Decision => "decision",
        }
    }

    /// The columns holding text: only their fingerprint is logged.
    fn texts(self) -> &'static [&'static str] {
        match self {
            Exchange::Run => &["error"],
            Exchange::Message => &["content", "events"],
            Exchange::Decision => &[],
        }
    }

    fn of(kind: &str) -> Option<Self> {
        match kind {
            "run_changed" => Some(Exchange::Run),
            "message_posted" => Some(Exchange::Message),
            "approval_decided" | "widget_answered" => Some(Exchange::Decision),
            _ => None,
        }
    }
}

/// A row of the chat tables as the log describes it, without its texts.
struct Held {
    folder: String,
    fields: Map<String, Value>,
    /// Column and text; `None` when the column is null.
    texts: Vec<(&'static str, Option<String>)>,
}

impl Held {
    /// Whether no text is left in the row.
    fn blank(&self) -> bool {
        self.texts.iter().all(|(name, text)| match text.as_deref() {
            None | Some("") => true,
            Some(text) => *name == "events" && text == "[]",
        })
    }

    fn author<'a>(&'a self, account: &'a str, exchange: Exchange) -> &'a str {
        let person = match exchange {
            Exchange::Run => false,
            Exchange::Message => self.fields.get("role").and_then(Value::as_str) == Some("user"),
            Exchange::Decision => true,
        };
        if person {
            account
        } else {
            &self.folder
        }
    }
}

/// An identifier of the chat, or nothing: free text never reaches the log in clear.
fn word(value: Option<&Value>) -> Value {
    match value.and_then(Value::as_str) {
        Some(text) if !text.is_empty() && text.len() <= 40 && text.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') => {
            json!(text)
        }
        _ => Value::Null,
    }
}

fn read_row(conn: &Connection, account: &str, exchange: Exchange, row: i64) -> Result<Option<Held>> {
    let columns = match exchange {
        Exchange::Run => {
            "space, parent_run_id AS parent, state, provider, model, input_tokens, output_tokens,
             created_at, started_at, finished_at, error"
        }
        Exchange::Message => "space, run_id AS run, role, created_at, content, events",
        Exchange::Decision => "space, detail, created_at",
    };
    let only = if exchange == Exchange::Decision { " AND kind = 'widget_settled'" } else { "" };
    let sql = format!("SELECT {columns} FROM {} WHERE account = ?1 AND id = ?2{only}", exchange.table());
    let mut statement = conn.prepare(&sql)?;
    let names: Vec<String> = statement.column_names().map(str::to_string).collect();
    let held = statement
        .query_row(params![account, row], |found| {
            let mut held = Held { folder: String::new(), fields: Map::new(), texts: Vec::new() };
            for (index, name) in names.iter().enumerate() {
                let value = match found.get_ref(index)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(number) => json!(number),
                    ValueRef::Real(number) => json!(number),
                    ValueRef::Text(text) | ValueRef::Blob(text) => json!(String::from_utf8_lossy(text)),
                };
                if name == "space" {
                    held.folder = value.as_str().unwrap_or_default().to_string();
                } else if let Some(text) = exchange.texts().iter().find(|text| *text == name) {
                    held.texts.push((*text, value.as_str().map(str::to_string)));
                } else if name == "detail" {
                    let detail: Value = value.as_str().and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default();
                    held.fields.insert("widget_kind".into(), word(detail.get("kind")));
                    held.fields.insert("action".into(), word(detail.get("action")));
                } else {
                    held.fields.insert(name.clone(), value);
                }
            }
            Ok(held)
        })
        .optional()?;
    Ok(held)
}

fn has_table(conn: &Connection, name: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        params![name],
        |row| row.get(0),
    )?)
}

fn salt_of(conn: &Connection, account: &str, exchange: Exchange, row: i64) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT salt FROM exchange_salts WHERE account = ?1 AND source = ?2 AND row = ?3",
            params![account, exchange.table(), row],
            |found| found.get(0),
        )
        .optional()?)
}

/// The salt of a row, made the first time: 244 random bits.
fn make_salt(conn: &Connection, account: &str, exchange: Exchange, row: i64) -> Result<String> {
    if let Some(salt) = salt_of(conn, account, exchange, row)? {
        return Ok(salt);
    }
    let salt = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    conn.execute(
        "INSERT INTO exchange_salts (account, source, row, salt) VALUES (?1, ?2, ?3, ?4)",
        params![account, exchange.table(), row, salt],
    )?;
    Ok(salt)
}

fn fingerprint(salt: &str, column: &str, text: &str) -> String {
    let mut hasher = Sha256::new();
    for part in [salt, column] {
        hasher.update(part.as_bytes());
        hasher.update(b"\x1f");
    }
    hasher.update(text.as_bytes());
    hex(&hasher.finalize())
}

/// The fields of a row with the fingerprints of its texts. A text without salt matches nothing.
fn sealed(held: &Held, salt: Option<&str>) -> Map<String, Value> {
    let mut fields = held.fields.clone();
    for (column, text) in &held.texts {
        let value = match (text, salt) {
            (None, _) => Value::Null,
            (Some(text), Some(salt)) => json!(fingerprint(salt, column, text)),
            (Some(_), None) => json!("unsealed"),
        };
        fields.insert(column.to_string(), value);
    }
    fields
}

fn kind_of(exchange: Exchange, fields: &Map<String, Value>) -> EventKind {
    match exchange {
        Exchange::Run => EventKind::RunChanged,
        Exchange::Message => EventKind::MessagePosted,
        Exchange::Decision if fields.get("widget_kind").and_then(Value::as_str) == Some("approval") => {
            EventKind::ApprovalDecided
        }
        Exchange::Decision => EventKind::WidgetAnswered,
    }
}

/// The event describing a row as the tables hold it. With `seal` false, the texts were removed and
/// no new salt is made for what is left of them.
fn describe(conn: &Connection, account: &str, exchange: Exchange, row: i64, seal: bool) -> Result<Option<(Held, Pending)>> {
    let Some(held) = read_row(conn, account, exchange, row)? else { return Ok(None) };
    let fields = match seal {
        true if !held.texts.is_empty() => {
            let salt = make_salt(conn, account, exchange, row)?;
            sealed(&held, Some(&salt))
        }
        _ => held.fields.clone(),
    };
    let kind = kind_of(exchange, &fields);
    let mut payload = fields;
    payload.insert("row".into(), json!(row));
    let pending = Pending {
        account: account.to_string(),
        folder: held.folder.clone(),
        kind,
        actor: held.author(account, exchange).to_string(),
        payload: Value::Object(payload),
    };
    Ok(Some((held, pending)))
}

/// The event of one row just written, for the caller to append.
pub(crate) fn event_of(conn: &Connection, account: &str, exchange: Exchange, row: i64) -> Result<Option<Pending>> {
    Ok(describe(conn, account, exchange, row, true)?.map(|(_, pending)| pending))
}

/// The event telling that a decision is about to be taken back, read before its row goes.
pub(crate) fn withdrawal_of(conn: &Connection, account: &str, row: i64) -> Result<Option<Pending>> {
    let Some(mut pending) = event_of(conn, account, Exchange::Decision, row)? else { return Ok(None) };
    if let Value::Object(payload) = &mut pending.payload {
        payload.insert("withdrawn".into(), Value::Bool(true));
    }
    Ok(Some(pending))
}

fn flag(account: &str) -> String {
    format!("exchanges_in_log:{account}")
}

/// Whether the exchanges of the account are kept in the log.
pub(crate) fn logged(conn: &Connection, account: &str) -> Result<bool> {
    let held: Option<i64> = conn
        .query_row("SELECT 1 FROM settings WHERE key = ?1", params![flag(account)], |row| row.get(0))
        .optional()?;
    Ok(held.is_some())
}

/// Append `pending` when the account keeps its exchanges in the log.
pub(crate) fn append(conn: &Connection, pending: Pending) -> Result<()> {
    insert_event(conn, &pending.account, &pending.folder, pending.kind, &pending.actor, now(), pending.payload)?;
    Ok(())
}

/// Append the event of a row written in this transaction, when the account keeps its exchanges in
/// the log.
pub(crate) fn write_through(conn: &Connection, account: &str, exchange: Exchange, row: i64) -> Result<()> {
    if logged(conn, account)? {
        if let Some(pending) = event_of(conn, account, exchange, row)? {
            append(conn, pending)?;
        }
    }
    Ok(())
}

/// A row on which the log and the tables differ.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExchangeDifference {
    pub exchange: Exchange,
    pub row: i64,
    /// Names only, never content: `missing`, `folder`, `content`, `state`...
    pub what: Vec<String>,
    /// Found in the log only: reported, never removed.
    pub log_only: bool,
}

/// What a reconciliation found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExchangeReport {
    /// Rows of the tables.
    pub runs: usize,
    pub messages: usize,
    pub decisions: usize,
    /// Rows whose texts were removed with their salt: nothing left to compare.
    pub erased: usize,
    /// As found, before anything was appended.
    pub differences: Vec<ExchangeDifference>,
    pub appended: usize,
}

/// A row to add to the log.
struct Lacking {
    exchange: Exchange,
    row: i64,
    seal: bool,
}

/// The last thing the log says of each row of the account.
fn replayed(conn: &Connection, account: &str) -> Result<BTreeMap<(Exchange, i64), (String, Map<String, Value>)>> {
    let mut held = BTreeMap::new();
    let mut statement = conn.prepare(
        "SELECT kind, space, payload FROM events WHERE account = ?1
         AND kind IN ('run_changed', 'message_posted', 'approval_decided', 'widget_answered') ORDER BY seq",
    )?;
    let mut rows = statement.query(params![account])?;
    while let Some(found) = rows.next()? {
        let (kind, folder, payload): (String, String, String) = (found.get(0)?, found.get(1)?, found.get(2)?);
        let Some(exchange) = Exchange::of(&kind) else { continue };
        // As for tasks, a payload that cannot be read is left out: the row then reads as missing.
        let Ok(mut fields) = serde_json::from_str::<Map<String, Value>>(&payload) else { continue };
        let Some(row) = fields.remove("row").and_then(|row| row.as_i64()) else { continue };
        fields.remove("import");
        if fields.remove("withdrawn") == Some(Value::Bool(true)) {
            held.remove(&(exchange, row));
        } else {
            held.insert((exchange, row), (folder, fields));
        }
    }
    Ok(held)
}

/// Compare the log with the tables, and list the rows the log lacks. Writes nothing.
fn compare(conn: &Connection, account: &str) -> Result<(ExchangeReport, Vec<Lacking>)> {
    let mut report = ExchangeReport::default();
    let mut lacking = Vec::new();
    let mut held = replayed(conn, account)?;
    let salted = has_table(conn, "exchange_salts")?;
    for exchange in Exchange::ALL {
        if !has_table(conn, exchange.table())? {
            continue;
        }
        let only = if exchange == Exchange::Decision { " AND kind = 'widget_settled'" } else { "" };
        let sql = format!("SELECT id FROM {} WHERE account = ?1{only} ORDER BY id", exchange.table());
        let ids: Vec<i64> = conn
            .prepare(&sql)?
            .query_map(params![account], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in ids {
            let Some(row) = read_row(conn, account, exchange, id)? else { continue };
            match exchange {
                Exchange::Run => report.runs += 1,
                Exchange::Message => report.messages += 1,
                Exchange::Decision => report.decisions += 1,
            }
            let salt = if salted { salt_of(conn, account, exchange, id)? } else { None };
            let mut seal = true;
            let what = match held.remove(&(exchange, id)) {
                None => vec!["missing".to_string()],
                Some((folder, mut logged)) => {
                    let erased = salt.is_none() && !exchange.texts().is_empty() && row.blank();
                    let current = if erased {
                        report.erased += 1;
                        seal = false;
                        for column in exchange.texts() {
                            logged.remove(*column);
                        }
                        row.fields.clone()
                    } else {
                        sealed(&row, salt.as_deref())
                    };
                    let mut what = differing("", &logged, &current);
                    what.iter_mut().for_each(|name| *name = name.trim_start_matches('.').to_string());
                    if folder != row.folder {
                        what.insert(0, "folder".to_string());
                    }
                    what
                }
            };
            if !what.is_empty() {
                lacking.push(Lacking { exchange, row: id, seal });
                report.differences.push(ExchangeDifference { exchange, row: id, what, log_only: false });
            }
        }
    }
    for (exchange, row) in held.into_keys() {
        let what = vec![exchange.name().to_string()];
        report.differences.push(ExchangeDifference { exchange, row, what, log_only: true });
    }
    Ok((report, lacking))
}

/// Inside an open write: append what the log lacks and keep the exchanges of the account in it from
/// now on.
fn import(draft: &mut Draft<'_>, account: &str, lacking: Vec<Lacking>) -> Result<()> {
    let conn = draft.conn();
    conn.execute(SALTS, [])?;
    for missing in lacking {
        let Some((row, mut pending)) = describe(conn, account, missing.exchange, missing.row, missing.seal)? else {
            continue;
        };
        if let Value::Object(payload) = &mut pending.payload {
            let at = row.fields.get("created_at").and_then(Value::as_i64).unwrap_or_default();
            payload.insert(
                "import".into(),
                json!({ "table": missing.exchange.table(), "id": missing.row.to_string(), "author": pending.actor, "at": at }),
            );
        }
        draft.append(account, &pending.folder, pending.kind, RECONCILER, now(), pending.payload)?;
    }
    draft.conn().execute(
        "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
        params![flag(account), now().to_string()],
    )?;
    Ok(())
}

/// Before an exchange command: a log that keeps exchanges holds all of them.
pub(crate) fn ensure_logged(draft: &mut Draft<'_>, account: &str) -> Result<()> {
    if logged(draft.conn(), account)? {
        return Ok(());
    }
    let (_, lacking) = compare(draft.conn(), account)?;
    import(draft, account, lacking)
}

impl Store {
    /// Compare the exchanges of the log with the chat tables of the account: every field, and every
    /// text through its fingerprint. With `append`, add to the log what it lacks (the import, the
    /// first time) and keep it up to date from then on; without, write nothing. A database without
    /// chat tables is left alone.
    pub fn reconcile_exchanges(&mut self, account: &str, append: bool) -> Result<ExchangeReport> {
        self.draft(|draft| {
            if !has_table(draft.conn(), "bot_messages")? {
                return Ok(ExchangeReport::default());
            }
            let (mut report, lacking) = compare(draft.conn(), account)?;
            if append {
                report.appended = lacking.len();
                import(draft, account, lacking)?;
            }
            Ok(report)
        })
    }
}
