// SPDX-License-Identifier: AGPL-3.0-only
//! Small file helpers shared by the harness manager: private directories and
//! files, atomic writes, and the scrubbing of text that goes to a log or a screen.

use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

/// Create a directory (and its parents) with the given mode.
pub fn make_dir(path: &Path, mode: u32) -> std::io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(mode).create(path)
}

/// Write a file with mode 0600 through a temporary file and a rename, so a
/// reader never sees half of it and the secret is never world readable.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_with_mode(path, bytes, 0o600)
}

pub fn write_with_mode(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    let parent = path.parent().ok_or_else(|| std::io::Error::other("no parent directory"))?;
    let temp = parent.join(format!(".{}.tmp-{}", path.file_name().and_then(|n| n.to_str()).unwrap_or("file"), uuid::Uuid::new_v4().simple()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// Mode bits of a path, for tests and checks.
pub fn mode_of(path: &Path) -> Option<u32> {
    std::fs::symlink_metadata(path).ok().map(|m| m.permissions().mode() & 0o7777)
}

const SECRET_PREFIXES: &[&str] = &["sk-", "sk_", "ghp_", "gho_", "github_pat_", "xox", "akia", "eyj", "bearer", "oc-", "key-", "sess-"];

/// Replace anything in a line that looks like a credential. It is a second line
/// of defence: the code does not put secrets in the lines it logs in the first place.
pub fn scrub(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, word) in text.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let lower = word.trim_matches(|c: char| !c.is_ascii_alphanumeric()).to_ascii_lowercase();
        let hex_like = word.len() >= 32 && word.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '=' | '+' | '/'));
        let prefixed = SECRET_PREFIXES.iter().any(|p| lower.starts_with(p)) && word.len() >= 12;
        if (hex_like && !word.starts_with("http")) || prefixed {
            out.push_str("[hidden]");
        } else {
            out.push_str(word);
        }
    }
    out
}

/// Cut text to a number of characters, with an ellipsis.
pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_files_are_0600_and_replaced_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secret.json");
        write_private(&path, b"one").unwrap();
        write_private(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        assert_eq!(mode_of(&path), Some(0o600));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "no temporary file is left");
    }

    #[test]
    fn credentials_do_not_survive_scrubbing() {
        let line = &format!("token {}-abcdefghijklmnop1234 and https://example.test/a?b=1 {}hbGciOiJIUzI1NiJ9abcdef", "sk", "eyJ");
        let clean = scrub(line);
        assert!(!clean.contains("sk-abc") && !clean.contains("eyJhbG"));
        assert!(clean.contains("https://example.test/a?b=1"));
        assert_eq!(scrub("installed 1.10.0 in 3 s"), "installed 1.10.0 in 3 s");
    }
}
