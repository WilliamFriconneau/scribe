// SPDX-License-Identifier: AGPL-3.0-only
//! Where harnesses live on disk, and which version is current.
//!
//! ```text
//! <harness home>/<id>/<version>/        one verified install (never changed afterwards)
//! <harness home>/<id>/<version>/install.json   what was installed and how it was verified
//! <harness home>/<id>/current           symlink to the active version directory
//! <harness home>/<id>/state.json        current, previous and the history
//! ```
//!
//! The directory belongs to the server user and is created by it; nothing is
//! written outside it and nothing runs as another user.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use super::files::{make_dir, write_with_mode};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct State {
    pub current: Option<String>,
    pub previous: Option<String>,
    #[serde(default)]
    pub history: Vec<Event>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Event {
    pub at: i64,
    /// `installed`, `activated`, `rolled_back`, `removed`.
    pub what: String,
    pub version: String,
}

#[derive(Debug, Clone)]
pub struct Home {
    pub root: PathBuf,
}

/// A version string that is safe as a directory name.
pub fn plain_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 40
        && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
        && !version.starts_with('.')
}

impl Home {
    pub fn new(root: PathBuf) -> Self {
        Home { root }
    }

    pub fn dir(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    pub fn version_dir(&self, id: &str, version: &str) -> PathBuf {
        self.dir(id).join(version)
    }

    pub fn current_link(&self, id: &str) -> PathBuf {
        self.dir(id).join("current")
    }

    pub fn ensure(&self, id: &str) -> std::io::Result<()> {
        make_dir(&self.root, 0o755)?;
        make_dir(&self.dir(id), 0o755)
    }

    pub fn state(&self, id: &str) -> State {
        std::fs::read(self.dir(id).join("state.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, id: &str, state: &State) -> std::io::Result<()> {
        let bytes = serde_json::to_vec_pretty(state).map_err(std::io::Error::other)?;
        write_with_mode(&self.dir(id).join("state.json"), &bytes, 0o644)
    }

    /// Installed versions, by directory (a version with a record of its install).
    pub fn installed(&self, id: &str) -> Vec<String> {
        let mut found: Vec<String> = std::fs::read_dir(self.dir(id))
            .into_iter()
            .flatten()
            .flatten()
            // A real directory only: the `current` link points at one of them.
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && e.path().join("install.json").is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|v| plain_version(v))
            .collect();
        found.sort();
        found
    }

    fn point(&self, id: &str, version: &str) -> std::io::Result<()> {
        let link = self.current_link(id);
        let temp = self.dir(id).join(format!(".current-{}", uuid::Uuid::new_v4().simple()));
        std::os::unix::fs::symlink(version, &temp)?;
        std::fs::rename(&temp, &link).inspect_err(|_| {
            let _ = std::fs::remove_file(&temp);
        })
    }

    /// Make a verified install the current one. The previous current version
    /// becomes the rollback target.
    pub fn activate(&self, id: &str, version: &str, now: i64, what: &str) -> std::io::Result<()> {
        if !plain_version(version) || !self.version_dir(id, version).join("install.json").is_file() {
            return Err(std::io::Error::other("that version is not installed"));
        }
        let mut state = self.state(id);
        if state.current.as_deref() != Some(version) {
            state.previous = state.current.take();
            state.current = Some(version.to_string());
        }
        self.point(id, version)?;
        state.history.push(Event { at: now, what: what.into(), version: version.into() });
        let keep = state.history.len().saturating_sub(50);
        state.history.drain(..keep);
        self.save(id, &state)
    }

    /// Go back to the previous version. Returns the version now current.
    pub fn rollback(&self, id: &str, now: i64) -> std::io::Result<String> {
        let state = self.state(id);
        let target = state
            .previous
            .clone()
            .filter(|v| plain_version(v) && self.version_dir(id, v).join("install.json").is_file())
            .ok_or_else(|| std::io::Error::other("there is no previous version to go back to"))?;
        let current = state.current.clone();
        self.point(id, &target)?;
        let mut state = state;
        state.current = Some(target.clone());
        state.previous = current;
        state.history.push(Event { at: now, what: "rolled_back".into(), version: target.clone() });
        self.save(id, &state)?;
        Ok(target)
    }

    /// Delete a version that is neither current nor the rollback target.
    pub fn remove(&self, id: &str, version: &str, now: i64) -> std::io::Result<()> {
        let mut state = self.state(id);
        if !plain_version(version) || state.current.as_deref() == Some(version) || state.previous.as_deref() == Some(version) {
            return Err(std::io::Error::other("the current and the previous versions are kept"));
        }
        let dir = self.version_dir(id, version);
        if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
            return Err(std::io::Error::other("that version is not installed"));
        }
        std::fs::remove_dir_all(dir)?;
        state.history.push(Event { at: now, what: "removed".into(), version: version.into() });
        self.save(id, &state)
    }

    /// Absolute path of the executable of the current version, through the
    /// `current` link so that a rollback needs no change in the registry.
    pub fn current_executable(&self, id: &str, relative: &str) -> Option<PathBuf> {
        let state = self.state(id);
        state.current?;
        let path = self.current_link(id).join(relative);
        path.is_file().then_some(path)
    }
}

/// Free bytes on the file system of a path.
pub fn free_bytes(path: &Path) -> Option<u64> {
    let stat = rustix::fs::statvfs(path).ok()?;
    Some(stat.f_bavail.saturating_mul(stat.f_frsize))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_install(home: &Home, id: &str, version: &str) {
        let dir = home.version_dir(id, version);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("install.json"), "{}").unwrap();
        std::fs::write(dir.join("tool"), "x").unwrap();
    }

    #[test]
    fn activation_keeps_a_rollback_target_and_rollback_swaps() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path().to_path_buf());
        home.ensure("pi").unwrap();
        fake_install(&home, "pi", "1.0.0");
        fake_install(&home, "pi", "1.1.0");
        home.activate("pi", "1.0.0", 1, "installed").unwrap();
        home.activate("pi", "1.1.0", 2, "installed").unwrap();
        let state = home.state("pi");
        assert_eq!((state.current.as_deref(), state.previous.as_deref()), (Some("1.1.0"), Some("1.0.0")));
        assert!(home.current_executable("pi", "tool").unwrap().ends_with("current/tool"));
        assert_eq!(home.installed("pi"), ["1.0.0", "1.1.0"], "the `current` link is not a version");
        assert!(home.remove("pi", "current", 9).is_err(), "the link cannot be removed as a version");
        assert!(home.current_link("pi").exists());
        assert_eq!(home.rollback("pi", 3).unwrap(), "1.0.0");
        assert_eq!(std::fs::read_link(home.current_link("pi")).unwrap(), Path::new("1.0.0"));
        assert_eq!(home.state("pi").previous.as_deref(), Some("1.1.0"));
        assert!(home.remove("pi", "1.1.0", 4).is_err(), "the rollback target is kept");
    }

    #[test]
    fn nothing_installed_means_nothing_to_activate_or_roll_back() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path().to_path_buf());
        home.ensure("pi").unwrap();
        assert!(home.activate("pi", "1.0.0", 1, "installed").is_err());
        assert!(home.activate("pi", "../x", 1, "installed").is_err());
        assert!(home.rollback("pi", 1).is_err());
        assert!(home.current_executable("pi", "tool").is_none());
    }
}
