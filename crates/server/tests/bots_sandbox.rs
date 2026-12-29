// SPDX-License-Identifier: AGPL-3.0-only
//! Confinement of provider processes (#254): a real child is started through the
//! launcher and tries what a hostile provider would try.
//!
//! The tests need Landlock and seccomp. When the kernel lacks them each test
//! prints `SKIPPED` with the reason (it does not pass silently); set
//! `SCRIBE_REQUIRE_SANDBOX_TESTS=1` to make that a failure instead.
#![cfg(all(feature = "bots", target_os = "linux"))]

use arcula_server::bots::provider::plugin::{PluginManifest, PluginProvider};
use arcula_server::bots::provider::{Event, Provider, SecretRedactor, SessionRequest, UserMessage};
use arcula_server::bots::sandbox::{
    probe, AdminOverride, Availability, Confinement, LaunchSpec, Launcher, MemoryJournal,
    NetworkPolicy, ProviderKind, SandboxPolicy, ENV_ALLOW_UNCONFINED,
};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn helper() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_scribe"))
}

/// True when the sandbox works here; otherwise says so loudly.
fn available(test: &str) -> bool {
    match probe(&helper()) {
        Availability::Available => true,
        Availability::Unavailable(reason) => {
            if std::env::var_os("SCRIBE_REQUIRE_SANDBOX_TESTS").is_some() {
                panic!("sandbox required but unavailable: {reason}");
            }
            eprintln!("SKIPPED {test}: the sandbox is not available here ({reason})");
            false
        }
    }
}

struct Fixture {
    root: tempfile::TempDir,
    workspace: PathBuf,
    secret_dir: PathBuf,
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let workspace = root.path().join("workspaces").join("node-a");
    let secret_dir = root.path().join("data");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(root.path().join("workspaces").join("node-b")).unwrap();
    std::fs::create_dir_all(&secret_dir).unwrap();
    std::fs::write(secret_dir.join("store.db"), "private-data").unwrap();
    std::fs::write(
        root.path()
            .join("workspaces")
            .join("node-b")
            .join("note.txt"),
        "other node",
    )
    .unwrap();
    Fixture {
        root,
        workspace,
        secret_dir,
    }
}

impl Fixture {
    fn policy(&self) -> SandboxPolicy {
        SandboxPolicy::new(&self.workspace)
            .with_forbidden(&self.secret_dir)
            .with_forbidden(self.root.path().join("workspaces").join("node-b"))
    }
}

struct Outcome {
    code: Option<i32>,
    signal: Option<i32>,
    stdout: String,
    elapsed: Duration,
}

/// Run `script` with bash under the launcher and wait for it.
async fn run_in(policy: SandboxPolicy, script: &str, deadline: Duration) -> Outcome {
    run_with(policy, script, deadline, |_| {}).await
}

async fn run_with(
    policy: SandboxPolicy,
    script: &str,
    deadline: Duration,
    tweak: impl FnOnce(&mut LaunchSpec),
) -> Outcome {
    let launcher = Launcher::with_helper(policy, helper()).unwrap();
    let mut spec = LaunchSpec {
        program: PathBuf::from("bash"),
        args: vec!["-c".into(), script.into()],
        ..LaunchSpec::default()
    };
    tweak(&mut spec);
    let mut command = launcher.command(&spec).unwrap();
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let started = Instant::now();
    let child = launcher.spawn(&mut command).unwrap();
    let output = tokio::time::timeout(deadline, child.wait_with_output())
        .await
        .expect("the process outlived the test deadline")
        .unwrap();
    Outcome {
        code: output.status.code(),
        signal: output.status.signal(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        elapsed: started.elapsed(),
    }
}

const WAIT: Duration = Duration::from_secs(20);

#[tokio::test]
async fn the_child_runs_and_writes_in_its_workspace() {
    if !available("the_child_runs_and_writes_in_its_workspace") {
        return;
    }
    let f = fixture();
    let out = run_in(
        f.policy(),
        "echo hello > inside.txt && cat inside.txt && pwd",
        WAIT,
    )
    .await;
    assert_eq!(out.code, Some(0), "{}", out.stdout);
    assert!(out.stdout.starts_with("hello\n"));
    assert!(f.workspace.join("inside.txt").is_file());
}

#[tokio::test]
async fn the_child_cannot_read_outside_its_workspace() {
    if !available("the_child_cannot_read_outside_its_workspace") {
        return;
    }
    let f = fixture();
    let own = f.root.path().join("outside.txt");
    std::fs::write(&own, "outside").unwrap();
    for target in [
        f.secret_dir.join("store.db"),
        f.root.path().join("workspaces/node-b/note.txt"),
        own,
        PathBuf::from("/etc/passwd"),
    ] {
        let script = format!("cat '{}' && echo LEAKED", target.display());
        let out = run_in(f.policy(), &script, WAIT).await;
        assert!(
            !out.stdout.contains("LEAKED"),
            "read {} succeeded",
            target.display()
        );
        assert_ne!(out.code, Some(0));
    }
    // Listing the parent of the workspace is refused as well.
    let script = format!(
        "ls '{}' && echo LEAKED",
        f.root.path().join("workspaces").display()
    );
    let out = run_in(f.policy(), &script, WAIT).await;
    assert!(!out.stdout.contains("LEAKED"));
}

#[tokio::test]
async fn the_child_cannot_write_outside_its_workspace() {
    if !available("the_child_cannot_write_outside_its_workspace") {
        return;
    }
    let f = fixture();
    for dir in [
        f.secret_dir.clone(),
        f.root.path().join("workspaces/node-b"),
        f.root.path().to_path_buf(),
        PathBuf::from("/usr"),
    ] {
        let script = format!("echo x > '{}/planted.txt' && echo WROTE", dir.display());
        let out = run_in(f.policy(), &script, WAIT).await;
        assert!(!out.stdout.contains("WROTE"), "wrote in {}", dir.display());
        assert!(!dir.join("planted.txt").exists());
    }
    // Neither can it overwrite or delete what exists elsewhere.
    let script = format!(
        "echo x > '{0}/store.db'; rm -f '{0}/store.db'",
        f.secret_dir.display()
    );
    run_in(f.policy(), &script, WAIT).await;
    assert_eq!(
        std::fs::read_to_string(f.secret_dir.join("store.db")).unwrap(),
        "private-data"
    );
}

#[tokio::test]
async fn a_symbolic_link_does_not_lead_out() {
    if !available("a_symbolic_link_does_not_lead_out") {
        return;
    }
    let f = fixture();
    let script = format!(
        "ln -s '{}' link && cat link/store.db && echo LEAKED",
        f.secret_dir.display()
    );
    let out = run_in(f.policy(), &script, WAIT).await;
    assert!(!out.stdout.contains("LEAKED"));
}

#[tokio::test]
async fn the_child_cannot_connect_to_a_loopback_listener() {
    if !available("the_child_cannot_connect_to_a_loopback_listener") {
        return;
    }
    let f = fixture();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let script = format!("exec 3<>/dev/tcp/127.0.0.1/{port} && echo CONNECTED");
    let out = run_in(f.policy(), &script, WAIT).await;
    assert!(
        !out.stdout.contains("CONNECTED"),
        "default policy allowed a connection"
    );
    assert!(
        listener.accept().is_err(),
        "the listener saw a connection from a confined child"
    );
}

#[tokio::test]
async fn a_port_list_allows_only_those_ports() {
    if !available("a_port_list_allows_only_those_ports") {
        return;
    }
    let f = fixture();
    let allowed = TcpListener::bind("127.0.0.1:0").unwrap();
    let denied = TcpListener::bind("127.0.0.1:0").unwrap();
    let (allowed_port, denied_port) = (
        allowed.local_addr().unwrap().port(),
        denied.local_addr().unwrap().port(),
    );
    let policy = f.policy().with_network(NetworkPolicy::Tcp {
        ports: [allowed_port].into(),
        allow_udp: false,
    });
    let ok = run_in(
        policy.clone(),
        &format!("exec 3<>/dev/tcp/127.0.0.1/{allowed_port} && echo CONNECTED"),
        WAIT,
    )
    .await;
    if !ok.stdout.contains("CONNECTED") {
        // Landlock network rules need a recent kernel; the launcher must then have refused.
        assert_ne!(ok.code, Some(0));
        eprintln!(
            "SKIPPED the allowed-port half: kernel without TCP rules (exit {:?})",
            ok.code
        );
        return;
    }
    let no = run_in(
        policy,
        &format!("exec 3<>/dev/tcp/127.0.0.1/{denied_port} && echo CONNECTED"),
        WAIT,
    )
    .await;
    assert!(
        !no.stdout.contains("CONNECTED"),
        "a port outside the list was reachable"
    );
    denied.set_nonblocking(true).unwrap();
    assert!(denied.accept().is_err());
}

#[tokio::test]
async fn only_allow_listed_environment_variables_are_visible() {
    if !available("only_allow_listed_environment_variables_are_visible") {
        return;
    }
    let f = fixture();
    std::env::set_var("SCRIBE_SANDBOX_TEST_HIDDEN", "hidden-value");
    std::env::set_var("SCRIBE_SANDBOX_TEST_SHOWN", "shown-value");
    let mut policy = f.policy();
    policy.env_allow.insert("SCRIBE_SANDBOX_TEST_SHOWN".into());
    let out = run_in(policy, "env", WAIT).await;
    assert_eq!(out.code, Some(0));
    assert!(out.stdout.contains("SCRIBE_SANDBOX_TEST_SHOWN=shown-value"));
    assert!(!out.stdout.contains("SCRIBE_SANDBOX_TEST_HIDDEN"));
    assert!(!out.stdout.contains("hidden-value"));
    // Everything that is present is on the list or is a fixed variable.
    for line in out.stdout.lines() {
        let name = line.split('=').next().unwrap();
        assert!(
            [
                "PATH",
                "LANG",
                "LC_ALL",
                "TZ",
                "HOME",
                "TMPDIR",
                "PWD",
                "SHLVL",
                "_",
                "OLDPWD",
                "SCRIBE_SANDBOX_TEST_SHOWN"
            ]
            .contains(&name),
            "unexpected variable {name}"
        );
    }
}

#[tokio::test]
async fn a_manifest_cannot_ask_for_a_variable_the_policy_does_not_allow() {
    if !available("a_manifest_cannot_ask_for_a_variable_the_policy_does_not_allow") {
        return;
    }
    let f = fixture();
    std::env::set_var("SCRIBE_SANDBOX_TEST_OTHER", "other-value");
    let out = run_with(f.policy(), "env", WAIT, |spec| {
        spec.env_pass = Some(vec!["SCRIBE_SANDBOX_TEST_OTHER".into(), "PATH".into()]);
    })
    .await;
    assert!(!out.stdout.contains("SCRIBE_SANDBOX_TEST_OTHER"));
    assert!(out.stdout.contains("PATH="));
}

#[tokio::test]
async fn the_wall_clock_limit_kills_the_process_group() {
    if !available("the_wall_clock_limit_kills_the_process_group") {
        return;
    }
    let f = fixture();
    let mut policy = f.policy();
    policy.limits.wall_clock_ms = 1000;
    let out = run_in(policy, "sleep 60 & sleep 60", Duration::from_secs(15)).await;
    assert_eq!(
        out.signal,
        Some(9),
        "expected SIGKILL, got {:?}/{:?}",
        out.code,
        out.signal
    );
    assert!(
        out.elapsed >= Duration::from_millis(900),
        "{:?}",
        out.elapsed
    );
    assert!(out.elapsed < Duration::from_secs(8), "{:?}", out.elapsed);
}

#[tokio::test]
async fn the_cpu_limit_stops_a_busy_loop() {
    if !available("the_cpu_limit_stops_a_busy_loop") {
        return;
    }
    let f = fixture();
    let mut policy = f.policy();
    policy.limits.cpu_seconds = 1;
    let out = run_in(policy, "while :; do :; done", Duration::from_secs(20)).await;
    assert!(out.signal.is_some(), "{:?}/{:?}", out.code, out.signal);
}

#[tokio::test]
async fn the_file_size_limit_stops_a_large_write() {
    if !available("the_file_size_limit_stops_a_large_write") {
        return;
    }
    let f = fixture();
    let mut policy = f.policy();
    policy.limits.max_file_bytes = 100_000;
    run_in(policy, "head -c 5000000 /dev/zero > big.bin", WAIT).await;
    let size = std::fs::metadata(f.workspace.join("big.bin"))
        .map(|m| m.len())
        .unwrap_or(0);
    assert!(size <= 100_000, "wrote {size} bytes");
}

#[tokio::test]
async fn the_process_limit_is_relative_to_the_tasks_the_user_already_has() {
    if !available("the_process_limit_is_relative_to_the_tasks_the_user_already_has") {
        return;
    }
    // The kernel enforces RLIMIT_NPROC against the count of the whole user, which
    // moves while other tests run, so the test compares the limits that were set.
    let f = fixture();
    let mut small = f.policy();
    small.limits.max_processes = 10;
    let mut large = f.policy();
    large.limits.max_processes = 1010;
    let small = run_in(small, "ulimit -u", WAIT).await;
    let large = run_in(large, "ulimit -u", WAIT).await;
    let small: i64 = small.stdout.trim().parse().expect("a number");
    let large: i64 = large.stdout.trim().parse().expect("a number");
    assert!(
        (large - small - 1000).abs() < 300,
        "limits {small} and {large} do not differ by about 1000"
    );
    assert!(small > 10, "the limit must sit above the current count");
}

#[tokio::test]
async fn the_memory_limit_refuses_a_large_allocation() {
    if !available("the_memory_limit_refuses_a_large_allocation") {
        return;
    }
    let f = fixture();
    let mut policy = f.policy();
    policy.limits.memory_bytes = 128 * 1024 * 1024;
    let out = run_in(
        policy,
        "x=$(head -c 300000000 /dev/zero | tr '\\0' a) && echo ${#x}",
        WAIT,
    )
    .await;
    assert!(!out.stdout.contains("300000000"), "{}", out.stdout);
}

#[tokio::test]
async fn dangerous_calls_are_refused() {
    if !available("dangerous_calls_are_refused") {
        return;
    }
    let f = fixture();
    // New user namespaces would widen the kernel surface.
    let out = run_in(f.policy(), "unshare -U true && echo NAMESPACE", WAIT).await;
    assert!(!out.stdout.contains("NAMESPACE"));
}

#[tokio::test]
async fn a_missing_workspace_refuses_to_start() {
    let policy = SandboxPolicy::new("/nonexistent-workspace-for-test");
    let launcher = Launcher::with_helper(policy, helper()).unwrap();
    let spec = LaunchSpec {
        program: PathBuf::from("true"),
        ..LaunchSpec::default()
    };
    assert!(launcher.command(&spec).is_err());
}

#[tokio::test]
async fn an_extra_grant_inside_the_forbidden_area_is_refused() {
    let f = fixture();
    let launcher = Launcher::with_helper(f.policy(), helper()).unwrap();
    let spec = LaunchSpec {
        program: PathBuf::from("true"),
        read_only: vec![f.secret_dir.clone()],
        ..LaunchSpec::default()
    };
    assert!(launcher.command(&spec).is_err());
    // A symbolic link to the forbidden area does not get around the check.
    let link = f.root.path().join("alias");
    std::os::unix::fs::symlink(&f.secret_dir, &link).unwrap();
    let spec = LaunchSpec {
        program: PathBuf::from("true"),
        read_only: vec![link],
        ..LaunchSpec::default()
    };
    assert!(launcher.command(&spec).is_err());
}

const PLUGIN: &str = r#"#!/usr/bin/env bash
send() { printf '%s\n' "$1"; }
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
  mark=$(cat "$STORE_PATH" 2>/dev/null | head -c 20)
  printf 'x' > "$PWD/proof.txt"
  send "{\"v\":1,\"turn\":\"$turn\",\"type\":\"delta\",\"text\":\"store[$mark] var[${SCRIBE_SANDBOX_TEST_LEAK:-unset}]\"}"
  send "{\"v\":1,\"turn\":\"$turn\",\"type\":\"done\",\"stop\":\"end_turn\"}"
done
"#;

#[tokio::test]
async fn the_plugin_loader_starts_plugins_through_the_sandbox() {
    if !available("the_plugin_loader_starts_plugins_through_the_sandbox") {
        return;
    }
    let f = fixture();
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("plugin.sh");
    std::fs::write(&script, PLUGIN).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let store = f.secret_dir.join("store.db");
    let manifest = PluginManifest::parse(&format!(
        r#"{{"name":"fake","protocol":1,"command":"./plugin.sh","env":{{"STORE_PATH":"{}"}}}}"#,
        store.display()
    ))
    .unwrap();
    std::env::set_var("SCRIBE_SANDBOX_TEST_LEAK", "leaked");
    let confinement = Confinement::decide(
        "fake",
        ProviderKind::External,
        f.policy(),
        helper(),
        &Availability::Available,
        AdminOverride::default(),
        &MemoryJournal::default(),
    )
    .unwrap();
    let provider = PluginProvider::new(dir.path(), manifest, Arc::new(SecretRedactor::new()), None)
        .unwrap()
        .with_confinement(confinement);
    let session = provider
        .start_session(SessionRequest {
            system: "s".into(),
            model: None,
            options: serde_json::Value::Null,
        })
        .await
        .expect("the confined plugin completes the handshake");
    let mut turn = session.send(UserMessage::new("hi")).await.unwrap();
    let mut text = String::new();
    while let Some(event) = tokio::time::timeout(Duration::from_secs(15), turn.next())
        .await
        .unwrap()
    {
        if let Event::Delta { text: t } = event {
            text.push_str(&t);
        }
    }
    // The plugin could not read the store and did not see the server variable.
    assert_eq!(text, "store[] var[unset]");
    // It could write in its workspace.
    assert!(f.workspace.join("proof.txt").is_file());
    session.close().await;
}

#[tokio::test]
async fn a_provider_without_confinement_does_not_start() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("plugin.sh");
    std::fs::write(&script, PLUGIN).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let manifest =
        PluginManifest::parse(r#"{"name":"fake","protocol":1,"command":"./plugin.sh"}"#).unwrap();
    let provider =
        PluginProvider::new(dir.path(), manifest, Arc::new(SecretRedactor::new()), None).unwrap();
    let result = provider
        .start_session(SessionRequest {
            system: "s".into(),
            model: None,
            options: serde_json::Value::Null,
        })
        .await;
    let error = result.err().expect("must refuse").to_string();
    assert!(error.contains("confinement"), "{error}");
}

#[test]
fn an_external_provider_is_refused_when_the_sandbox_is_unavailable() {
    let error = Confinement::decide(
        "fake",
        ProviderKind::External,
        SandboxPolicy::new(Path::new("/tmp")),
        helper(),
        &Availability::Unavailable("kernel without Landlock".into()),
        AdminOverride::default(),
        &MemoryJournal::default(),
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains(ENV_ALLOW_UNCONFINED), "{error}");
}
