// SPDX-License-Identifier: AGPL-3.0-only
//! Provider configuration of the bots module (#264, backend): validation of
//! the registry rows and the construction of a provider from a row.
//!
//! A row never holds a secret. Credentials live in files under the provider
//! home (`ARCULA_BOTS_PROVIDERS_HOME`, owned by the server user, for example
//! `/var/lib/arcula/providers/`); a row only points at them with a relative
//! `credential_ref`. Every field is checked here, unknown fields are refused,
//! and a value that looks like a secret is refused wherever it could go.

use arcula_core::bots::providers::ProviderRow;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::provider::cli::claude::{self, ClaudeDialect};
use super::provider::cli::codex::{self, CodexDialect};
use super::provider::cli::opencode::{self, OpenCodeDialect};
use super::provider::cli::pi::{self, PiDialect};
use super::provider::cli::stage::{resolve_reference, CredentialSource};
use super::provider::cli::version::{PolicyMode, Version};
use super::provider::cli::{CliProvider, CliSettings, Dialect, MemoryBinding};
use super::provider::SecretRedactor;
use super::sandbox::{
    probe, AdminOverride, Availability, Confinement, FileJournal, ProviderKind, SandboxError,
};

/// Environment variable naming the provider home.
pub const ENV_PROVIDERS_HOME: &str = "ARCULA_BOTS_PROVIDERS_HOME";
/// Environment variable naming where the workspaces of provider tests are made.
pub const ENV_WORKSPACE_ROOT: &str = "ARCULA_BOTS_WORKSPACE_ROOT";
/// Environment variable naming the server program that runs the sandbox helper and the scoped
/// memory process (default: the running program). Tests that are not the server set it.
pub const ENV_SERVER_EXE: &str = "ARCULA_BOTS_SERVER_EXE";
/// Environment variable naming where harnesses are installed (the harness manager).
pub const ENV_HARNESS_HOME: &str = "ARCULA_BOTS_HARNESS_HOME";

pub const KINDS: &[&str] = &["pi", "claude", "opencode", "codex", "demo"];
pub const VERSION_POLICIES: &[&str] = &["warn", "refuse_newer", "pin"];

const SECRET_PREFIXES: &[&str] = &[
    "sk-", "sk_", "ghp_", "gho_", "github_pat_", "xox", "akia", "eyj", "bearer ", "oc-", "key-",
];

/// Where things are, read once from the environment.
#[derive(Clone, Debug, Default)]
pub struct ProvidersConfig {
    pub home: Option<PathBuf>,
    pub workspace_root: PathBuf,
    pub admin: AdminOverride,
    pub server_exe: Option<PathBuf>,
    /// Where the harness manager installs programs (readable by the sandbox).
    pub harness_home: Option<PathBuf>,
    /// Test seam: download from this base instead of the package registry. Not
    /// readable from the environment, so a deployment cannot be redirected.
    pub registry_base: Option<String>,
    /// Test seam: a catalogue instead of the shipped one.
    pub catalogue: Option<Arc<super::harness::catalogue::Catalogue>>,
}

impl ProvidersConfig {
    /// The environment, with the harness manager's folders defaulting to
    /// `bots/providers` and `bots/harnesses` under the data directory.
    pub fn from_env() -> Self {
        let mut config = Self::from_lookup(|name| std::env::var(name).ok());
        let data = crate::paths::data_dir().join("bots");
        config.home.get_or_insert_with(|| data.join("providers"));
        config.harness_home.get_or_insert_with(|| data.join("harnesses"));
        config
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let home = lookup(ENV_PROVIDERS_HOME)
            .map(|v| PathBuf::from(v.trim()))
            .filter(|p| p.is_absolute());
        let workspace_root = lookup(ENV_WORKSPACE_ROOT)
            .map(|v| PathBuf::from(v.trim()))
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| std::env::temp_dir().join("scribe-provider-tests"));
        ProvidersConfig {
            home,
            workspace_root,
            admin: AdminOverride::from_lookup(&lookup),
            server_exe: lookup(ENV_SERVER_EXE).map(|v| PathBuf::from(v.trim())).filter(|p| p.is_absolute()),
            harness_home: lookup(ENV_HARNESS_HOME).map(|v| PathBuf::from(v.trim())).filter(|p| p.is_absolute()),
            registry_base: None,
            catalogue: None,
        }
    }

    /// The program that runs the sandbox helper and the scoped memory process.
    pub fn server_program(&self) -> std::io::Result<PathBuf> {
        match &self.server_exe {
            Some(path) => Ok(path.clone()),
            None => std::env::current_exe(),
        }
    }
}

/// A field was refused.
#[derive(Debug, PartialEq, Eq)]
pub struct Invalid {
    pub field: String,
    pub message: String,
}

fn bad(field: &str, message: impl Into<String>) -> Invalid {
    Invalid {
        field: field.into(),
        message: message.into(),
    }
}

fn plain(text: &str, max: usize) -> bool {
    !text.is_empty() && text.len() <= max && !text.chars().any(char::is_control)
}

fn looks_secret(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    SECRET_PREFIXES.iter().any(|p| lower.starts_with(p))
}

fn check_id(id: &str) -> Result<(), Invalid> {
    let ok = !id.is_empty()
        && id.len() <= 40
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(bad("id", "1 to 40 characters of a-z, 0-9, `-` and `_`, starting with a letter or digit"))
    }
}

fn string_field(map: &Map<String, Value>, key: &str) -> Result<Option<Option<String>>, Invalid> {
    match map.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) => Ok(Some(Some(s.clone()))),
        Some(_) => Err(bad(key, "must be text or null")),
    }
}

const FIELDS: &[&str] = &[
    "id", "kind", "label", "executable", "version_policy", "version_pin", "credential_ref",
    "default_model", "effort", "budget_usd", "enabled", "options",
];

/// Apply a JSON object of fields to a row (create: on a blank row; update: on
/// the stored one). Only the fields present change. The row is validated as a
/// whole afterwards by [`validate`].
pub fn apply(row: &mut ProviderRow, body: &Value, creating: bool) -> Result<(), Invalid> {
    let map = body.as_object().ok_or_else(|| bad("body", "must be a JSON object"))?;
    for key in map.keys() {
        if !FIELDS.contains(&key.as_str()) {
            return Err(bad(key, "unknown field (secrets are never accepted here: they stay in files under the provider home)"));
        }
        if !creating && (key == "id" || key == "kind") {
            return Err(bad(key, "cannot be changed; create a new provider instead"));
        }
    }
    if let Some(Some(v)) = string_field(map, "id")? {
        row.id = v;
    }
    if let Some(Some(v)) = string_field(map, "kind")? {
        row.kind = v;
    }
    if let Some(Some(v)) = string_field(map, "label")? {
        row.label = v;
    }
    if let Some(v) = string_field(map, "executable")? {
        row.executable = v;
    }
    if let Some(Some(v)) = string_field(map, "version_policy")? {
        row.version_policy = v;
    }
    if let Some(v) = string_field(map, "version_pin")? {
        row.version_pin = v;
    }
    if let Some(v) = string_field(map, "credential_ref")? {
        row.credential_ref = v;
    }
    if let Some(v) = string_field(map, "default_model")? {
        row.default_model = v;
    }
    if let Some(v) = string_field(map, "effort")? {
        row.effort = v;
    }
    match map.get("budget_usd") {
        None => {}
        Some(Value::Null) => row.budget_usd = None,
        Some(v) => row.budget_usd = Some(v.as_f64().ok_or_else(|| bad("budget_usd", "must be a number or null"))?),
    }
    match map.get("enabled") {
        None => {}
        Some(Value::Bool(b)) => row.enabled = *b,
        Some(_) => return Err(bad("enabled", "must be true or false")),
    }
    if let Some(options) = map.get("options") {
        row.options = serde_json::to_string(options).map_err(|_| bad("options", "not JSON"))?;
    }
    Ok(())
}

/// Check a whole row.
pub fn validate(row: &ProviderRow) -> Result<(), Invalid> {
    check_id(&row.id)?;
    if !KINDS.contains(&row.kind.as_str()) {
        return Err(bad("kind", format!("must be one of {}", KINDS.join(", "))));
    }
    if row.label.len() > 80 || row.label.chars().any(char::is_control) {
        return Err(bad("label", "at most 80 characters, no control characters"));
    }
    if looks_secret(&row.label) {
        return Err(bad("label", "looks like a secret"));
    }
    if let Some(path) = &row.executable {
        if row.kind == "demo" {
            return Err(bad("executable", "the demo provider runs no program"));
        }
        if !plain(path, 400) || !Path::new(path).is_absolute() || path.contains("..") {
            return Err(bad("executable", "must be an absolute path without `..`"));
        }
        if looks_secret(path) {
            return Err(bad("executable", "looks like a secret"));
        }
    }
    if !VERSION_POLICIES.contains(&row.version_policy.as_str()) {
        return Err(bad("version_policy", format!("must be one of {}", VERSION_POLICIES.join(", "))));
    }
    match (&row.version_policy[..], &row.version_pin) {
        ("pin", Some(pin)) if Version::parse(pin).is_some() => {}
        ("pin", _) => return Err(bad("version_pin", "the `pin` policy needs a version such as 1.10.0")),
        (_, Some(_)) => return Err(bad("version_pin", "only used with the `pin` policy")),
        _ => {}
    }
    if let Some(reference) = &row.credential_ref {
        if looks_secret(reference) || reference.len() > 100 {
            return Err(bad("credential_ref", "must be a short relative path under the provider home, never a secret"));
        }
        resolve_reference(Path::new("/"), reference)
            .map_err(|e| bad("credential_ref", e.to_string()))?;
    }
    if let Some(model) = &row.default_model {
        let ok = plain(model, 100)
            && model
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/' | '@'));
        if !ok {
            return Err(bad("default_model", "1 to 100 characters of letters, digits and `-_.:/@`"));
        }
    }
    if let Some(effort) = &row.effort {
        let allowed: &[&str] = match row.kind.as_str() {
            "pi" => pi::THINKING_LEVELS,
            "claude" => claude::EFFORTS,
            "codex" => codex::EFFORTS,
            _ => &[],
        };
        // OpenCode's efforts are the variants of the chosen model: a plain word.
        let known = if row.kind == "opencode" { opencode::effort_ok(effort) } else { allowed.contains(&effort.as_str()) };
        if !known {
            return Err(bad("effort", format!("for {} one of: {}", row.kind, allowed.join(", "))));
        }
    }
    if let Some(b) = row.budget_usd {
        if !b.is_finite() || b <= 0.0 || b > 10_000.0 {
            return Err(bad("budget_usd", "a positive amount of at most 10000 US dollars"));
        }
    }
    check_options(&row.options)
}

fn check_options(text: &str) -> Result<(), Invalid> {
    let value: Value = serde_json::from_str(text).map_err(|_| bad("options", "not JSON"))?;
    let map = value.as_object().ok_or_else(|| bad("options", "must be a JSON object"))?;
    if text.len() > 4096 {
        return Err(bad("options", "too large"));
    }
    for (key, value) in map {
        let list = |max_len: usize| -> Result<Vec<&str>, Invalid> {
            let items = value.as_array().ok_or_else(|| bad("options", format!("`{key}` must be a list")))?;
            if items.len() > 50 {
                return Err(bad("options", format!("`{key}` has too many entries")));
            }
            items
                .iter()
                .map(|v| {
                    v.as_str()
                        .filter(|s| plain(s, max_len) && !looks_secret(s))
                        .ok_or_else(|| bad("options", format!("`{key}` holds an invalid entry")))
                })
                .collect()
        };
        match key.as_str() {
            "tools" => {
                list(100)?;
            }
            "read_only" => {
                for path in list(400)? {
                    if !Path::new(path).is_absolute() || path.contains("..") {
                        return Err(bad("options", "`read_only` entries must be absolute paths"));
                    }
                }
            }
            other => return Err(bad("options", format!("unknown option `{other}`"))),
        }
    }
    Ok(())
}

/// Why a provider could not be built or tested.
#[derive(Debug)]
pub enum BuildError {
    /// The provider home is not configured (`ARCULA_BOTS_PROVIDERS_HOME`).
    NoHome,
    Invalid(Invalid),
    Sandbox(SandboxError),
    Other(String),
}

/// Shared by the routes: the configuration and the cached sandbox probe.
pub struct ProvidersRuntime {
    pub config: ProvidersConfig,
    availability: tokio::sync::OnceCell<Availability>,
    /// At most this many provider tests at a time.
    pub tests: tokio::sync::Semaphore,
}

impl ProvidersRuntime {
    pub fn new(config: ProvidersConfig) -> Self {
        ProvidersRuntime {
            config,
            availability: tokio::sync::OnceCell::new(),
            tests: tokio::sync::Semaphore::new(2),
        }
    }

    /// Whether the sandbox works here. The probe runs once and is kept.
    pub async fn availability(&self, helper: &Path) -> Availability {
        self.availability
            .get_or_init(|| async {
                let helper = helper.to_path_buf();
                tokio::task::spawn_blocking(move || probe(&helper))
                    .await
                    .unwrap_or_else(|_| Availability::Unavailable("the sandbox probe failed".into()))
            })
            .await
            .clone()
    }

    /// Directory of the credentials a row points at, when the home is known.
    pub fn credential_source(&self, row: &ProviderRow) -> Option<CredentialSource> {
        let home = self.config.home.as_ref()?;
        let reference = row.credential_ref.as_ref()?;
        let path = resolve_reference(home, reference).ok()?;
        Some(if path.is_file() {
            CredentialSource::File(path)
        } else {
            CredentialSource::Dir(path)
        })
    }

    /// Whether the credential files the program needs exist (contents are not read).
    pub fn credentials_present(&self, row: &ProviderRow) -> Option<bool> {
        let dialect = dialect_for(&row.kind)?;
        let source = self.credential_source(row);
        let needed = &dialect.credential_files()[..1];
        Some(super::provider::cli::stage::missing_credentials(source.as_ref(), needed).is_empty())
    }

    /// Build the provider of a row, confined by the sandbox of #254.
    ///
    /// `memory` is the scoped memory of the bot the provider serves (#263); a
    /// provider test has none. The launcher is set to refuse a provider that
    /// does not declare how its native memory is turned off (#266).
    pub async fn build(
        &self,
        row: &ProviderRow,
        workspace: &Path,
        memory: Option<MemoryBinding>,
    ) -> Result<CliProvider, BuildError> {
        validate(row).map_err(BuildError::Invalid)?;
        let dialect = dialect_for(&row.kind)
            .ok_or_else(|| BuildError::Other(format!("`{}` runs no program", row.kind)))?;
        let home = self.config.home.clone().ok_or(BuildError::NoHome)?;
        let helper = self.config.server_program().map_err(|e| BuildError::Other(e.to_string()))?;
        let availability = self.availability(&helper).await;
        let policy = super::provider::cli::recommended_policy(workspace).with_forbidden(home.clone());
        let journal = FileJournal::new(home.join("unconfined-journal.jsonl"));
        let confinement = Confinement::decide(
            &row.id,
            ProviderKind::External,
            policy,
            helper,
            &availability,
            self.config.admin,
            &journal,
        )
        .map_err(BuildError::Sandbox)?;
        let confinement = match confinement {
            Confinement::Sandboxed(launcher) => {
                Confinement::Sandboxed(Box::new((*launcher).require_native_memory_declaration()))
            }
            other => other,
        };

        let options: Value = serde_json::from_str(&row.options).unwrap_or(Value::Null);
        let strings = |key: &str| -> Option<Vec<String>> {
            options.get(key).and_then(Value::as_array).map(|a| {
                a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()
            })
        };
        let executable = row
            .executable
            .clone()
            .unwrap_or_else(|| dialect.default_program().to_string());
        let mut settings = CliSettings::new(&row.id, executable, workspace);
        settings.read_only = strings("read_only").unwrap_or_default().into_iter().map(PathBuf::from).collect();
        settings.credentials = self.credential_source(row);
        settings.memory = memory;
        settings.quarantine = home.join("quarantine").join(&row.id);
        settings.model = row.default_model.clone();
        settings.effort = row.effort.clone();
        settings.budget_usd = row.budget_usd;
        settings.tools = strings("tools");
        settings.version_mode = match (row.version_policy.as_str(), row.version_pin.as_deref().and_then(Version::parse)) {
            ("refuse_newer", _) => PolicyMode::RefuseNewer,
            ("pin", Some(v)) => PolicyMode::Pin(v),
            _ => PolicyMode::Warn,
        };
        Ok(CliProvider::new(
            dialect,
            settings,
            confinement,
            Arc::new(SecretRedactor::new()),
        ))
    }
}

/// The dialect of a kind, when the kind runs a program.
pub fn dialect_for(kind: &str) -> Option<Arc<dyn Dialect>> {
    match kind {
        "pi" => Some(Arc::new(PiDialect)),
        "claude" => Some(Arc::new(ClaudeDialect)),
        "opencode" => Some(Arc::new(OpenCodeDialect)),
        "codex" => Some(Arc::new(CodexDialect)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn blank() -> ProviderRow {
        ProviderRow {
            id: String::new(),
            kind: String::new(),
            label: String::new(),
            executable: None,
            version_policy: "warn".into(),
            version_pin: None,
            credential_ref: None,
            default_model: None,
            effort: None,
            budget_usd: None,
            enabled: true,
            options: "{}".into(),
            created_at: 0,
            updated_at: 0,
        }
    }

    fn made(body: Value) -> Result<ProviderRow, Invalid> {
        let mut row = blank();
        apply(&mut row, &body, true)?;
        validate(&row)?;
        Ok(row)
    }

    #[test]
    fn a_complete_pi_provider_is_accepted() {
        let row = made(json!({
            "id": "pi-go", "kind": "pi", "label": "Pi with OpenCode Go",
            "executable": "/opt/pi/bin/pi", "credential_ref": "pi-go",
            "default_model": "opencode-go/deepseek-v4.1-flash", "effort": "low",
            "budget_usd": 2.5, "options": {"tools": ["read", "grep"], "read_only": ["/opt/pi"]}
        }))
        .unwrap();
        assert_eq!(row.credential_ref.as_deref(), Some("pi-go"));
    }

    #[test]
    fn secrets_have_no_field_to_go_in() {
        for body in [
            json!({"id": "a", "kind": "pi", "api_key": "x"}),
            json!({"id": "a", "kind": "pi", "credential": "x"}),
            json!({"id": "a", "kind": "pi", "credential_ref": "sk-abcdef0123"}),
            json!({"id": "a", "kind": "pi", "credential_ref": "eyJhbGciOi"}),
            json!({"id": "a", "kind": "pi", "credential_ref": "/etc/shadow"}),
            json!({"id": "a", "kind": "pi", "credential_ref": "../other"}),
            json!({"id": "a", "kind": "pi", "label": "sk-abcdef0123"}),
            json!({"id": "a", "kind": "pi", "options": {"env": {"KEY": "x"}}}),
        ] {
            assert!(made(body.clone()).is_err(), "{body}");
        }
    }

    #[test]
    fn values_are_checked_per_kind() {
        assert!(made(json!({"id": "A", "kind": "pi"})).is_err());
        assert!(made(json!({"id": "a", "kind": "other"})).is_err());
        assert!(made(json!({"id": "a", "kind": "pi", "effort": "extreme"})).is_err());
        assert!(made(json!({"id": "a", "kind": "claude", "effort": "xhigh"})).is_ok());
        assert!(made(json!({"id": "a", "kind": "claude", "effort": "minimal"})).is_err());
        assert!(made(json!({"id": "a", "kind": "pi", "budget_usd": -1})).is_err());
        assert!(made(json!({"id": "a", "kind": "pi", "budget_usd": "x"})).is_err());
        assert!(made(json!({"id": "a", "kind": "pi", "executable": "pi"})).is_err());
        assert!(made(json!({"id": "a", "kind": "demo", "executable": "/bin/x"})).is_err());
        assert!(made(json!({"id": "a", "kind": "pi", "version_policy": "pin"})).is_err());
        assert!(made(json!({"id": "a", "kind": "pi", "version_policy": "pin", "version_pin": "1.10.0"})).is_ok());
        assert!(made(json!({"id": "a", "kind": "pi", "version_pin": "1.10.0"})).is_err());
        assert!(made(json!({"id": "a", "kind": "pi", "default_model": "a b"})).is_err());
    }

    #[test]
    fn an_update_changes_only_what_it_names_and_not_id_or_kind() {
        let mut row = made(json!({"id": "a", "kind": "pi", "effort": "low", "budget_usd": 1})).unwrap();
        apply(&mut row, &json!({"budget_usd": null, "enabled": false}), false).unwrap();
        assert_eq!(row.budget_usd, None);
        assert!(!row.enabled);
        assert_eq!(row.effort.as_deref(), Some("low"));
        assert!(apply(&mut row, &json!({"kind": "claude"}), false).is_err());
        assert!(apply(&mut row, &json!({"id": "b"}), false).is_err());
    }

    #[test]
    fn the_environment_sets_the_home_and_ignores_relative_paths() {
        let cfg = ProvidersConfig::from_lookup(|n| match n {
            ENV_PROVIDERS_HOME => Some("/srv/providers".into()),
            ENV_WORKSPACE_ROOT => Some("relative".into()),
            _ => None,
        });
        assert_eq!(cfg.home.as_deref(), Some(Path::new("/srv/providers")));
        assert!(cfg.workspace_root.is_absolute());
        assert!(!cfg.admin.allow_unconfined);
    }
}
