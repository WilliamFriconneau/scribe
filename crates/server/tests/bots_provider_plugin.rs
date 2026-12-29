// SPDX-License-Identifier: AGPL-3.0-only
//! Plugin providers: the contract suite and the behavior of misbehaving
//! plugins, against a scripted plugin written in bash.
#![cfg(all(feature = "bots", unix))]

use arcula_server::bots::provider::contract::{assert_contract, ContractSpec, SecretProbe};
use arcula_server::bots::provider::plugin::{PluginManifest, PluginProvider};
use arcula_server::bots::provider::supervisor::{
    identify, reap_orphans, state_of, ProcessId, ProcessState, Record, RecordDir,
};
use arcula_server::bots::provider::{
    ErrorCode, Event, Provider, ProviderError, SecretRedactor, Session, SessionRequest, StopReason,
    UserMessage,
};
use arcula_server::bots::sandbox::{
    AdminOverride, Availability, Confinement, MemoryJournal, ProviderKind, SandboxPolicy,
};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const MARKER: &str = "plain-marker-7391";
const SCRIPT: &str = r#"#!/usr/bin/env bash
send() { printf '%s\n' "$1"; }
ev() { send "{\"v\":1,\"turn\":\"$turn\",$1}"; }
send '{"v":1,"type":"ready","protocol":1,"name":"fake"}'
IFS= read -r line
send '{"v":1,"type":"started"}'
while IFS= read -r line; do
  case "$line" in
    *'"op":"close"'*) exit 0 ;;
    *'"op":"send"'*) ;;
    *) continue ;;
  esac
  turn=$(printf '%s' "$line" | sed -n 's/.*"turn":"\([^"]*\)".*/\1/p')
  case "$line" in
    *slow*)
      while true; do
        ev '"type":"delta","text":"tick"'
        if IFS= read -r -t 0.1 l2; then
          case "$l2" in
            *'"op":"cancel"'*) break ;;
            *'"op":"close"'*) exit 0 ;;
          esac
        elif [ $? -le 128 ]; then exit 0; fi
      done
      ev '"type":"done","stop":"cancelled"' ;;
    *deaf*) ev '"type":"delta","text":"x"'; sleep 30 ;;
    *hang*) sleep 30 ;;
    *crash*) exit 3 ;;
    *flood*) head -c 400000 /dev/zero | tr '\0' 'a'; echo ;;
    *garbage*) echo 'this is not json' ;;
    *wrongturn*) send '{"v":1,"turn":"other","type":"delta","text":"x"}' ;;
    *envcheck*) ev "\"type\":\"delta\",\"text\":\"[${SCRIBE_TEST_PARENT_VAR:-unset}]\""
               ev '"type":"done","stop":"end_turn"' ;;
    *secret*) ev '"type":"delta","text":"the key is plain-marker-7391"'
              ev '"type":"done","stop":"end_turn"' ;;
    *) ev '"type":"delta","text":"hello"'
       ev '"type":"usage","input_tokens":3,"output_tokens":5'
       ev '"type":"done","stop":"end_turn"' ;;
  esac
done
"#;

fn plugin(
    script: &str,
    limits: &str,
    restart: &str,
    records: Option<RecordDir>,
    redactor: Arc<SecretRedactor>,
) -> (tempfile::TempDir, PluginProvider) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plugin.sh");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let manifest = PluginManifest::parse(&format!(
        r#"{{"name":"fake","protocol":1,"command":"./plugin.sh","limits":{limits},"restart":{restart}}}"#
    ))
    .unwrap();
    // These tests exercise the protocol, not the sandbox (see bots_sandbox.rs):
    // they go through the administrator override, which is journaled.
    let confinement = Confinement::decide(
        "fake",
        ProviderKind::External,
        SandboxPolicy::new(dir.path()),
        std::path::PathBuf::new(),
        &Availability::Unavailable("not used in this suite".into()),
        AdminOverride::enabled(),
        &MemoryJournal::default(),
    )
    .unwrap();
    let provider = PluginProvider::new(dir.path(), manifest, redactor, records)
        .unwrap()
        .with_confinement(confinement);
    (dir, provider)
}

fn fast() -> (tempfile::TempDir, PluginProvider) {
    plugin(
        SCRIPT,
        r#"{"idle_timeout_ms":600,"cancel_grace_ms":400,"max_line_bytes":65536}"#,
        r#"{"max_restarts":5,"window_ms":60000,"backoff_ms":0}"#,
        None,
        Arc::new(SecretRedactor::new()),
    )
}

async fn collect(session: &dyn Session, text: &str) -> Vec<Event> {
    let mut turn = session.send(UserMessage::new(text)).await.unwrap();
    let mut events = Vec::new();
    let all = async {
        while let Some(e) = turn.next().await {
            events.push(e);
        }
    };
    tokio::time::timeout(Duration::from_secs(15), all)
        .await
        .expect("a misbehaving plugin must not hang the stream");
    events
}

fn last_error_code(events: &[Event]) -> Option<ErrorCode> {
    match events.last() {
        Some(Event::Error { code, .. }) => Some(*code),
        _ => None,
    }
}

#[tokio::test]
async fn the_scripted_plugin_passes_the_contract() {
    let redactor = Arc::new(SecretRedactor::new());
    redactor.add(MARKER);
    let (_dir, provider) = plugin(
        SCRIPT,
        r#"{"idle_timeout_ms":5000}"#,
        r#"{}"#,
        None,
        redactor,
    );
    let mut spec = ContractSpec::new("hello");
    spec.slow_prompt = Some("slow".into());
    spec.secret_probe = Some(SecretProbe {
        secret: MARKER.into(),
        prompt: "secret".into(),
    });
    assert_contract(&provider, &spec).await;
}

#[tokio::test]
async fn a_silent_plugin_times_out_and_the_next_turn_restarts_it() {
    let (_dir, provider) = fast();
    let session = provider
        .start_session(SessionRequest::default())
        .await
        .unwrap();
    let events = collect(session.as_ref(), "hang").await;
    assert_eq!(last_error_code(&events), Some(ErrorCode::Timeout));
    let events = collect(session.as_ref(), "hello").await;
    assert!(matches!(
        events.last(),
        Some(Event::Done {
            stop: StopReason::EndTurn
        })
    ));
    session.close().await;
}

#[tokio::test]
async fn a_crash_ends_the_turn_with_an_error_and_is_survived() {
    let (_dir, provider) = fast();
    let session = provider
        .start_session(SessionRequest::default())
        .await
        .unwrap();
    let events = collect(session.as_ref(), "crash").await;
    assert_eq!(last_error_code(&events), Some(ErrorCode::Unavailable));
    let events = collect(session.as_ref(), "hello").await;
    assert!(matches!(events.last(), Some(Event::Done { .. })));
    session.close().await;
}

#[tokio::test]
async fn output_flood_garbage_and_wrong_turn_are_stopped() {
    let (_dir, provider) = fast();
    for (prompt, code) in [
        ("flood", ErrorCode::Limit),
        ("garbage", ErrorCode::Protocol),
        ("wrongturn", ErrorCode::Protocol),
    ] {
        let session = provider
            .start_session(SessionRequest::default())
            .await
            .unwrap();
        let events = collect(session.as_ref(), prompt).await;
        assert_eq!(last_error_code(&events), Some(code), "{prompt}");
        session.close().await;
    }
}

#[tokio::test]
async fn a_plugin_that_ignores_cancel_is_killed_and_the_turn_ends_cancelled() {
    let (_dir, provider) = fast();
    let session = provider
        .start_session(SessionRequest::default())
        .await
        .unwrap();
    let mut turn = session.send(UserMessage::new("deaf")).await.unwrap();
    assert!(matches!(turn.next().await, Some(Event::Delta { .. })));
    session.cancel().await.unwrap();
    let mut last = None;
    let rest = async {
        while let Some(e) = turn.next().await {
            last = Some(e);
        }
    };
    tokio::time::timeout(Duration::from_secs(5), rest)
        .await
        .unwrap();
    assert_eq!(
        last,
        Some(Event::Done {
            stop: StopReason::Cancelled
        })
    );
    session.close().await;
}

#[tokio::test]
async fn a_plugin_that_never_starts_is_refused_then_circuit_breaks() {
    let (_dir, provider) = plugin(
        "#!/usr/bin/env bash\nexit 1\n",
        r#"{"start_timeout_ms":2000}"#,
        r#"{"max_restarts":1,"window_ms":60000,"backoff_ms":0}"#,
        None,
        Arc::new(SecretRedactor::new()),
    );
    for _ in 0..2 {
        assert!(matches!(
            provider
                .start_session(SessionRequest::default())
                .await
                .err(),
            Some(ProviderError::Unavailable(_))
        ));
    }
    let err = provider
        .start_session(SessionRequest::default())
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(err.contains("too often"), "{err}");
}

#[tokio::test]
async fn sessions_are_capped() {
    let (_dir, provider) = plugin(
        SCRIPT,
        r#"{"max_sessions":1}"#,
        r#"{}"#,
        None,
        Arc::new(SecretRedactor::new()),
    );
    let first = provider
        .start_session(SessionRequest::default())
        .await
        .unwrap();
    assert!(provider
        .start_session(SessionRequest::default())
        .await
        .is_err());
    first.close().await;
}

#[tokio::test]
async fn the_server_environment_is_not_passed_to_the_plugin() {
    std::env::set_var("SCRIBE_TEST_PARENT_VAR", "visible");
    let (_dir, provider) = fast();
    let session = provider
        .start_session(SessionRequest::default())
        .await
        .unwrap();
    let events = collect(session.as_ref(), "envcheck").await;
    assert_eq!(
        events[0],
        Event::Delta {
            text: "[unset]".into()
        }
    );
    session.close().await;
}

#[tokio::test]
async fn children_are_recorded_and_the_record_goes_away_on_close() {
    let records_dir = tempfile::tempdir().unwrap();
    let records = RecordDir::new(records_dir.path()).unwrap();
    let (_dir, provider) = plugin(
        SCRIPT,
        r#"{}"#,
        r#"{}"#,
        Some(records),
        Arc::new(SecretRedactor::new()),
    );
    let count = || std::fs::read_dir(records_dir.path()).unwrap().count();
    let session = provider
        .start_session(SessionRequest::default())
        .await
        .unwrap();
    assert_eq!(count(), 1);
    let record: Record = serde_json::from_slice(
        &std::fs::read(
            std::fs::read_dir(records_dir.path())
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(state_of(&record.child), ProcessState::Alive);
    session.close().await;
    assert_eq!(count(), 0);
    assert_eq!(state_of(&record.child), ProcessState::Dead);
}

fn sleeper() -> (tokio::process::Child, ProcessId) {
    let mut cmd = tokio::process::Command::new("sleep");
    cmd.arg("60").process_group(0).kill_on_drop(true);
    let child = cmd.spawn().unwrap();
    let id = identify(child.id().unwrap()).unwrap();
    (child, id)
}

fn dead_owner() -> ProcessId {
    ProcessId {
        pid: u32::MAX - 1,
        start_ticks: 1,
    }
}

#[tokio::test]
async fn startup_reaping_kills_verified_orphans_only() {
    let records_dir = tempfile::tempdir().unwrap();
    let dir = RecordDir::new(records_dir.path()).unwrap();
    let me = identify(std::process::id()).unwrap();

    // 1. A real orphan of a dead server: terminated.
    let (mut orphan, orphan_id) = sleeper();
    dir.write(&Record {
        name: "orphan".into(),
        child: orphan_id,
        owner: dead_owner(),
    })
    .unwrap();

    // 2. A reused pid: same pid, other start time. Must never be signalled.
    let (mut bystander, bystander_id) = sleeper();
    let reused = ProcessId {
        start_ticks: bystander_id.start_ticks + 1,
        ..bystander_id
    };
    dir.write(&Record {
        name: "reused".into(),
        child: reused,
        owner: dead_owner(),
    })
    .unwrap();

    // 3. Started by a server that is still running: left alone.
    let (mut other, other_id) = sleeper();
    dir.write(&Record {
        name: "live-owner".into(),
        child: other_id,
        owner: me,
    })
    .unwrap();

    let report = reap_orphans(
        &dir,
        &identify(std::process::id()).unwrap(),
        Duration::from_secs(2),
    )
    .await;
    assert_eq!(report.terminated, vec![orphan_id]);
    assert_eq!(report.already_gone, vec![reused]);
    assert_eq!(report.owner_active, vec![other_id]);
    assert!(report.unknown.is_empty() && report.survivors.is_empty());

    assert_eq!(state_of(&orphan_id), ProcessState::Dead);
    assert_eq!(state_of(&bystander_id), ProcessState::Alive);
    assert_eq!(state_of(&other_id), ProcessState::Alive);
    // Only the orphan and the reused-pid records were removed.
    assert_eq!(std::fs::read_dir(records_dir.path()).unwrap().count(), 1);

    let _ = orphan.wait().await;
    let _ = bystander.kill().await;
    let _ = other.kill().await;
}

#[test]
fn the_manifest_loader_reports_broken_plugins_without_failing_the_others() {
    let root = tempfile::tempdir().unwrap();
    let good = root.path().join("good");
    let bad = root.path().join("bad");
    std::fs::create_dir_all(&good).unwrap();
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(
        good.join("plugin.json"),
        r#"{"name":"good","protocol":1,"command":"run"}"#,
    )
    .unwrap();
    std::fs::write(
        bad.join("plugin.json"),
        r#"{"name":"bad","protocol":1,"command":"run","args":["--token=abc"]}"#,
    )
    .unwrap();
    let (found, broken) = arcula_server::bots::provider::plugin::discover(Path::new(root.path()));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].1.name, "good");
    assert_eq!(broken.len(), 1);
}
