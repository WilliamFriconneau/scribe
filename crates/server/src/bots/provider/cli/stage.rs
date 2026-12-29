// SPDX-License-Identifier: AGPL-3.0-only
//! The directories of one agent session, and the credentials handed to it.
//!
//! The write guard of #266 makes the workspace root read only: an agent can
//! only write `work/` and `tmp/`. Each session therefore gets:
//!
//! ```text
//! <workspace>/work/<uuid>/            working directory of the agent (kept:
//!                                     it holds the work)
//! <workspace>/tmp/scribe-session-<uuid>/
//!     config/   config directory of the CLI: credentials, settings, session
//!               transcripts, MCP file (removed when the session closes)
//!     home/     HOME of the CLI; it must stay empty (the scanner watches it)
//!     tmp/ xdg/ scratch and XDG directories
//! ```
//!
//! The credentials never live in the workspace for good. The owner keeps them
//! in a directory under the provider home, owned by the server user and
//! outside the sandbox. At session start the server copies the files the CLI
//! needs into `config/`; at the end it copies back a refreshed token file if
//! the CLI changed it, after checking that it is still a small JSON object.
//! Then the session directory is deleted, and with it every transcript and every native
//! memory file the CLI wrote there (#266).

use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

/// Largest credential file accepted, in bytes.
pub const MAX_CREDENTIAL_BYTES: u64 = 1024 * 1024;

/// A file to create in the config directory before start.
#[derive(Debug)]
pub struct StagedFile {
    /// Path relative to the config directory.
    pub rel: PathBuf,
    pub contents: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct SessionDirs {
    pub root: PathBuf,
    pub work: PathBuf,
    pub config: PathBuf,
    pub home: PathBuf,
    pub tmp: PathBuf,
    /// Base of the XDG directories (`cache`, `state`, `data`, `config`).
    pub xdg: PathBuf,
}

/// Where the credentials of a provider are kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CredentialSource {
    /// A directory holding the files the CLI needs (its own config directory).
    Dir(PathBuf),
    /// One file, used as the first credential file of the dialect.
    File(PathBuf),
}

#[derive(Debug, thiserror::Error)]
pub enum RefError {
    #[error("a credential reference must be a relative path")]
    Absolute,
    #[error("a credential reference may not contain `..` or empty parts")]
    Traversal,
    #[error("a credential reference may only use letters, digits and `-_.`")]
    Characters,
    #[error("a credential reference is at most 200 characters")]
    Long,
    #[error("the credential reference is empty")]
    Empty,
}

/// Resolve a credential reference against the provider home. The reference is
/// a relative path (a pointer, never a secret); the result stays inside `home`.
pub fn resolve_reference(home: &Path, reference: &str) -> Result<PathBuf, RefError> {
    if reference.is_empty() {
        return Err(RefError::Empty);
    }
    if reference.len() > 200 {
        return Err(RefError::Long);
    }
    if reference.starts_with('/') {
        return Err(RefError::Absolute);
    }
    let path = Path::new(reference);
    let mut out = home.to_path_buf();
    for part in path.components() {
        match part {
            Component::Normal(p) => {
                let p = p.to_string_lossy();
                if p.starts_with('.') && p.len() <= 2 {
                    return Err(RefError::Traversal);
                }
                if !p
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                {
                    return Err(RefError::Characters);
                }
                out.push(&*p);
            }
            _ => return Err(RefError::Traversal),
        }
    }
    if reference.ends_with('/') || reference.contains("//") {
        return Err(RefError::Traversal);
    }
    Ok(out)
}

#[derive(Debug, PartialEq, Eq)]
pub enum SyncOutcome {
    Unchanged,
    Updated(String),
    Rejected(String, String),
}

/// The staged directories of a session and what was copied in.
pub struct Staged {
    pub dirs: SessionDirs,
    source: Option<CredentialSource>,
    /// Name, and the bytes that were copied in, of the files that are copied back.
    baseline: Vec<(String, Option<Vec<u8>>)>,
}

fn private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        private_dir(parent)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Read a regular file (never through a symbolic link), bounded.
fn read_regular(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !meta.is_file() || meta.len() > MAX_CREDENTIAL_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "not a regular file of acceptable size",
        ));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_CREDENTIAL_BYTES)
        .read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

impl Staged {
    /// Create the tree and copy the credential files in.
    ///
    /// `copy_in` and `copy_back` are the dialect's file names. A missing
    /// credential file is not an error here (the caller checks that earlier
    /// with [`missing_credentials`]).
    pub fn create(
        workspace: &Path,
        session: &str,
        source: Option<&CredentialSource>,
        copy_in: &[&str],
        copy_back: &[&str],
    ) -> std::io::Result<Staged> {
        let root = workspace.join("tmp").join(format!("scribe-session-{session}"));
        let dirs = SessionDirs {
            work: workspace.join("work").join(session),
            config: root.join("config"),
            home: root.join("home"),
            tmp: root.join("tmp"),
            xdg: root.join("xdg"),
            root,
        };
        for dir in [&dirs.work, &dirs.config, &dirs.home, &dirs.tmp, &dirs.xdg] {
            private_dir(dir)?;
        }
        let mut baseline = Vec::new();
        if let Some(source) = source {
            for (index, name) in copy_in.iter().enumerate() {
                let from = match source {
                    CredentialSource::Dir(dir) => dir.join(name),
                    CredentialSource::File(file) if index == 0 => file.clone(),
                    CredentialSource::File(_) => continue,
                };
                if let Some(bytes) = read_regular(&from)? {
                    write_private(&dirs.config.join(name), &bytes)?;
                    if copy_back.contains(name) {
                        baseline.push((name.to_string(), Some(bytes)));
                    }
                }
            }
        }
        Ok(Staged {
            dirs,
            source: source.cloned(),
            baseline,
        })
    }

    pub fn write_files(&self, files: &[StagedFile]) -> std::io::Result<()> {
        for file in files {
            if file.rel.is_absolute()
                || file
                    .rel
                    .components()
                    .any(|c| !matches!(c, Component::Normal(_)))
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "a staged file path must be relative and plain",
                ));
            }
            write_private(&self.dirs.config.join(&file.rel), &file.contents)?;
        }
        Ok(())
    }

    /// Copy a refreshed credential file back to its source. A file that
    /// disappeared, did not change, or is not a small JSON object is left
    /// alone, so an agent cannot damage the stored credentials by writing
    /// garbage into its copy.
    pub fn sync_back(&mut self) -> Vec<SyncOutcome> {
        let mut outcomes = Vec::new();
        let Some(source) = self.source.clone() else {
            return outcomes;
        };
        for (index, (name, original)) in self.baseline.iter_mut().enumerate() {
            let now = match read_regular(&self.dirs.config.join(&*name)) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => continue,
                Err(e) => {
                    outcomes.push(SyncOutcome::Rejected(name.clone(), e.to_string()));
                    continue;
                }
            };
            if original.as_deref() == Some(&now[..]) {
                outcomes.push(SyncOutcome::Unchanged);
                continue;
            }
            let valid = serde_json::from_slice::<serde_json::Value>(&now)
                .map(|v| v.is_object())
                .unwrap_or(false);
            if !valid {
                outcomes.push(SyncOutcome::Rejected(
                    name.clone(),
                    "not a JSON object".into(),
                ));
                continue;
            }
            let target = match &source {
                CredentialSource::Dir(dir) => dir.join(&*name),
                CredentialSource::File(file) if index == 0 => file.clone(),
                CredentialSource::File(_) => continue,
            };
            let tmp = target.with_extension(format!("tmp-{}", std::process::id()));
            let done = write_private(&tmp, &now).and_then(|()| std::fs::rename(&tmp, &target));
            match done {
                Ok(()) => {
                    *original = Some(now);
                    outcomes.push(SyncOutcome::Updated(name.clone()));
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&tmp);
                    outcomes.push(SyncOutcome::Rejected(name.clone(), e.kind().to_string()));
                }
            }
        }
        outcomes
    }

    /// Remove everything the CLI kept for this session except the work directory.
    pub fn remove_config(&self) {
        let _ = std::fs::remove_dir_all(&self.dirs.root);
    }
}

/// The credential files that the source lacks. Empty means ready.
pub fn missing_credentials(source: Option<&CredentialSource>, needed: &[&str]) -> Vec<String> {
    let Some(source) = source else {
        return needed.iter().map(|s| s.to_string()).collect();
    };
    match source {
        CredentialSource::Dir(dir) => needed
            .iter()
            .filter(|name| !dir.join(name).is_file())
            .map(|s| s.to_string())
            .collect(),
        CredentialSource::File(file) => {
            if file.is_file() {
                Vec::new()
            } else {
                needed.iter().take(1).map(|s| s.to_string()).collect()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_stay_inside_the_home() {
        let home = Path::new("/srv/providers/x");
        assert_eq!(
            resolve_reference(home, "pi-agent").unwrap(),
            Path::new("/srv/providers/x/pi-agent")
        );
        assert_eq!(
            resolve_reference(home, "a/b.c").unwrap(),
            Path::new("/srv/providers/x/a/b.c")
        );
        for bad in ["", "/etc", "../x", "a/../b", "a//b", "a b", "a/", "./a", "a?b"] {
            assert!(resolve_reference(home, bad).is_err(), "{bad:?}");
        }
        assert!(resolve_reference(home, &"a".repeat(201)).is_err());
    }

    #[test]
    fn credentials_are_staged_refreshed_and_removed() {
        let src = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("auth.json"), br#"{"k":1}"#).unwrap();
        let source = CredentialSource::Dir(src.path().to_path_buf());
        let mut staged =
            Staged::create(ws.path(), "s1", Some(&source), &["auth.json"], &["auth.json"]).unwrap();
        let copy = staged.dirs.config.join("auth.json");
        assert_eq!(std::fs::read(&copy).unwrap(), br#"{"k":1}"#);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&copy).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(staged.sync_back(), vec![SyncOutcome::Unchanged]);

        std::fs::write(&copy, b"garbage").unwrap();
        assert!(matches!(
            staged.sync_back().as_slice(),
            [SyncOutcome::Rejected(..)]
        ));
        assert_eq!(
            std::fs::read(src.path().join("auth.json")).unwrap(),
            br#"{"k":1}"#
        );

        std::fs::write(&copy, br#"{"k":2}"#).unwrap();
        assert_eq!(
            staged.sync_back(),
            vec![SyncOutcome::Updated("auth.json".into())]
        );
        assert_eq!(
            std::fs::read(src.path().join("auth.json")).unwrap(),
            br#"{"k":2}"#
        );

        std::fs::write(staged.dirs.work.join("result.txt"), b"x").unwrap();
        staged.remove_config();
        assert!(!staged.dirs.config.exists());
        assert!(staged.dirs.work.join("result.txt").exists());
    }

    #[test]
    fn symbolic_links_and_missing_files_are_not_followed() {
        let src = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let secret = src.path().join("elsewhere");
        std::fs::write(&secret, b"{}").unwrap();
        std::os::unix::fs::symlink(&secret, src.path().join("auth.json")).unwrap();
        let source = CredentialSource::Dir(src.path().to_path_buf());
        assert!(Staged::create(ws.path(), "s", Some(&source), &["auth.json"], &[]).is_err());
        assert_eq!(
            missing_credentials(Some(&source), &["nope.json"]),
            vec!["nope.json".to_string()]
        );
        assert_eq!(missing_credentials(None, &["a"]), vec!["a".to_string()]);
    }
}
