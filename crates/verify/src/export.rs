// SPDX-License-Identifier: AGPL-3.0-only
//! Canonical export of the state of a copy, and comparison of two exports.
//!
//! One line of JSON per object, sorted by kind and key. Each field has its own fingerprint, so a
//! difference names the field without showing its content. Object keys are sorted before
//! hashing: two readers that agree on the values agree on the fingerprints.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use arcula_core::{file_content, Base, Content, FileRecord, Memory, Note, State, Store, Task};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::{create_private_file, hex, Error, Result, DATABASE, MARKER};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Object {
    pub kind: String,
    pub key: Vec<String>,
    /// Fingerprint of the whole object.
    pub hash: String,
    /// Fingerprint of each field.
    pub fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Difference {
    /// In the first export only.
    Missing { kind: String, key: Vec<String> },
    /// In the second export only.
    Extra { kind: String, key: Vec<String> },
    Different { kind: String, key: Vec<String>, fields: Vec<String> },
}

impl std::fmt::Display for Difference {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Difference::Missing { kind, key } => write!(out, "missing   {kind} {}", key.join(" ")),
            Difference::Extra { kind, key } => write!(out, "extra     {kind} {}", key.join(" ")),
            Difference::Different { kind, key, fields } => {
                write!(out, "different {kind} {} ({})", key.join(" "), fields.join(", "))
            }
        }
    }
}

/// Verify the hash chain of the copy in `dir`, replay its whole log and describe every object.
pub fn export_copy(dir: &Path, key: Option<&str>) -> Result<Vec<Object>> {
    let path = copied_database(dir)?;
    let store = match key {
        Some(key) => Store::open_with_key(&path, key)?,
        None => Store::open(&path)?,
    };
    store.verify_chain()?;
    let events = store.events()?;
    let state = State::replay(&events)?;

    let mut objects = Vec::new();
    let head = events.last().map(|event| event.hash.clone()).unwrap_or_default();
    objects.push(object("log", &[], json!({ "events": events.len(), "head": head }))?);
    describe(&state, &dir.join("blobs"), &mut objects)?;
    objects.sort_by(|a, b| (&a.kind, &a.key).cmp(&(&b.kind, &b.key)));
    Ok(objects)
}

fn describe_task(task: &Task, objects: &mut Vec<Object>) -> Result<()> {
    let history = serde_json::to_value(&task.history)?;
    let fields = json!({
        "folder": task.folder, "card": task.card, "ticket": task.ticket, "depends_on": task.depends_on, "history": history,
    });
    objects.push(object("task", &[&task.account, &task.id], fields)?);
    for comment in &task.comments {
        let row = comment.row.to_string();
        objects.push(object("task_comment", &[&task.account, &task.id, &row], serde_json::to_value(comment)?)?);
    }
    Ok(())
}

/// Objects of an export that the memory core covers: all of them but the dashboards.
pub fn memory_part(objects: &[Object]) -> Vec<Object> {
    let covered = ["log", "space", "alias", "note", "note_version", "base", "row", "file", "task", "task_comment"];
    objects.iter().filter(|object| covered.contains(&object.kind.as_str())).cloned().collect()
}

/// The same export as [`export_copy`], limited to [`memory_part`] and read by the memory core.
pub fn export_copy_memory(dir: &Path, key: Option<&str>) -> Result<Vec<Object>> {
    let path = copied_database(dir)?;
    let memory = Memory::read(&path, key)?;

    let mut objects = vec![object("log", &[], json!({ "events": memory.events(), "head": memory.head() }))?];
    for folder in memory.folders() {
        let mut fields = Map::new();
        if let Some(created_at) = folder.created_at {
            fields.insert("created_at".into(), json!(created_at));
            fields.insert("label".into(), json!(folder.label));
            fields.insert("parent".into(), json!(folder.parent));
        }
        fields.insert("retired".into(), Value::Bool(folder.retired));
        objects.push(object("space", &[&folder.account.to_string(), &folder.name.to_string()], Value::Object(fields))?);
    }
    for (name, target) in memory.aliases() {
        objects.push(object("alias", &[&name.to_string()], json!({ "space": target }))?);
    }
    for note in memory.notes() {
        describe_note(note, &mut objects)?;
    }
    for table in memory.tables() {
        describe_table(table, &mut objects)?;
    }
    for task in memory.tasks() {
        describe_task(task, &mut objects)?;
    }
    let blobs = dir.join("blobs");
    let mut contents = Contents { dir: &blobs, known: HashMap::new() };
    for file in memory.files() {
        describe_file(file, &mut contents, &mut objects)?;
    }
    objects.sort_by(|a, b| (&a.kind, &a.key).cmp(&(&b.kind, &b.key)));
    Ok(objects)
}

/// The database of a folder made by this tool; any other folder is refused.
pub(crate) fn copied_database(dir: &Path) -> Result<PathBuf> {
    if !dir.join(MARKER).is_file() {
        return Err(Error::Refused(format!("{} is not a copy made by this tool", dir.display())));
    }
    let path = dir.join(DATABASE);
    if !path.is_file() {
        return Err(Error::Refused(format!("no database in {}", dir.display())));
    }
    Ok(path)
}

fn describe_note(note: &Note, objects: &mut Vec<Object>) -> Result<()> {
    let (account, space, id) = (&note.account, &note.space, &note.id);
    // `last_seq` is a position inside the replay, not something a reader can ask for.
    let fields = fields_of(note, &["account", "space", "id", "history", "last_seq"])?;
    objects.push(object("note", &[account, space, id], Value::Object(fields))?);
    for (index, version) in note.history.iter().enumerate() {
        let position = format!("{index:06}");
        let fields = fields_of(version, &[])?;
        objects.push(object("note_version", &[account, space, id, &position], Value::Object(fields))?);
    }
    Ok(())
}

fn describe_table(table: &Base, objects: &mut Vec<Object>) -> Result<()> {
    let (account, space, id) = (&table.account, &table.space, &table.id);
    let mut fields = fields_of(table, &["account", "space", "id"])?;
    fields.insert("dropped".into(), serde_json::to_value(&table.dropped)?);
    objects.push(object("base", &[account, space, id], Value::Object(fields))?);
    for row in &table.row_log {
        let fields = fields_of(row, &["id", "base"])?;
        objects.push(object("row", &[account, space, id, &row.id], Value::Object(fields))?);
    }
    Ok(())
}

fn describe_file(file: &FileRecord, contents: &mut Contents<'_>, objects: &mut Vec<Object>) -> Result<()> {
    let mut fields = fields_of(file, &["account", "space", "id"])?;
    fields.insert("content".into(), Value::String(contents.check(&file.sha256)?.into()));
    if let Some(preview) = &file.preview {
        fields.insert("preview_content".into(), Value::String(contents.check(preview)?.into()));
    }
    objects.push(object("file", &[&file.account, &file.space, &file.id], Value::Object(fields))?);
    Ok(())
}

fn describe(state: &State, blobs: &Path, objects: &mut Vec<Object>) -> Result<()> {
    let mut spaces: BTreeMap<(String, String), Map<String, Value>> = BTreeMap::new();
    for (key, space) in state.spaces.iter() {
        spaces.insert(key.clone(), fields_of(space, &["account", "space"])?);
    }
    for key in &state.retired_spaces {
        spaces.entry(key.clone()).or_default();
    }
    for ((account, space), mut fields) in spaces {
        let retired = state.retired_spaces.contains(&(account.clone(), space.clone()));
        fields.insert("retired".into(), Value::Bool(retired));
        objects.push(object("space", &[&account, &space], Value::Object(fields))?);
    }
    for (name, target) in state.aliases.iter() {
        objects.push(object("alias", &[name], json!({ "space": target }))?);
    }
    for note in state.notes.values() {
        describe_note(note, objects)?;
    }
    for table in state.bases.values() {
        describe_table(table, objects)?;
    }
    for task in state.tasks.values() {
        describe_task(task, objects)?;
    }
    for ((account, space, id), dashboard) in state.dashboards.iter() {
        let fields = fields_of(dashboard, &["account", "space", "id"])?;
        objects.push(object("dashboard", &[account, space, id], Value::Object(fields))?);
    }
    for (account, space, id) in state.broken_dashboards.keys() {
        objects.push(object("broken_dashboard", &[account, space, id], json!({}))?);
    }
    let mut contents = Contents { dir: blobs, known: HashMap::new() };
    for file in state.files.values() {
        describe_file(file, &mut contents, objects)?;
    }
    Ok(())
}

/// Stored contents, each read once: `ok`, `missing` or `mismatch`.
struct Contents<'a> {
    dir: &'a Path,
    known: HashMap<String, &'static str>,
}

impl Contents<'_> {
    fn check(&mut self, sha: &str) -> Result<&'static str> {
        if let Some(state) = self.known.get(sha) {
            return Ok(state);
        }
        let state = match file_content(self.dir, sha)? {
            Content::Intact => "ok",
            Content::Missing => "missing",
            Content::Altered => "mismatch",
        };
        self.known.insert(sha.to_string(), state);
        Ok(state)
    }
}

fn fields_of<T: Serialize>(value: &T, without: &[&str]) -> Result<Map<String, Value>> {
    let Value::Object(mut fields) = serde_json::to_value(value)? else {
        return Err(Error::Refused("an exported object is not a map".into()));
    };
    for name in without {
        fields.remove(*name);
    }
    Ok(fields)
}

/// The value with every object key in order.
fn canonical(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<&String, Value> = map.iter().map(|(k, v)| (k, canonical(v))).collect();
            Value::Object(sorted.into_iter().map(|(k, v)| (k.clone(), v)).collect())
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

fn fingerprint(value: &Value) -> String {
    hex(&Sha256::digest(canonical(value).to_string().as_bytes()))
}

fn object(kind: &str, key: &[&String], value: Value) -> Result<Object> {
    let Value::Object(map) = &value else {
        return Err(Error::Refused("an exported object is not a map".into()));
    };
    Ok(Object {
        kind: kind.to_string(),
        key: key.iter().map(|part| (*part).clone()).collect(),
        hash: fingerprint(&value),
        fields: map.iter().map(|(name, value)| (name.clone(), fingerprint(value))).collect(),
    })
}

/// Write one object per line into a new file readable by its owner only.
pub fn write_export(path: &Path, objects: &[Object]) -> Result<()> {
    let mut out = BufWriter::new(create_private_file(path)?);
    for object in objects {
        serde_json::to_writer(&mut out, object)?;
        out.write_all(b"\n")?;
    }
    out.flush()?;
    Ok(())
}

pub fn read_export(path: &Path) -> Result<Vec<Object>> {
    let reader = BufReader::new(std::fs::File::open(path)?);
    let mut objects = Vec::new();
    for line in reader.lines() {
        objects.push(serde_json::from_str(&line?)?);
    }
    // An export always describes its log: an empty or cut file must not compare as equal.
    if !objects.iter().any(|object: &Object| object.kind == "log") {
        return Err(Error::Refused(format!("{} is not an export", path.display())));
    }
    Ok(objects)
}

/// Every missing, extra or different object, in order.
pub fn compare(first: &[Object], second: &[Object]) -> Vec<Difference> {
    let index = |objects: &[Object]| -> BTreeMap<(String, Vec<String>), Vec<Object>> {
        let mut map: BTreeMap<(String, Vec<String>), Vec<Object>> = BTreeMap::new();
        for object in objects {
            map.entry((object.kind.clone(), object.key.clone())).or_default().push(object.clone());
        }
        map
    };
    let (first, second) = (index(first), index(second));
    let mut differences = Vec::new();
    for ((kind, key), left) in &first {
        let Some(right) = second.get(&(kind.clone(), key.clone())) else {
            differences.push(Difference::Missing { kind: kind.clone(), key: key.clone() });
            continue;
        };
        if left != right {
            let empty = BTreeMap::new();
            let a = left.first().map(|o| &o.fields).unwrap_or(&empty);
            let b = right.first().map(|o| &o.fields).unwrap_or(&empty);
            let mut fields: Vec<String> = a
                .keys()
                .chain(b.keys())
                .filter(|name| a.get(*name) != b.get(*name))
                .cloned()
                .collect();
            fields.sort();
            fields.dedup();
            differences.push(Difference::Different { kind: kind.clone(), key: key.clone(), fields });
        }
    }
    for (kind, key) in second.keys() {
        if !first.contains_key(&(kind.clone(), key.clone())) {
            differences.push(Difference::Extra { kind: kind.clone(), key: key.clone() });
        }
    }
    differences
}
