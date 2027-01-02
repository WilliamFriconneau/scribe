// SPDX-License-Identifier: AGPL-3.0-only
//! Write rehearsal (#384): every command of the memory core, applied to a copy. The copy is then
//! opened by the release to go back to, which must find the chain valid and export the same state.
//!
//! Only made-up folders, notes, tables and files are written; nothing of the account is read
//! beyond its name.

use std::collections::BTreeMap;
use std::path::Path;

use arcula_core::{BaseColumn, CardState, Command, Memory, NewFile, NewRow, NoteEdit, NoteText, Receipt, Store, TaskBy};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::export::copied_database;
use crate::{create_private_file, hex, Error, Result};

const ACTOR: &str = "rehearsal";

/// What a rehearsal appended to the log.
#[derive(Debug, PartialEq, Eq)]
pub struct Rehearsal {
    pub before: usize,
    pub after: usize,
    /// Events appended, by kind.
    pub kinds: BTreeMap<String, usize>,
}

struct Writer<'a> {
    store: Store,
    account: &'a str,
}

impl Writer<'_> {
    fn run(&mut self, commands: &[Command]) -> Result<Vec<Receipt>> {
        Ok(Memory::write(&mut self.store, self.account, ACTOR, commands)?)
    }

    /// One command, the identifier it wrote.
    fn one(&mut self, command: Command) -> Result<String> {
        let receipt = self.run(&[command])?.pop().and_then(|mut receipt| receipt.ids.pop());
        receipt.ok_or_else(|| Error::Refused("a command answered no identifier".into()))
    }
}

/// Write through the memory core into the copy in `dir`.
pub fn rehearse(dir: &Path, key: Option<&str>) -> Result<Rehearsal> {
    let path = copied_database(dir)?;
    let (account, before) = {
        let memory = Memory::read(&path, key)?;
        let account = memory.folders().first().map(|folder| folder.account.to_string());
        (account.ok_or_else(|| Error::Refused("the copy has no folder to name its account".into()))?, memory.events())
    };
    let store = match key {
        Some(key) => Store::open_with_key(&path, key)?,
        None => Store::open(&path)?,
    };
    let last_seq = store.events()?.last().map_or(0, |event| event.seq);
    let mut writer = Writer { store, account: &account };

    // Names no account uses, new at every run.
    let run = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let (first, second) = (format!("rehearsal-{run}-a"), format!("rehearsal-{run}-b"));
    let alias = format!("rehearsal-{run}");

    let folder = |name: &str, label: &str, parent: Option<&str>| Command::SaveFolder {
        folder: name.into(),
        label: Some(label.into()),
        parent: parent.map(str::to_string),
    };
    writer.run(&[folder(&first, "Rehearsal", None), folder(&second, "Target", Some(&first))])?;
    writer.run(&[folder(&second, "Rehearsal target", Some(&first))])?;

    let note = |id: &str, tags: &[&str], pinned: bool| Command::CreateNote {
        folder: first.clone(),
        id: Some(id.into()),
        text: NoteText {
            title: "Rehearsal".into(),
            body: "Made-up text, accents: é è ç".into(),
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            pinned,
            ..Default::default()
        },
    };
    let (kept, state) = (format!("{alias}-kept"), format!("{alias}-state"));
    writer.run(&[note(&kept, &["rehearsal"], true), note(&state, &["etat"], false)])?;
    writer.one(Command::EditNote {
        folder: first.clone(),
        note: kept.clone(),
        edit: NoteEdit { body: Some("Edited".into()), ..Default::default() },
    })?;
    writer.one(Command::SetAlias { alias: alias.clone(), note: Some(kept.clone()) })?;
    let newer = writer.one(Command::ReplaceNote {
        folder: first.clone(),
        note: kept,
        id: None,
        title: "Rehearsal, new version".into(),
        body: "Replaced".into(),
        tags: None,
        source: None,
    })?;
    writer.run(&[
        Command::ConfirmNote { folder: first.clone(), note: state.clone() },
        Command::RetractNote { folder: first.clone(), note: state.clone() },
        Command::RestoreNote { folder: first.clone(), note: state.clone() },
        Command::MoveNote { folder: first.clone(), note: newer, to: second.clone() },
        Command::SetAlias { alias, note: None },
    ])?;

    let columns = vec![
        BaseColumn { name: "day".into(), kind: "date".into(), required: true },
        BaseColumn { name: "count".into(), kind: "number".into(), required: false },
    ];
    let create = Command::CreateTable { folder: first.clone(), name: "Rehearsal".into(), columns };
    let table = writer.one(create.clone())?;
    let values = |count: f64| json!({ "day": "2026-01-31", "count": count }).as_object().cloned().unwrap_or_default();
    let row = |count: f64, origin: Option<&str>| NewRow {
        values: values(count),
        origin: origin.map(|id| (ACTOR.to_string(), id.to_string())),
        author: ACTOR.into(),
        source: "mcp".into(),
        ..Default::default()
    };
    // A decimal number that does not keep its last digit through every parser. Both rows have an
    // origin, so sending them again adds nothing.
    let rows = vec![row(0.1 + 0.2, Some("one")), row(2.0, Some("two"))];
    let added = writer.run(&[Command::AddRows { table: table.clone(), rows: rows.clone() }])?.remove(0).ids;
    writer.run(&[Command::AddRows { table: table.clone(), rows }])?;
    let replaced = writer.one(Command::ReplaceRow {
        row: added[0].clone(),
        values: values(1.5),
        author: ACTOR.into(),
        source: "mcp".into(),
        reason: "rehearsal".into(),
    })?;
    let retire = |row: &str| Command::RetireRow { row: row.into(), reason: "rehearsal".into() };
    writer.run(&[retire(&replaced), retire(&added[1]), Command::DropTable { table, reason: "rehearsal".into() }])?;
    writer.one(create)?;

    let store_file = |writer: &mut Writer, content: &str, replaces: Option<String>| -> Result<String> {
        let sha256 = hex(&Sha256::digest(content.as_bytes()));
        let shard = dir.join("blobs").join(&sha256[..2]);
        std::fs::create_dir_all(&shard)?;
        if !shard.join(&sha256).exists() {
            std::io::Write::write_all(&mut create_private_file(&shard.join(&sha256))?, content.as_bytes())?;
        }
        writer.one(Command::StoreFile {
            folder: first.clone(),
            file: NewFile {
                name: "rehearsal.txt".into(),
                mime: "text/plain".into(),
                size: content.len() as u64,
                sha256,
                note: Some("rehearsal".into()),
                replaces,
                ..Default::default()
            },
        })
    };
    let old = store_file(&mut writer, "first rehearsal content", None)?;
    let new = store_file(&mut writer, "second rehearsal content", Some(old))?;
    writer.one(Command::RetireFile { file: new, reason: "rehearsal".into() })?;

    // The first task command brings the cards of the account into the log.
    let add = |title: &str| Command::AddTask {
        folder: first.clone(),
        title: title.into(),
        body: "Made-up text".into(),
        priority: 1,
        due: None,
        repeats: None,
    };
    let task = writer.one(add("Rehearsal"))?;
    let dropped = writer.one(add("Rehearsal, retired"))?;
    let by = TaskBy::Person;
    writer.run(&[
        Command::MoveTask { task: task.clone(), state: CardState::ToCheck, by: by.clone() },
        Command::AssignTask { task: task.clone(), assignee: Some(ACTOR.into()), by: by.clone() },
        Command::BlockTask { task: task.clone(), reason: Some("rehearsal".into()), by: by.clone() },
        Command::BlockTask { task: task.clone(), reason: None, by: by.clone() },
        Command::CommentTask { task, body: "Made-up comment".into() },
        Command::RetireTask { task: dropped, reason: "rehearsal".into(), by },
    ])?;
    // Log and card tables say the same, field by field.
    let tasks = writer.store.reconcile_tasks(&account, false)?;
    if !tasks.differences.is_empty() {
        return Err(Error::Refused(format!("{} tasks differ between the log and the tables", tasks.differences.len())));
    }

    // The first exchange command brings the chat of the account into the log.
    #[cfg(feature = "bots")]
    exchanges(&mut writer, &first)?;

    let leaf = format!("rehearsal-{run}-c");
    writer.run(&[folder(&leaf, "Empty", Some(&first))])?;
    writer.one(Command::RetireFolder { folder: leaf })?;

    writer.store.verify_chain()?;
    let mut kinds = BTreeMap::new();
    for event in writer.store.events()?.iter().filter(|event| event.seq > last_seq) {
        *kinds.entry(event.kind.as_str().to_string()).or_insert(0) += 1;
    }
    let after = Memory::read(&path, key)?.events();
    Ok(Rehearsal { before, after, kinds })
}

/// A made-up turn of a bot: a question, a run, its answer and an approval.
#[cfg(feature = "bots")]
fn exchanges(writer: &mut Writer, folder: &str) -> Result<()> {
    let post = |role: &str, text: &str, run: Option<i64>| Command::PostMessage {
        folder: folder.into(),
        role: role.into(),
        text: text.into(),
        run,
    };
    writer.one(post("user", "Made-up question", None))?;
    let start = Command::StartRun { folder: folder.into(), provider: ACTOR.into(), model: None, parent: None };
    let run: i64 = writer.one(start)?.parse().map_err(|_| Error::Refused("a run without a number".into()))?;
    writer.one(post("assistant", "Made-up answer, accents: é è ç", Some(run)))?;
    writer.run(&[
        Command::FinishRun {
            run,
            end: arcula_core::bots::write::RunEnd::Failed,
            input_tokens: 3,
            output_tokens: 2,
            error: Some("Made-up failure".into()),
        },
        Command::AnswerWidget {
            folder: folder.into(),
            widget: format!("r{run}-rehearsal"),
            kind: "approval".into(),
            action: "allow".into(),
        },
    ])?;
    // Log and chat tables say the same, field by field and text by text.
    let report = writer.store.reconcile_exchanges(writer.account, false)?;
    if !report.differences.is_empty() {
        return Err(Error::Refused(format!("{} exchanges differ between the log and the tables", report.differences.len())));
    }
    Ok(())
}
