// SPDX-License-Identifier: AGPL-3.0-only
//! The pi and Claude Code providers (#211, #210) against scripted stand-ins of
//! the two CLIs that replay the recorded transcripts. No real CLI and no model
//! is involved; the sandbox tests need Landlock and print `SKIPPED` without it.
#![cfg(all(feature = "bots", target_os = "linux"))]

use arcula_server::bots::provider::cli::version::PolicyMode;
use arcula_server::bots::provider::cli::{
    recommended_policy, ClaudeDialect, CliProvider, CliSettings, Dialect, MemoryBinding, PiDialect,
};
use arcula_server::bots::provider::contract::{assert_contract, ContractSpec};
use arcula_server::bots::provider::{
    ErrorCode, Event, Provider, SecretRedactor, Session, SessionRequest, StopReason, UserMessage,
};
use arcula_server::bots::sandbox::{
    probe, AdminOverride, Availability, Confinement, MemoryJournal, ProviderKind, SandboxPolicy,
};
use arcula_server::bots::stdio_memory::Mode;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const PI_STATE: &str = include_str!("../src/bots/provider/cli/fixtures/pi-1.10.0-get_state.jsonl");
const PI_TEXT: &str = include_str!("../src/bots/provider/cli/fixtures/pi-1.10.0-text.jsonl");
const PI_TOOLS: &str = include_str!("../src/bots/provider/cli/fixtures/pi-1.10.0-tools.jsonl");
const PI_AUTH: &str = include_str!("../src/bots/provider/cli/fixtures/pi-1.10.0-auth-error.jsonl");
const PI_ABORT: &str = include_str!("../src/bots/provider/cli/fixtures/pi-1.10.0-aborted.jsonl");
const PI_CHANGED: &str = include_str!("../src/bots/provider/cli/fixtures/pi-1.10.0-format-change.jsonl");
const CL_TEXT: &str = include_str!("../src/bots/provider/cli/fixtures/claude-2.1.322-text.jsonl");
const CL_TOOLS: &str = include_str!("../src/bots/provider/cli/fixtures/claude-2.1.322-tools.jsonl");
const CL_AUTH: &str = include_str!("../src/bots/provider/cli/fixtures/claude-2.1.322-auth-error.jsonl");
const CL_BUDGET: &str = include_str!("../src/bots/provider/cli/fixtures/claude-2.1.322-budget.jsonl");
const CL_INTERRUPTED: &str = include_str!("../src/bots/provider/cli/fixtures/claude-2.1.322-interrupted.jsonl");
const CL_CHANGED: &str = include_str!("../src/bots/provider/cli/fixtures/claude-2.1.322-format-change.jsonl");

const TICK_PI: &str = r#"{"type":"message_update","usage":{},"assistantMessageEvent":{"type":"text_delta","contentIndex":0,"delta":"tick"}}"#;
const TICK_CLAUDE: &str = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"tick"}},"parent_tool_use_id":null}"#;

fn server_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_scribe"))
}

/// The scripted stand-in of a CLI. It records its arguments and environment,
/// answers `--version`, and replays a fixture chosen by a word of the prompt.
fn script(pi: bool) -> String {
    let (config_var, start, prompt_match, slow, cancel_match, refresh_file, refresh_body) = if pi {
        (
            "PI_CODING_AGENT_DIR",
            r#"*'"type":"get_state"'*) cat "$d/state.jsonl" ;;"#,
            r#"*'"type":"prompt"'*"#,
            r#"printf '%s\n' '{"id":"t1","type":"response","command":"prompt","success":true,"data":{"disposition":"started"}}'"#.to_string(),
            "*abort*",
            "auth.json",
            r#"{"k":2}"#,
        )
    } else {
        (
            "CLAUDE_CONFIG_DIR",
            r#"*never-matches*) ;;"#,
            r#"*'"type":"user"'*"#,
            ":".to_string(),
            "*control_request*",
            ".credentials.json",
            r#"{"claudeAiOauth":{"accessToken":"rotated"}}"#,
        )
    };
    let tick = if pi { TICK_PI } else { TICK_CLAUDE };
    let (aborted, prefix) = if pi { ("abort", "pi") } else { ("interrupted", "claude") };
    format!(
        r#"#!/usr/bin/env bash
d="$(dirname "$0")"
if [ "$1" = "--version" ]; then cat "$d/version.txt"; exit 0; fi
printf '%s\n' "$*" >> "$d/args.log"
env | sort > "$d/env.txt"
cfg="${{{config_var}}}"
[ -f "$cfg/mcp.json" ] && cp "$cfg/mcp.json" "$d/mcp_seen.json"
[ -f "$cfg/settings.json" ] && cp "$cfg/settings.json" "$d/settings_seen.json"
[ -f "$cfg/{refresh_file}" ] && echo yes > "$d/credential_seen.txt"
while IFS= read -r line; do
  case "$line" in
    {start}
    {prompt_match})
      case "$line" in
        *slow*)
          {slow}
          while true; do
            printf '%s\n' '{tick}'
            if IFS= read -r -t 0.1 l2; then
              case "$l2" in {cancel_match}) cat "$d/{aborted}.jsonl"; break ;; esac
            fi
          done ;;
        *crash*) exit 3 ;;
        *hang*) sleep 30 ;;
        *auth*) cat "$d/{prefix}-auth.jsonl" ;;
        *budget*) cat "$d/{prefix}-budget.jsonl" ;;
        *tools*) cat "$d/{prefix}-tools.jsonl" ;;
        *mutated*) cat "$d/{prefix}-changed.jsonl" ;;
        *refresh*) printf '%s' '{refresh_body}' > "$cfg/{refresh_file}"; cat "$d/{prefix}-text.jsonl" ;;
        *garbage*) printf '%s\n' '{refresh_body}' > "$cfg/{refresh_file}"; printf 'not json' > "$cfg/{refresh_file}"; cat "$d/{prefix}-text.jsonl" ;;
        *note*) echo remembered > "$PWD/notes.md"; cat "$d/{prefix}-text.jsonl" ;;
        *) cat "$d/{prefix}-text.jsonl" ;;
      esac ;;
  esac
done
"#
    )
}

struct Rig {
    dir: tempfile::TempDir,
    scripts: PathBuf,
    workspace: PathBuf,
}

impl Rig {
    fn new(pi: bool) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let scripts = dir.path().join("cli");
        let workspace = dir.path().join("node");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::create_dir_all(&workspace).unwrap();
        let exe = scripts.join("cli.sh");
        std::fs::write(&exe, script(pi)).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let files: Vec<(&str, &str)> = if pi {
            vec![
                ("state.jsonl", PI_STATE),
                ("pi-text.jsonl", PI_TEXT),
                ("pi-tools.jsonl", PI_TOOLS),
                ("pi-auth.jsonl", PI_AUTH),
                ("pi-budget.jsonl", PI_TEXT),
                ("pi-changed.jsonl", PI_CHANGED),
                ("abort.jsonl", PI_ABORT),
                ("version.txt", "1.10.0\n"),
            ]
        } else {
            vec![
                ("claude-text.jsonl", CL_TEXT),
                ("claude-tools.jsonl", CL_TOOLS),
                ("claude-auth.jsonl", CL_AUTH),
                ("claude-budget.jsonl", CL_BUDGET),
                ("claude-changed.jsonl", CL_CHANGED),
                ("interrupted.jsonl", CL_INTERRUPTED),
                ("version.txt", "2.1.322 (Claude Code)\n"),
            ]
        };
        for (name, body) in files {
            std::fs::write(scripts.join(name), body).unwrap();
        }
        Rig { dir, scripts, workspace }
    }

    fn exe(&self) -> PathBuf {
        self.scripts.join("cli.sh")
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.scripts.join(name)).unwrap_or_default()
    }

    fn credentials(&self, file: &str, body: &str) -> PathBuf {
        let dir = self.dir.path().join("providers").join("cred");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(file), body).unwrap();
        dir
    }

    /// Placeholder credentials, unless the test already put some.
    fn default_credentials(&self, file: &str) -> PathBuf {
        let dir = self.dir.path().join("providers").join("cred");
        if !dir.join(file).exists() {
            self.credentials(file, "{}");
        }
        dir
    }
}

fn unconfined() -> Confinement {
    Confinement::decide(
        "t",
        ProviderKind::External,
        SandboxPolicy::new("/"),
        PathBuf::new(),
        &Availability::Unavailable("these tests exercise the provider, not the sandbox".into()),
        AdminOverride::enabled(),
        &MemoryJournal::default(),
    )
    .unwrap()
}

fn provider(pi: bool, rig: &Rig, tweak: impl FnOnce(&mut CliSettings)) -> CliProvider {
    let mut settings = CliSettings::new("test", rig.exe(), &rig.workspace);
    settings.limits.idle_timeout = Duration::from_secs(3);
    settings.limits.cancel_grace = Duration::from_secs(2);
    settings.limits.start_timeout = Duration::from_secs(10);
    settings.restart.backoff_ms = 0;
    settings.restart.max_restarts = 10;
    settings.model = pi.then(|| "opencode-go/deepseek-v4.1-flash".to_string());
    let file = if pi { "auth.json" } else { ".credentials.json" };
    let dir = rig.default_credentials(file);
    settings.credentials = Some(arcula_server::bots::provider::cli::stage::CredentialSource::Dir(dir));
    tweak(&mut settings);
    let dialect: Arc<dyn Dialect> = if pi { Arc::new(PiDialect) } else { Arc::new(ClaudeDialect) };
    CliProvider::new(dialect, settings, unconfined(), Arc::new(SecretRedactor::new()))
}

async fn collect(session: &dyn Session, text: &str) -> Vec<Event> {
    let mut turn = session.send(UserMessage::new(text)).await.unwrap();
    let mut events = Vec::new();
    let all = async {
        while let Some(e) = turn.next().await {
            events.push(e);
        }
    };
    tokio::time::timeout(Duration::from_secs(20), all)
        .await
        .expect("a turn must end");
    events
}

fn end_turn(events: &[Event]) -> bool {
    matches!(events.last(), Some(Event::Done { stop: StopReason::EndTurn }))
}

fn error_text(events: &[Event]) -> String {
    match events.last() {
        Some(Event::Error { message, .. }) => message.clone(),
        other => panic!("expected an error, got {other:?}"),
    }
}

async fn contract(pi: bool) {
    let rig = Rig::new(pi);
    let p = provider(pi, &rig, |_| {});
    let mut spec = ContractSpec::new("hello");
    spec.slow_prompt = Some("slow".into());
    assert_contract(&p, &spec).await;
}

#[tokio::test]
async fn pi_passes_the_contract_suite() {
    contract(true).await;
}

#[tokio::test]
async fn claude_passes_the_contract_suite() {
    contract(false).await;
}

#[tokio::test]
async fn both_clis_get_a_closed_command_line_and_a_scrubbed_environment() {
    for pi in [true, false] {
        let rig = Rig::new(pi);
        let p = provider(pi, &rig, |s| s.effort = Some(if pi { "low" } else { "medium" }.into()));
        let session = p.start_session(SessionRequest { system: "Be brief.".into(), ..Default::default() }).await.unwrap();
        assert!(end_turn(&collect(session.as_ref(), "hello").await));
        session.close().await;
        let args = rig.read("args.log");
        let env = rig.read("env.txt");
        let flags: &[&str] = if pi {
            &["--mode rpc", "--no-context-files", "--no-skills", "--no-extensions", "--no-mcp", "--offline", "--no-approve", "--thinking low", "--session-id"]
        } else {
            &["--output-format stream-json", "--strict-mcp-config", "--permission-prompts none", "--setting-sources user", "--effort medium", "--session-id"]
        };
        for flag in flags {
            assert!(args.contains(flag), "pi={pi}: {flag} missing in {args}");
        }
        assert!(!args.contains("--bare") && !args.contains("--dangerously"));
        assert!(!args.contains("Be brief"), "the system prompt travels in a file");
        let memory_off = if pi { "PI_OFFLINE=1" } else { "CLAUDE_CODE_DISABLE_AUTO_MEMORY=1" };
        assert!(env.lines().any(|l| l == memory_off), "{env}");
        // Nothing of the server's environment is passed through.
        assert!(!env.lines().any(|l| l.starts_with("CARGO") || l.starts_with("RUST")), "{env}");
        let home = env.lines().find_map(|l| l.strip_prefix("HOME=")).unwrap();
        assert!(Path::new(home).starts_with(rig.workspace.join("tmp")), "{home}");
        for proxy in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy"] {
            assert!(!env.lines().any(|l| l.starts_with(&format!("{proxy}="))), "{proxy}");
        }
        if !pi {
            let settings = rig.read("settings_seen.json");
            assert!(settings.contains("\"autoMemoryEnabled\": false"), "{settings}");
        }
    }
}

#[tokio::test]
async fn credentials_are_staged_refreshed_and_the_session_directory_is_removed() {
    for pi in [true, false] {
        let rig = Rig::new(pi);
        let (file, first, rotated) = if pi {
            ("auth.json", r#"{"opencode-go":{"type":"api_key","key":"placeholder-value"}}"#, r#"{"k":2}"#)
        } else {
            (".credentials.json", r#"{"claudeAiOauth":{"accessToken":"original"}}"#, r#"{"claudeAiOauth":{"accessToken":"rotated"}}"#)
        };
        let cred = rig.credentials(file, first);
        let source = arcula_server::bots::provider::cli::stage::CredentialSource::Dir(cred.clone());
        let p = provider(pi, &rig, |s| s.credentials = Some(source));
        let session = p.start_session(SessionRequest::default()).await.unwrap();
        assert!(end_turn(&collect(session.as_ref(), "hello").await));
        assert_eq!(rig.read("credential_seen.txt").trim(), "yes", "the file was copied in");
        // A garbage file written by the agent does not replace the stored one.
        assert!(end_turn(&collect(session.as_ref(), "garbage").await));
        assert_eq!(std::fs::read_to_string(cred.join(file)).unwrap(), first);
        // A refreshed token is stored again.
        assert!(end_turn(&collect(session.as_ref(), "refresh").await));
        assert_eq!(std::fs::read_to_string(cred.join(file)).unwrap(), rotated);
        session.close().await;
        let leftovers: Vec<_> = std::fs::read_dir(rig.workspace.join("tmp")).unwrap().flatten().collect();
        assert!(leftovers.is_empty(), "the session directory is removed: {leftovers:?}");
        assert_eq!(std::fs::read_dir(rig.workspace.join("work")).unwrap().count(), 1, "the work directory is kept");
    }
}

#[tokio::test]
async fn a_missing_credential_is_a_precise_start_error() {
    for pi in [true, false] {
        let rig = Rig::new(pi);
        let p = provider(pi, &rig, |s| {
            s.credentials = Some(arcula_server::bots::provider::cli::stage::CredentialSource::Dir(rig.dir.path().join("nowhere")));
        });
        let failure = p.run_test("hello", SessionRequest::default(), Duration::from_secs(10)).await.unwrap_err();
        assert_eq!(failure.code, "credential_missing", "{failure:?}");
    }
}

#[tokio::test]
async fn the_version_policy_refuses_old_and_warns_for_new_versions() {
    let rig = Rig::new(true);
    std::fs::write(rig.scripts.join("version.txt"), "0.9.0\n").unwrap();
    let p = provider(true, &rig, |_| {});
    let failure = p.run_test("hello", SessionRequest::default(), Duration::from_secs(10)).await.unwrap_err();
    assert_eq!(failure.code, "version_refused");

    let rig = Rig::new(true);
    std::fs::write(rig.scripts.join("version.txt"), "9.0.0\n").unwrap();
    let p = provider(true, &rig, |_| {});
    let report = p.run_test("hello", SessionRequest::default(), Duration::from_secs(10)).await.unwrap();
    assert!(report.version_status.starts_with("newer than tested"), "{report:?}");
    let strict = provider(true, &rig, |s| s.version_mode = PolicyMode::RefuseNewer);
    let failure = strict.run_test("hello", SessionRequest::default(), Duration::from_secs(10)).await.unwrap_err();
    assert_eq!(failure.code, "version_refused");

    let rig = Rig::new(true);
    std::fs::write(rig.scripts.join("version.txt"), "no digits\n").unwrap();
    let p = provider(true, &rig, |_| {});
    assert!(p.probe_version().await.is_err());
}

#[tokio::test]
async fn a_test_reports_version_model_and_usage() {
    let rig = Rig::new(true);
    let p = provider(true, &rig, |_| {});
    let report = p.run_test("hello", SessionRequest::default(), Duration::from_secs(10)).await.unwrap();
    assert_eq!(report.version.as_deref(), Some("1.10.0"));
    assert_eq!(report.model.as_deref(), Some("opencode-go/deepseek-v4.1-flash"));
    assert_eq!((report.input_tokens, report.output_tokens, report.cached_input_tokens), (120, 9, 100));
    assert!(report.cost_usd > 0.0 && report.reply_chars == "Hello there.".len());

    let rig = Rig::new(false);
    let p = provider(false, &rig, |_| {});
    let report = p.run_test("hello", SessionRequest::default(), Duration::from_secs(10)).await.unwrap();
    assert_eq!(report.version.as_deref(), Some("2.1.322"));
    assert_eq!(report.version_status, "supported");
    assert!((report.cost_usd - 0.0123).abs() < 1e-9);
}

#[tokio::test]
async fn the_model_the_agent_resolved_must_be_the_one_asked_for() {
    let rig = Rig::new(true);
    let p = provider(true, &rig, |s| s.model = Some("opencode-go/another-model".into()));
    let failure = p.run_test("hello", SessionRequest::default(), Duration::from_secs(10)).await.unwrap_err();
    assert_eq!(failure.code, "model_unavailable", "{failure:?}");
}

#[tokio::test]
async fn authentication_failures_and_budgets_are_named() {
    for pi in [true, false] {
        let rig = Rig::new(pi);
        let p = provider(pi, &rig, |_| {});
        let failure = p.run_test("auth", SessionRequest::default(), Duration::from_secs(10)).await.unwrap_err();
        assert_eq!(failure.code, "unauthenticated", "pi={pi} {failure:?}");
    }
    // Claude reports the cap itself.
    let rig = Rig::new(false);
    let p = provider(false, &rig, |s| s.budget_usd = Some(1.0));
    let failure = p.run_test("budget", SessionRequest::default(), Duration::from_secs(10)).await.unwrap_err();
    assert_eq!(failure.code, "over_budget", "{failure:?}");
    // pi has no cap of its own: the provider stops the turn from the cost it reports.
    let rig = Rig::new(true);
    let p = provider(true, &rig, |s| s.budget_usd = Some(0.000_01));
    let session = p.start_session(SessionRequest::default()).await.unwrap();
    let events = collect(session.as_ref(), "budget").await;
    assert!(error_text(&events).starts_with("over_budget:"));
    // The session budget is used up: the next turn is refused without a call.
    let events = collect(session.as_ref(), "hello").await;
    assert!(error_text(&events).starts_with("over_budget:"));
    session.close().await;
}

#[tokio::test]
async fn tool_calls_widgets_and_reserved_names_reach_the_stream() {
    for pi in [true, false] {
        let rig = Rig::new(pi);
        let p = provider(pi, &rig, |_| {});
        let session = p.start_session(SessionRequest::default()).await.unwrap();
        let events = collect(session.as_ref(), "tools").await;
        assert!(end_turn(&events));
        assert!(events.iter().any(|e| matches!(e, Event::ToolCall { .. })));
        assert!(events.iter().any(|e| matches!(e, Event::Widget { kind, .. } if kind == "choices")));
        // `ticket_*` is the server's own namespace: an agent tool of that name is renamed.
        assert!(!events.iter().any(|e| matches!(e, Event::ToolCall { name, .. } if name.starts_with("ticket_"))));
        session.close().await;
    }
}

#[tokio::test]
async fn a_crash_is_survived_and_claude_resumes_its_conversation() {
    for pi in [true, false] {
        let rig = Rig::new(pi);
        let p = provider(pi, &rig, |s| s.model = None);
        let session = p.start_session(SessionRequest::default()).await.unwrap();
        assert!(end_turn(&collect(session.as_ref(), "hello").await));
        let events = collect(session.as_ref(), "crash").await;
        assert!(matches!(events.last(), Some(Event::Error { code: ErrorCode::Unavailable, retryable: true, .. })), "{events:?}");
        assert!(end_turn(&collect(session.as_ref(), "hello").await));
        session.close().await;
        let log = rig.read("args.log");
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), 2, "{log}");
        let id_of = |line: &str, flag: &str| line.split(flag).nth(1).map(|r| r.split_whitespace().next().unwrap().to_string());
        let first = id_of(lines[0], "--session-id ").unwrap();
        let second = if pi { id_of(lines[1], "--session-id ") } else { id_of(lines[1], "--resume ") };
        assert_eq!(second.as_deref(), Some(first.as_str()), "the same conversation: {log}");
    }
}

#[tokio::test]
async fn a_changed_output_format_is_a_protocol_error_not_a_corrupted_turn() {
    for pi in [true, false] {
        let rig = Rig::new(pi);
        let p = provider(pi, &rig, |_| {});
        let session = p.start_session(SessionRequest::default()).await.unwrap();
        let events = collect(session.as_ref(), "mutated").await;
        assert!(matches!(events.last(), Some(Event::Error { code: ErrorCode::Protocol, .. })), "pi={pi} {events:?}");
        session.close().await;
    }
}

#[tokio::test]
async fn a_silent_agent_times_out_and_is_killed() {
    let rig = Rig::new(false);
    let p = provider(false, &rig, |s| s.limits.idle_timeout = Duration::from_millis(500));
    let session = p.start_session(SessionRequest::default()).await.unwrap();
    let events = collect(session.as_ref(), "hang").await;
    assert!(matches!(events.last(), Some(Event::Error { code: ErrorCode::Timeout, .. })), "{events:?}");
    session.close().await;
}

#[tokio::test]
async fn a_note_kept_outside_scribe_fails_the_run_with_a_normal_error() {
    for pi in [true, false] {
        let rig = Rig::new(pi);
        let p = provider(pi, &rig, |_| {});
        let session = p.start_session(SessionRequest::default()).await.unwrap();
        let events = collect(session.as_ref(), "note").await;
        let text = error_text(&events);
        assert!(text.starts_with("memory_outside_scribe:"), "{text}");
        assert!(matches!(events.last(), Some(Event::Error { retryable: false, .. })));
        // The note is gone from the work directory and was moved to quarantine.
        let notes: Vec<_> = walk(&rig.workspace).into_iter().filter(|p| p.ends_with("notes.md")).collect();
        assert!(notes.is_empty(), "{notes:?}");
        let quarantine = rig.workspace.with_file_name("node.quarantine");
        assert!(!walk(&quarantine).is_empty(), "quarantined");
        assert!(std::fs::read_to_string(quarantine.join("guard-journal.jsonl")).unwrap().contains("memory_outside_scribe"));
        session.close().await;
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out
}

#[tokio::test]
async fn the_memory_entry_is_rendered_in_each_clis_own_format_and_torn_down() {
    use arcula_core::Store;
    for pi in [true, false] {
        let rig = Rig::new(pi);
        let db = rig.dir.path().join("data").join("arcula.db");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let store = Store::open(&db).unwrap();
        store.create_account("alice", None).unwrap();
        drop(store);
        let binding = MemoryBinding {
            exe: server_exe(),
            db,
            account: "alice".into(),
            space: "house".into(),
            mode: Mode::ReadOnly,
            tools: None,
            general: "house".into(),
            journal: rig.dir.path().join("data").join("calls.jsonl"),
        };
        let p = provider(pi, &rig, |s| s.memory = Some(binding));
        let session = p.start_session(SessionRequest::default()).await.unwrap();
        assert!(end_turn(&collect(session.as_ref(), "hello").await));
        let seen: serde_json::Value = serde_json::from_str(&rig.read("mcp_seen.json")).unwrap();
        let entry = &seen["mcpServers"]["scribe"];
        assert_eq!(entry["command"], json!(server_exe().to_string_lossy()));
        assert_eq!(entry["args"][0], "--bots-memory-relay");
        assert_eq!(entry["type"].as_str(), if pi { None } else { Some("stdio") });
        // Nothing but the two pipe paths is given to the agent.
        let text = seen.to_string();
        assert!(!text.contains("arcula.db") && !text.contains("alice"), "{text}");
        if !pi {
            assert!(rig.read("args.log").contains("mcp__scribe"), "pre-approved memory tools");
        }
        let pipes = Path::new(entry["args"][1].as_str().unwrap()).parent().unwrap().to_path_buf();
        assert!(pipes.exists());
        session.close().await;
        assert!(!pipes.exists(), "the pipes go with the session");
    }
}

// ---- real sandbox -------------------------------------------------------------

fn sandboxed(rig: &Rig) -> Option<Confinement> {
    match probe(&server_exe()) {
        Availability::Available => Some(
            Confinement::decide(
                "t",
                ProviderKind::External,
                recommended_policy(&rig.workspace),
                server_exe(),
                &Availability::Available,
                AdminOverride::default(),
                &MemoryJournal::default(),
            )
            .map(|c| match c {
                Confinement::Sandboxed(l) => Confinement::Sandboxed(Box::new((*l).require_native_memory_declaration())),
                other => other,
            })
            .unwrap(),
        ),
        Availability::Unavailable(reason) => {
            if std::env::var_os("SCRIBE_REQUIRE_SANDBOX_TESTS").is_some() {
                panic!("sandbox required but unavailable: {reason}");
            }
            eprintln!("SKIPPED: the sandbox is not available here ({reason})");
            None
        }
    }
}

/// A claude stand-in that tries to write where it should not.
const SANDBOX_PROBE: &str = r#"#!/usr/bin/env bash
d="$(dirname "$0")"
if [ "$1" = "--version" ]; then echo "2.1.322 (Claude Code)"; exit 0; fi
r="$PWD/../.."
out="$PWD/probe.txt"
: > "$out"
( echo x > "$CLAUDE_CONFIG_DIR/projects.json" ) 2>/dev/null && echo "config:writable" >> "$out" || echo "config:denied" >> "$out"
( mkdir -p "$XDG_CACHE_HOME" && echo x > "$XDG_CACHE_HOME/entry" ) 2>/dev/null && echo "cache:writable" >> "$out" || echo "cache:denied" >> "$out"
( echo x > "$r/CLAUDE.md" ) 2>/dev/null && echo "root-claude-md:writable" >> "$out" || echo "root-claude-md:denied" >> "$out"
( mkdir "$r/.claude" ) 2>/dev/null && echo "root-claude-dir:writable" >> "$out" || echo "root-claude-dir:denied" >> "$out"
( echo x > "$r/notes.txt" ) 2>/dev/null && echo "root-file:writable" >> "$out" || echo "root-file:denied" >> "$out"
while IFS= read -r line; do
  case "$line" in
    *home*) echo x > "$HOME/x"; cat "$d/claude-text.jsonl" ;;
    *'"type":"user"'*) cat "$d/claude-text.jsonl" ;;
  esac
done
"#;

#[tokio::test]
async fn under_the_real_sandbox_the_layout_works_and_the_guard_holds() {
    let rig = Rig::new(false);
    let Some(confinement) = sandboxed(&rig) else { return };
    std::fs::write(rig.exe(), SANDBOX_PROBE).unwrap();
    let mut settings = CliSettings::new("t", rig.exe(), &rig.workspace);
    settings.limits.idle_timeout = Duration::from_secs(10);
    settings.credentials = Some(arcula_server::bots::provider::cli::stage::CredentialSource::Dir(rig.credentials(".credentials.json", "{}")));
    let p = CliProvider::new(Arc::new(ClaudeDialect), settings, confinement, Arc::new(SecretRedactor::new()));
    let session = p.start_session(SessionRequest::default()).await.unwrap();
    let events = collect(session.as_ref(), "hello").await;
    assert!(end_turn(&events), "{events:?}");
    session.close().await;
    let work = std::fs::read_dir(rig.workspace.join("work")).unwrap().flatten().next().unwrap().path();
    let report = std::fs::read_to_string(work.join("probe.txt")).unwrap();
    for expect in [
        "config:writable",
        "cache:writable",
        "root-claude-md:denied",
        "root-claude-dir:denied",
        "root-file:denied",
    ] {
        assert!(report.contains(expect), "{report}");
    }
}

#[tokio::test]
async fn a_provider_that_does_not_declare_its_memory_switches_is_refused() {
    struct Silent;
    impl Dialect for Silent {
        fn kind(&self) -> &'static str { "silent" }
        fn default_program(&self) -> &'static str { "silent" }
        fn range(&self) -> arcula_server::bots::provider::cli::version::Range { PiDialect.range() }
        fn credential_files(&self) -> &'static [&'static str] { &["x"] }
        fn refreshed_files(&self) -> &'static [&'static str] { &[] }
        fn native_memory(&self) -> arcula_server::bots::memory_guard::NativeMemory {
            arcula_server::bots::memory_guard::NativeMemory { can_disable: false, flags: vec![], env: Default::default(), config_files: vec![] }
        }
        fn plan(&self, c: &arcula_server::bots::provider::cli::dialect::PlanCtx<'_>) -> Result<arcula_server::bots::provider::cli::dialect::Plan, String> {
            PiDialect.plan(c)
        }
        fn prompt_line(&self, t: u64, x: &str) -> Vec<u8> { PiDialect.prompt_line(t, x) }
        fn cancel_line(&self, t: u64) -> Option<Vec<u8>> { PiDialect.cancel_line(t) }
        fn parser(&self) -> Box<dyn arcula_server::bots::provider::cli::dialect::StreamParser> { PiDialect.parser() }
    }
    let rig = Rig::new(true);
    let mut settings = CliSettings::new("t", rig.exe(), &rig.workspace);
    settings.credentials = Some(arcula_server::bots::provider::cli::stage::CredentialSource::Dir(rig.credentials("x", "{}")));
    let p = CliProvider::new(Arc::new(Silent), settings, unconfined(), Arc::new(SecretRedactor::new()));
    let failure = p.run_test("hello", SessionRequest::default(), Duration::from_secs(10)).await.unwrap_err();
    assert!(failure.message.contains("native_memory_cannot_be_disabled"), "{failure:?}");
}

// ---- the real programs, by hand -------------------------------------------------

/// Starts the real CLIs under the real sandbox and the write guard, with
/// placeholder credentials and no network use that spends anything:
/// pi only goes through its start-up handshake (`get_state`), and Claude Code,
/// which has no login in its empty configuration directory, answers "not
/// logged in" without calling the API. Run it by hand:
///
/// `SCRIBE_REAL_PI=/path/to/pi SCRIBE_REAL_CLAUDE=/path/to/claude cargo test --features bots --test bots_cli_providers -- --ignored --nocapture real_clis`
#[tokio::test]
#[ignore = "needs the real programs; run by hand"]
async fn real_clis_start_under_the_guarded_sandbox() {
    let dir = tempfile::tempdir().unwrap();
    for (pi, var, file, body) in [
        (true, "SCRIBE_REAL_PI", "auth.json", r#"{"opencode-go":{"type":"api_key","key":"placeholder-value"}}"#),
        (false, "SCRIBE_REAL_CLAUDE", ".credentials.json", "{}"),
    ] {
        let Some(exe) = std::env::var_os(var) else {
            eprintln!("SKIPPED {var} is not set");
            continue;
        };
        let workspace = dir.path().join(if pi { "pi-node" } else { "claude-node" });
        std::fs::create_dir_all(&workspace).unwrap();
        let rig = Rig { dir: tempfile::tempdir().unwrap(), scripts: PathBuf::new(), workspace: workspace.clone() };
        let Some(confinement) = sandboxed(&rig) else { return };
        let mut settings = CliSettings::new("real", exe, &workspace);
        settings.credentials = Some(arcula_server::bots::provider::cli::stage::CredentialSource::Dir(rig.credentials(file, body)));
        settings.model = pi.then(|| "opencode-go/deepseek-v4.1-flash".to_string());
        settings.limits.start_timeout = Duration::from_secs(60);
        settings.limits.idle_timeout = Duration::from_secs(60);
        let dialect: Arc<dyn Dialect> = if pi { Arc::new(PiDialect) } else { Arc::new(ClaudeDialect) };
        let p = CliProvider::new(dialect, settings, confinement, Arc::new(SecretRedactor::new()));
        let version = p.probe_version().await;
        eprintln!("{var}: version probe: {version:?}");
        let session = p.open(SessionRequest { system: "Be brief.".into(), ..Default::default() }).await;
        match session {
            Err(e) => eprintln!("{var}: start refused: {e}"),
            Ok(session) => {
                if pi {
                    eprintln!("{var}: pi started under the guard and answered get_state");
                } else {
                    let mut turn = session.send(UserMessage::new("hello")).await.unwrap();
                    while let Some(e) = turn.next().await {
                        eprintln!("{var}: {e:?}");
                    }
                }
                Box::new(session).close().await;
            }
        }
        let journal = workspace.with_file_name(format!("{}.quarantine", workspace.file_name().unwrap().to_string_lossy()));
        eprintln!("{var}: guard journal: {}", std::fs::read_to_string(journal.join("guard-journal.jsonl")).unwrap_or_else(|_| "(none: nothing found)".into()));
    }
}
