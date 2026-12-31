// SPDX-License-Identifier: AGPL-3.0-only
//! Consistent copy of one account. The source database is opened read-only and copied with the
//! SQLite online backup in a single step, so the copy is one point in time while the server
//! keeps writing. File contents are copied after the database: a content is written before the
//! event that names it, so every file of the copied log is already on disk.

use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OpenFlags};

use crate::{create_private_dir, create_private_file, Error, Result, DATABASE, MARKER};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CopySummary {
    pub database_bytes: u64,
    pub blobs: usize,
    pub blob_bytes: u64,
}

/// Copy the account database `source` (and the `blobs` folder next to it) into the new folder
/// `out`. `key` is the passphrase of an encrypted database; the copy keeps the same one.
pub fn copy_account(source: &Path, out: &Path, key: Option<&str>) -> Result<CopySummary> {
    if !source.is_file() {
        return Err(Error::Refused(format!("no database at {}", source.display())));
    }
    let account_dir = source.parent().unwrap_or(Path::new(".")).canonicalize_or_dot()?;
    let out_parent = out.parent().unwrap_or(Path::new(".")).canonicalize_or_dot()?;
    if out_parent.starts_with(&account_dir) {
        return Err(Error::Refused("the copy cannot be inside the source account".into()));
    }
    create_private_dir(out)?;

    let read_only = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    read_only.busy_timeout(Duration::from_secs(30))?;
    let target_path = out.join(DATABASE);
    drop(create_private_file(&target_path)?);
    let mut target = Connection::open(&target_path)?;
    if let Some(key) = key {
        read_only.pragma_update(None, "key", key)?;
        target.pragma_update(None, "key", key)?;
    }
    {
        let backup = Backup::new(&read_only, &mut target)?;
        let mut attempts = 0;
        loop {
            match backup.step(-1)? {
                StepResult::Done => break,
                _ if attempts < 600 => {
                    attempts += 1;
                    std::thread::sleep(Duration::from_millis(50));
                }
                _ => return Err(Error::Refused("the source database stayed busy".into())),
            }
        }
    }
    drop(target);

    let mut summary = CopySummary { database_bytes: std::fs::metadata(&target_path)?.len(), ..Default::default() };
    let blobs = account_dir.join("blobs");
    if blobs.is_dir() {
        copy_tree(&blobs, &out.join("blobs"), &mut summary)?;
    }
    drop(create_private_file(&out.join(MARKER))?);
    Ok(summary)
}

trait CanonicalizeOrDot {
    fn canonicalize_or_dot(&self) -> std::io::Result<std::path::PathBuf>;
}

impl CanonicalizeOrDot for Path {
    fn canonicalize_or_dot(&self) -> std::io::Result<std::path::PathBuf> {
        if self.as_os_str().is_empty() {
            Path::new(".").canonicalize()
        } else {
            self.canonicalize()
        }
    }
}

/// Regular files and folders only: links are not followed. A file removed while the copy runs
/// is skipped; the export then reports it as missing.
fn copy_tree(from: &Path, to: &Path, summary: &mut CopySummary) -> Result<()> {
    create_private_dir(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target, summary)?;
        } else if kind.is_file() {
            match std::fs::copy(entry.path(), &target) {
                Ok(bytes) => {
                    summary.blobs += 1;
                    summary.blob_bytes += bytes;
                }
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(())
}
