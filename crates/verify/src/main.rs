// SPDX-License-Identifier: AGPL-3.0-only
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use scribe_verify::{compare, copy_account, export_copy, export_copy_memory, memory_part, read_export, rehearse, synthetic, write_export, Result};

/// Prove that a memory core reads an account exactly like the current release.
#[derive(Parser)]
#[command(name = "scribe-verify", version)]
struct Cli {
    /// File holding the passphrase of an encrypted database.
    #[arg(long, global = true)]
    key_file: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Copy one account (database and file contents) without writing to it.
    Copy {
        /// The account database, `accounts/<id>/arcula.db`.
        #[arg(long)]
        db: PathBuf,
        /// New folder for the copy.
        #[arg(long)]
        out: PathBuf,
    },
    /// Verify the log of a copy, replay it and write one fingerprinted object per line.
    Export {
        #[arg(long)]
        copy: PathBuf,
        /// New file for the export.
        #[arg(long)]
        out: PathBuf,
    },
    /// Compare what the memory core reads with the replay of the current release: folders,
    /// aliases, notes and their versions, tables, rows and files. Exit code 1 when there is a
    /// difference.
    CheckMemory {
        #[arg(long)]
        copy: PathBuf,
    },
    /// Write through every command of the memory core, on made-up folders of a copy. The copy
    /// must then be read alike by the release to go back to.
    RehearseWrites {
        #[arg(long)]
        copy: PathBuf,
    },
    /// List every missing, extra or different object. Exit code 1 when there is one.
    Compare { first: PathBuf, second: PathBuf },
    /// Create a synthetic account.
    Generate {
        /// New folder for the account.
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 100)]
        notes: usize,
    },
}

fn run(cli: Cli) -> Result<bool> {
    let key = match &cli.key_file {
        Some(path) => Some(std::fs::read_to_string(path)?.trim_end_matches(['\r', '\n']).to_string()),
        None => None,
    };
    let key = key.as_deref();
    match cli.command {
        Command::Copy { db, out } => {
            let summary = copy_account(&db, &out, key)?;
            println!(
                "copied: database {} bytes, {} file contents, {} bytes",
                summary.database_bytes, summary.blobs, summary.blob_bytes
            );
        }
        Command::Export { copy, out } => {
            let objects = export_copy(&copy, key)?;
            write_export(&out, &objects)?;
            let mut kinds = std::collections::BTreeMap::new();
            for object in &objects {
                *kinds.entry(object.kind.as_str()).or_insert(0usize) += 1;
            }
            println!("chain ok; {} objects: {kinds:?}", objects.len());
        }
        Command::CheckMemory { copy } => {
            let current = memory_part(&export_copy(&copy, key)?);
            let memory = export_copy_memory(&copy, key)?;
            let differences = compare(&current, &memory);
            for difference in &differences {
                println!("{difference}");
            }
            println!("{} objects, {} difference(s)", current.len(), differences.len());
            return Ok(differences.is_empty());
        }
        Command::RehearseWrites { copy } => {
            let done = rehearse(&copy, key)?;
            println!("chain ok; {} events before, {} after; appended: {:?}", done.before, done.after, done.kinds);
        }
        Command::Compare { first, second } => {
            let differences = compare(&read_export(&first)?, &read_export(&second)?);
            for difference in &differences {
                println!("{difference}");
            }
            println!("{} difference(s)", differences.len());
            return Ok(differences.is_empty());
        }
        Command::Generate { out, notes } => {
            let events = synthetic::generate(&out, notes, key)?;
            println!("synthetic account: {events} events");
        }
    }
    Ok(true)
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("scribe-verify: {error}");
            ExitCode::from(2)
        }
    }
}
