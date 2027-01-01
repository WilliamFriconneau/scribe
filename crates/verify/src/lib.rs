// SPDX-License-Identifier: AGPL-3.0-only
//! Proof tool of the next memory core (#380): copy one account without writing to it, export
//! the state of the copy in a canonical form, and compare two exports object by object.
//!
//! An export holds identifiers and SHA-256 fingerprints, never the content of a note, a row or
//! a file. Identifiers and alias names can still be personal: keep reports out of repositories
//! and logs.

pub mod copy;
pub mod export;
pub mod rehearse;
pub mod synthetic;

pub use copy::{copy_account, CopySummary};
pub use rehearse::{rehearse, Rehearsal};
pub use export::{compare, export_copy, export_copy_memory, memory_part, read_export, write_export, Difference, Object};

/// File that marks a folder made by [`copy_account`] or [`synthetic::generate`]. The export
/// opens its database read-write (the release runs its schema migrations on open), so it
/// refuses any folder without this mark: a live account can never be exported by mistake.
pub const MARKER: &str = ".scribe-verify-copy";

/// Name of the account database inside an account folder.
pub const DATABASE: &str = "arcula.db";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Core(#[from] arcula_core::Error),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// New folder readable by its owner only; fails when it already exists.
pub(crate) fn create_private_dir(path: &std::path::Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// New file readable by its owner only; fails when it already exists.
pub(crate) fn create_private_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}
