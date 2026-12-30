// SPDX-License-Identifier: AGPL-3.0-only
//! Import of the provider keys of a previous tool.
//!
//! A previous harness kept API keys in a key store (a file, or a folder of files, readable only by
//! a privileged user). This module reads such a store, picks the keys of **known model providers**
//! from an allow-list, and writes them into one pi account of the account store (write-only,
//! mode 0600). Everything else in the store (cloud, wiki or password entries) is never listed,
//! never kept and never touched: the report only counts how many entries were ignored.
//!
//! Subscription sign-ins (Claude, Codex) are not copied: two tools sharing one refresh token would
//! invalidate each other, so those are redone once through the guided sign-in.
//!
//! A value is held in a [`Secret`] whose `Debug` is redacted, is passed to the account store and is
//! dropped. No report, log or error contains one.
//!
//! The store format is not documented by the previous tool and was not observed here: the reader
//! accepts a JSON object (`{"NAME": "value"}` or `{"NAME": {"value": "..."}}`), dotenv lines
//! (`NAME=value`), or a folder with one file per entry (the file name is the entry name when its
//! content has no `=` and is not JSON). A store in another format, or an encrypted one, reads as
//! "no key found" and the report says so.

use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use super::accounts::Store;

/// Environment variable naming the key store of the previous tool (an absolute path).
pub const ENV_VAULT: &str = "ARCULA_BOTS_LEGACY_VAULT";
/// Id and label of the pi account that receives the imported keys.
pub const ACCOUNT_ID: &str = "legacy-import";
pub const ACCOUNT_LABEL: &str = "Imported keys";
/// Name of the report file kept next to the accounts (names only).
pub const REPORT_FILE: &str = "legacy-import-report.json";

const MAX_FILES: usize = 200;
const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// Entry names that are model provider keys, and the provider name pi uses for each.
pub const PROVIDER_KEYS: &[(&str, &str)] = &[
    ("OPENCODE_API_KEY", "opencode-go"),
    ("MISTRAL_API_KEY", "mistral"),
    ("ANTHROPIC_API_KEY", "anthropic"),
    ("OPENAI_API_KEY", "openai"),
    ("DEEPSEEK_API_KEY", "deepseek"),
    ("GROQ_API_KEY", "groq"),
    ("XAI_API_KEY", "xai"),
    ("GEMINI_API_KEY", "google"),
    ("GOOGLE_API_KEY", "google"),
];

/// A key value. Never printed.
pub struct Secret(String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// One provider key the store holds. Names only.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub provider: String,
    /// The pi account already holds this provider.
    pub present_before: bool,
    /// Written by this run.
    pub imported: bool,
    /// Why it was not imported, when it was asked for.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Report {
    pub at: i64,
    pub dry_run: bool,
    pub vault_readable: bool,
    pub account: String,
    pub found: Vec<Entry>,
    /// Entries of the store that are not provider keys: counted, never named.
    pub ignored: usize,
}

/// Whether the path can be read by this process (a folder is listed, a file is opened).
pub fn readable(path: &Path) -> bool {
    if path.is_dir() {
        std::fs::read_dir(path).is_ok()
    } else {
        std::fs::File::open(path).is_ok()
    }
}

fn parse_text(text: &str, out: &mut Vec<(String, Secret)>) -> bool {
    let trimmed = text.trim();
    if trimmed.starts_with('{') {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(trimmed) {
            for (name, value) in map {
                let text = match &value {
                    Value::String(s) => Some(s.clone()),
                    Value::Object(o) => o.get("value").and_then(Value::as_str).map(String::from),
                    _ => None,
                };
                if let Some(text) = text {
                    out.push((name, Secret(text)));
                }
            }
            return true;
        }
        return false;
    }
    let mut any = false;
    for line in trimmed.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        if let Some((name, value)) = line.split_once('=') {
            let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
            out.push((name.trim().to_string(), Secret(value.to_string())));
            any = true;
        }
    }
    any
}

/// Every `(name, value)` of the store. Unreadable files are skipped.
pub fn read_store(path: &Path) -> std::io::Result<Vec<(String, Secret)>> {
    if !path.exists() {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    let mut out = Vec::new();
    let mut files = Vec::new();
    if path.is_dir() {
        for entry in std::fs::read_dir(path)?.flatten().take(MAX_FILES) {
            let p = entry.path();
            if p.is_file() && entry.metadata().map(|m| m.len() <= MAX_FILE_BYTES).unwrap_or(false) {
                files.push(p);
            }
        }
    } else {
        files.push(path.to_path_buf());
    }
    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        if !parse_text(&text, &mut out) {
            // One value per file: the file name is the entry name.
            let name = file.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
            let value = text.trim().to_string();
            if !name.is_empty() && !value.is_empty() && !value.contains(char::is_whitespace) {
                out.push((name, Secret(value)));
            }
        }
    }
    Ok(out)
}

fn provider_of(name: &str) -> Option<&'static str> {
    let wanted = name.trim().to_ascii_uppercase();
    PROVIDER_KEYS.iter().find(|(n, _)| *n == wanted).map(|(_, p)| *p)
}

/// Read the store and, unless `dry_run`, import the keys named in `only` (all provider keys when
/// `only` is empty) into the pi account `legacy-import` of `scope`.
pub fn run(accounts: &Store, scope: &str, vault: &Path, only: &[String], dry_run: bool, now: i64) -> Result<Report, String> {
    let entries = read_store(vault).map_err(|e| format!("the key store cannot be read ({})", e.kind()))?;
    let existing = accounts.describe(scope, ACCOUNT_ID).map(|a| a.providers).unwrap_or_default();
    let wanted: Vec<String> = only.iter().map(|n| n.trim().to_ascii_uppercase()).collect();
    let mut found: Vec<Entry> = Vec::new();
    let mut ignored = 0usize;
    for (name, secret) in entries {
        let Some(provider) = provider_of(&name) else {
            ignored += 1;
            continue;
        };
        let upper = name.trim().to_ascii_uppercase();
        if found.iter().any(|e| e.name == upper) {
            continue;
        }
        let chosen = wanted.is_empty() || wanted.contains(&upper);
        let mut entry = Entry { name: upper, provider: provider.to_string(), present_before: existing.iter().any(|p| p == provider), imported: false, error: None };
        if chosen && !dry_run {
            match accounts.put_api_key(scope, ACCOUNT_ID, ACCOUNT_LABEL, "pi", provider, &secret.0, now) {
                Ok(_) => entry.imported = true,
                Err(invalid) => entry.error = Some(format!("{}: {}", invalid.field, invalid.message)),
            }
        }
        found.push(entry);
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Report { at: now, dry_run, vault_readable: true, account: ACCOUNT_ID.into(), found, ignored })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn store(dir: &Path) -> Store {
        Store::new(dir.join("providers"))
    }

    #[test]
    fn imports_provider_keys_only_and_never_reports_a_value_or_another_name() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        std::fs::write(vault.join("env"), "OPENCODE_API_KEY=oc-test-key-value-1\nMISTRAL_API_KEY=\"mistral-test-key-2\"\nCLOUDFLARE_API_TOKEN=cf-test-token-3\n").unwrap();
        std::fs::write(vault.join("WIKI_TOKEN"), "wiki-test-token-4").unwrap();
        let accounts = store(tmp.path());
        let report = run(&accounts, "scope", &vault, &[], false, 10).unwrap();
        let names: Vec<&str> = report.found.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["MISTRAL_API_KEY", "OPENCODE_API_KEY"]);
        assert_eq!(report.ignored, 2);
        assert!(report.found.iter().all(|e| e.imported));
        let text = serde_json::to_string(&report).unwrap();
        for leak in ["oc-test-key", "mistral-test-key", "CLOUDFLARE", "WIKI", "cf-test", "wiki-test"] {
            assert!(!text.contains(leak), "report leaks {leak}");
        }
        let account = accounts.describe("scope", ACCOUNT_ID).unwrap();
        assert!(account.credentials_present);
        assert_eq!(account.providers, ["mistral", "opencode-go"]);
        let file = accounts.dir("scope", ACCOUNT_ID).join("auth.json");
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        let body = std::fs::read_to_string(&file).unwrap();
        assert!(body.contains("oc-test-key-value-1") && !body.contains("cf-test-token-3"));
    }

    #[test]
    fn dry_run_writes_nothing_and_only_filters() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("keys.json");
        std::fs::write(&vault, r#"{"OPENCODE_API_KEY":"oc-test-key-value-1","MISTRAL_API_KEY":{"value":"mistral-test-key-2"},"DB_PASSWORD":"x"}"#).unwrap();
        let accounts = store(tmp.path());
        let report = run(&accounts, "scope", &vault, &[], true, 10).unwrap();
        assert_eq!(report.found.len(), 2);
        assert!(report.found.iter().all(|e| !e.imported));
        assert!(accounts.describe("scope", ACCOUNT_ID).is_none());
        let report = run(&accounts, "scope", &vault, &["mistral_api_key".into()], false, 10).unwrap();
        let imported: Vec<&str> = report.found.iter().filter(|e| e.imported).map(|e| e.name.as_str()).collect();
        assert_eq!(imported, ["MISTRAL_API_KEY"]);
        assert_eq!(accounts.describe("scope", ACCOUNT_ID).unwrap().providers, ["mistral"]);
        // A second run sees what is there.
        let again = run(&accounts, "scope", &vault, &[], true, 11).unwrap();
        assert!(again.found.iter().any(|e| e.name == "MISTRAL_API_KEY" && e.present_before));
    }

    #[test]
    fn a_missing_store_is_an_error_without_a_path_in_it() {
        let tmp = tempfile::tempdir().unwrap();
        let error = run(&store(tmp.path()), "s", &tmp.path().join("absent"), &[], true, 1).unwrap_err();
        assert!(!error.contains("absent"));
    }
}
