// SPDX-License-Identifier: AGPL-3.0-only
//! Model discovery per account, effort levels and presets.
//!
//! - pi: `pi --list-models` (documented in `docs/cli.md` of the pi repository),
//!   run with the account's `auth.json` copied into a throw-away agent directory.
//! - OpenCode: `opencode models` ("Lists every available model",
//!   <https://opencode.ai/docs/cli/commands>).
//! - Claude Code: there is no listing command in its documentation; the aliases
//!   `sonnet`, `opus` and `haiku` of the `--model` flag are offered, and the owner can
//!   type a full model name.
//! - Codex: no listing command is documented; the owner types a model name.

use serde::Serialize;
use std::path::Path;
use std::time::Duration;

use super::detect::{probe_command, run_with_deadline};
use super::files::{clip, make_dir, scrub};

const DEADLINE: Duration = Duration::from_secs(40);
const MAX_MODELS: usize = 600;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Model {
    /// The value to pass to `--model`.
    pub id: String,
    pub provider: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Listing {
    /// `discovered` (the program listed them), `documented` (aliases from the
    /// documentation) or `manual` (nothing to list; type a name).
    pub source: &'static str,
    pub models: Vec<Model>,
    pub note: Option<String>,
}

fn plain_model(id: &str) -> bool {
    !id.is_empty() && id.len() <= 100 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/' | '@'))
}

/// Parse the table of `pi --list-models`: a header (`provider model ...`) and one row per model.
pub fn parse_pi(output: &str) -> Vec<Model> {
    let mut models = Vec::new();
    for line in output.lines() {
        let mut words = line.split_whitespace();
        let (Some(provider), Some(model)) = (words.next(), words.next()) else { continue };
        if provider.eq_ignore_ascii_case("provider") && model.eq_ignore_ascii_case("model") {
            continue;
        }
        let id = format!("{provider}/{model}");
        if plain_model(&id) && !provider.contains('/') {
            models.push(Model { id, provider: Some(provider.to_string()) });
        }
        if models.len() >= MAX_MODELS {
            break;
        }
    }
    models
}

/// Parse `opencode models`: one `provider/model` per line.
pub fn parse_opencode(output: &str) -> Vec<Model> {
    output
        .lines()
        .map(str::trim)
        .filter(|l| l.contains('/') && plain_model(l))
        .take(MAX_MODELS)
        .map(|l| Model { id: l.to_string(), provider: l.split('/').next().map(str::to_string) })
        .collect()
}

fn documented(ids: &[&str]) -> Vec<Model> {
    ids.iter().map(|id| Model { id: (*id).to_string(), provider: None }).collect()
}

/// List the models of a harness for an account directory.
pub fn list(kind: &str, executable: Option<&Path>, account_dir: Option<&Path>) -> Result<Listing, String> {
    match kind {
        "claude" => Ok(Listing { source: "documented", models: documented(&["sonnet", "opus", "haiku"]), note: Some("aliases of the --model flag".into()) }),
        "codex" => Ok(Listing { source: "manual", models: Vec::new(), note: Some("Codex documents no listing command: type a model name".into()) }),
        "pi" | "opencode" => {
            let executable = executable.ok_or("the harness is not installed")?;
            let scratch = tempfile::Builder::new().prefix("scribe-models-").tempdir().map_err(|e| e.to_string())?;
            let mut command = probe_command(executable, scratch.path());
            if kind == "pi" {
                let agent = scratch.path().join("pi");
                make_dir(&agent, 0o700).map_err(|e| e.to_string())?;
                if let Some(file) = account_dir.map(|d| d.join("auth.json")).filter(|f| f.is_file()) {
                    std::fs::copy(&file, agent.join("auth.json")).map_err(|e| e.to_string())?;
                }
                command.arg("--offline").arg("--list-models");
            } else {
                command.arg("models");
            }
            let (success, text) = run_with_deadline(command, DEADLINE)?;
            if !success {
                let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("it printed nothing");
                return Err(clip(&scrub(first), 300));
            }
            let models = if kind == "pi" { parse_pi(&text) } else { parse_opencode(&text) };
            let note = models.is_empty().then(|| "the program listed no model; add an account first".to_string());
            Ok(Listing { source: "discovered", models, note })
        }
        _ => Err("unknown harness".into()),
    }
}

/// Presets the owner can pick to fill the binding form. They name no account.
#[derive(Debug, Clone, Serialize)]
pub struct Preset {
    pub id: &'static str,
    pub kind: &'static str,
    pub model: &'static str,
    pub effort: Option<&'static str>,
    /// The provider name the account must cover for the model to work.
    pub provider: Option<&'static str>,
}

pub const PRESETS: &[Preset] = &[
    Preset { id: "pi-opencode-go", kind: "pi", model: "opencode-go/deepseek-v4.1-flash", effort: Some("high"), provider: Some("opencode-go") },
    Preset { id: "claude-sonnet", kind: "claude", model: "sonnet", effort: Some("high"), provider: None },
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_pi_table_is_parsed_without_its_header() {
        let out = "provider      model                    context  max-out  thinking  images\nopencode-go   deepseek-v4.1-flash      128K     16K      yes       no\nanthropic     claude-sonnet-5-5        1M       64K      yes       yes\n\nwarning: something odd here\n";
        let models = parse_pi(out);
        assert_eq!(models[0], Model { id: "opencode-go/deepseek-v4.1-flash".into(), provider: Some("opencode-go".into()) });
        assert_eq!(models[1].id, "anthropic/claude-sonnet-5-5");
        assert!(parse_pi("provider model\n").is_empty());
    }

    #[test]
    fn opencode_lines_must_look_like_models() {
        let models = parse_opencode("anthropic/claude-sonnet-5-5\nopencode-go/deepseek-v4.1-flash\nNot a model line\n; rm -rf /\n");
        assert_eq!(models.len(), 2);
    }

    #[test]
    fn the_listing_runs_the_program_with_a_clean_environment_and_the_account_file() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("pi");
        std::fs::write(&exe, "#!/bin/sh\nif [ \"$1\" = \"--offline\" ] && [ \"$2\" = \"--list-models\" ] && grep -q opencode-go \"$PI_CODING_AGENT_DIR/auth.json\"; then echo 'provider model'; echo 'opencode-go deepseek-v4.1-flash'; else echo 'no auth' >&2; exit 4; fi\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let account = dir.path().join("acc");
        std::fs::create_dir(&account).unwrap();
        std::fs::write(account.join("auth.json"), r#"{"opencode-go":{"type":"api_key","key":"abcdefgh12"}}"#).unwrap();
        let listing = list("pi", Some(&exe), Some(&account)).unwrap();
        assert_eq!(listing.source, "discovered");
        assert_eq!(listing.models[0].id, "opencode-go/deepseek-v4.1-flash");
        assert!(list("pi", Some(&exe), None).is_err(), "without the account file the program refuses");
        assert_eq!(list("claude", None, None).unwrap().models.len(), 3);
        assert_eq!(list("codex", None, None).unwrap().source, "manual");
        assert!(list("pi", None, None).is_err());
    }

    #[test]
    fn presets_name_no_account() {
        for preset in PRESETS {
            let text = serde_json::to_string(preset).unwrap();
            assert!(!text.contains("account"));
        }
        assert_eq!(PRESETS[0].model, "opencode-go/deepseek-v4.1-flash");
    }
}
