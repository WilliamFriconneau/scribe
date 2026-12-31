// SPDX-License-Identifier: AGPL-3.0-only
//! The chat through a bound provider, and the command line that manages the providers, against a
//! scripted stand-in of the pi program (it replays a recorded transcript). No model is called.
//! The sandbox is bypassed with the journaled administrator override: these tests are about the
//! binding, the history, the records and the errors, not about the sandbox.
#![cfg(all(feature = "bots", target_os = "linux"))]

use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use arcula_core::{EventKind, Store};
use arcula_server::bots::admin;
use arcula_server::bots::provider_config::ProvidersConfig;
use arcula_server::bots::sandbox::AdminOverride;
use arcula_server::bots::Runtime;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

const PI_STATE: &str = include_str!("../src/bots/provider/cli/fixtures/pi-1.10.0-get_state.jsonl");
const PI_TEXT: &str = include_str!("../src/bots/provider/cli/fixtures/pi-1.10.0-text.jsonl");
const PI_AUTH: &str = include_str!("../src/bots/provider/cli/fixtures/pi-1.10.0-auth-error.jsonl");
const WAIT: Duration = Duration::from_secs(20);

/// The stand-in of pi. It answers with the recorded transcript, but the first word of the answer is
/// replaced by what it received (the prompt line, its arguments, the system prompt), so that a test
/// reads them in the reply: when the sandbox is available the program cannot write files here.
const SCRIPT: &str = r#"#!/usr/bin/env bash
shopt -u patsub_replacement 2>/dev/null
d="$(dirname "$0")"
if [ "$1" = "--version" ]; then cat "$d/version.txt"; exit 0; fi
args="$*"
cfg="${PI_CODING_AGENT_DIR}"
sys=""
[ -f "$cfg/system.txt" ] && sys="$(tr '\n' ' ' < "$cfg/system.txt" | cut -c1-6000)"
esc() { local t="$1"; t="${t//\\/\\\\}"; t="${t//\"/\\\"}"; printf '%s' "$t"; }
while IFS= read -r line; do
  case "$line" in
    *'"type":"get_state"'*) cat "$d/state.jsonl" ;;
    *'"type":"prompt"'*)
      case "$line" in
        *signin-fails*) cat "$d/auth.jsonl" ;;
        *)
          payload="PROMPT[$(esc "$line")] ARGS[$(esc "$args")] SYSTEM[$(esc "$sys")]"
          body="$(cat "$d/text.jsonl")"
          body="${body/'"delta":"Hello"'/"\"delta\":\"$payload\""}"
          printf '%s\n' "$body" ;;
      esac ;;
  esac
done
"#;

struct Rig {
    dir: tempfile::TempDir,
    cli: PathBuf,
    home: PathBuf,
    port: u16,
    session: String,
    app: arcula_server::App,
}

impl Rig {
    fn exe(&self) -> PathBuf {
        self.cli.join("pi.sh")
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.cli.join(name)).unwrap_or_default()
    }

    fn store(&self) -> arcula_core::Store {
        self.app.memory("alice").unwrap()
    }

    fn add_provider(&self, id: &str) {
        let body = json!({
            "id": id, "kind": "pi", "label": "Test pi", "executable": self.exe(),
            "credential_ref": "pi-test", "default_model": "opencode-go/deepseek-v4.1-flash",
            "effort": "low", "budget_usd": 0.2
        });
        admin::provider_add(&self.store(), "alice", &body, &self.config(), 1).expect("provider added");
    }

    fn config(&self) -> ProvidersConfig {
        ProvidersConfig {
            home: Some(self.home.clone()),
            workspace_root: self.dir.path().join("work"),
            admin: AdminOverride::enabled(),
            server_exe: Some(PathBuf::from(env!("CARGO_BIN_EXE_scribe"))),
            ..Default::default()
        }
    }
}

fn space(store: &mut Store, name: &str, label: &str, parent: Option<&str>) {
    store.append("alice", name, EventKind::SpaceCreated, "test", json!({})).unwrap();
    store.append("alice", name, EventKind::SpaceLabeled, "test", json!({ "label": label, "parent": parent })).unwrap();
}

async fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let session = store.create_session("alice", 3600).unwrap();
    let app = arcula_server::app_at(store, false, path);
    let mut memory = app.memory("alice").unwrap();
    for (name, label, parent) in [("root", "Workspace", None), ("house", "House", Some("root")), ("garden", "Garden", Some("house")), ("island", "Island", None)] {
        space(&mut memory, name, label, parent);
    }
    drop(memory);
    let cli = dir.path().join("cli");
    let home = dir.path().join("providers");
    std::fs::create_dir_all(&cli).unwrap();
    std::fs::create_dir_all(home.join("pi-test")).unwrap();
    std::fs::write(home.join("pi-test/auth.json"), "{}").unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    for (name, body) in [("state.jsonl", PI_STATE), ("text.jsonl", PI_TEXT), ("auth.jsonl", PI_AUTH), ("version.txt", "1.10.0\n")] {
        std::fs::write(cli.join(name), body).unwrap();
    }
    std::fs::write(cli.join("pi.sh"), SCRIPT).unwrap();
    std::fs::set_permissions(cli.join("pi.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut rig = Rig { dir, cli, home, port: 0, session, app };
    let runtime = Runtime::session().with_providers_config(rig.config());
    let router = arcula_server::router_with_bots(rig.app.clone(), runtime);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    rig.port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
    });
    rig
}

async fn connect(rig: &Rig, space: &str) -> Socket {
    let mut request = format!("ws://127.0.0.1:{}/api/bots/v1/spaces/{space}/chat", rig.port).into_client_request().unwrap();
    let headers = request.headers_mut();
    headers.insert("cookie", format!("arcula_session={}; arcula_csrf=csrf-value", rig.session).parse().unwrap());
    headers.insert("origin", format!("http://127.0.0.1:{}", rig.port).parse().unwrap());
    headers.insert("sec-websocket-protocol", "scribe.v1".parse().unwrap());
    tokio_tungstenite::connect_async(request).await.expect("upgrade").0
}

async fn ask(socket: &mut Socket, text: &str) -> Vec<Value> {
    socket.send(Message::Text(json!({ "type": "message", "text": text }).to_string().into())).await.unwrap();
    let mut frames = Vec::new();
    loop {
        let message = tokio::time::timeout(WAIT, socket.next()).await.expect("a frame in time").expect("open").unwrap();
        if let Message::Text(text) = message {
            let frame: Value = serde_json::from_str(text.as_str()).unwrap();
            let done = frame["type"] == "done";
            frames.push(frame);
            if done {
                return frames;
            }
        }
    }
}

fn text_of(frames: &[Value]) -> String {
    frames.iter().filter(|f| f["type"] == "delta").filter_map(|f| f["text"].as_str()).collect()
}

fn runs(rig: &Rig, space: &str) -> Vec<arcula_core::bots::write::RunRow> {
    rig.store().bot_runs_of("alice", space).unwrap()
}

#[tokio::test]
async fn a_bound_folder_and_its_children_answer_through_the_provider() {
    let rig = rig().await;
    rig.add_provider("pi-test");
    admin::bind(&rig.store(), "alice", "house", "pi-test", None, Some("medium"), 2).unwrap();
    rig.store().bot_ensure("alice", "garden", 2).unwrap();
    rusqlite::Connection::open(rig.dir.path().join("accounts/alice/arcula.db"))
        .unwrap()
        .execute("UPDATE bots SET instructions = 'Always answer in rhymes.' WHERE space = 'garden'", [])
        .unwrap();

    // The child has no binding of its own: it follows `house`.
    let mut garden = connect(&rig, "garden").await;
    let frames = ask(&mut garden, "hello there").await;
    let reply = text_of(&frames);
    assert!(reply.starts_with("PROMPT[") && reply.ends_with(" there."), "{frames:?}");
    assert!(reply.contains("hello there"), "{reply}");
    assert_eq!(frames.last().unwrap()["stop"], "end_turn");
    let run = &runs(&rig, "garden")[0];
    assert_eq!((run.state.as_str(), run.provider.as_str()), ("succeeded", "pi-test"));
    let usage = rig
        .store()
        .bot_audit_rows("alice", "garden", 50)
        .unwrap()
        .into_iter()
        .find(|(kind, _, _)| kind == "run_usage")
        .expect("the usage of the run is journaled");
    let detail: Value = serde_json::from_str(&usage.2).unwrap();
    assert_eq!((detail["input_tokens"].clone(), detail["provider"].clone()), (json!(120), json!("pi-test")));
    assert!(detail["cost_usd"].as_f64().unwrap() > 0.0, "{detail}");
    // The binding of `house` (its effort) reached the program, and so did the system prompt.
    assert!(reply.contains("ARGS[") && reply.contains("medium"), "{reply}");
    assert!(reply.contains("rhymes"), "the text set on the bot is in the system prompt: {reply}");
    assert!(!reply.contains("auth.json"), "{reply}");

    // A folder outside the branch has no binding: no model answers, the message is filed.
    let mut island = connect(&rig, "island").await;
    let frames = ask(&mut island, "hello").await;
    assert!(text_of(&frames).contains("ticket") && !text_of(&frames).contains("demo bot"), "{frames:?}");
    assert_eq!(runs(&rig, "island")[0].provider, "demo");
}

#[tokio::test]
async fn the_history_of_the_space_goes_to_the_harness_with_each_turn() {
    let rig = rig().await;
    rig.add_provider("pi-test");
    admin::bind(&rig.store(), "alice", "garden", "pi-test", None, None, 2).unwrap();
    let mut socket = connect(&rig, "garden").await;
    let first = text_of(&ask(&mut socket, "first question about tulips").await);
    let second = text_of(&ask(&mut socket, "and the second one").await);
    assert!(!first.contains("Earlier in this conversation"), "{first}");
    assert!(second.contains("Earlier in this conversation"), "{second}");
    assert!(second.contains("first question about tulips"), "{second}");
    assert!(second.contains("Assistant: PROMPT["), "the earlier answer is in the history: {second}");
    // The new message is the prompt, not part of the history.
    assert_eq!(second.matches("and the second one").count(), 1, "{second}");
}

#[tokio::test]
async fn ask_hands_a_question_to_another_bot_that_runs_on_its_own_binding() {
    let rig = rig().await;
    rig.add_provider("pi-test");
    admin::bind(&rig.store(), "alice", "root", "pi-test", None, None, 2).unwrap();
    let mut house = connect(&rig, "house").await;
    let frames = ask(&mut house, "/ask garden what grows there?").await;
    let start = frames.iter().find(|f| f["type"] == "agent_start").expect("a nested agent starts");
    assert_eq!((start["space"].clone(), start["provider"].clone()), (json!("garden"), json!("pi-test")));
    let nested: String = frames.iter().filter(|f| f["type"] == "agent_delta").filter_map(|f| f["text"].as_str()).collect();
    assert!(nested.contains("what grows there?") && !nested.contains("Earlier in this conversation"), "{nested}");
    let child = &runs(&rig, "garden")[0];
    assert!(child.parent.is_some());
    // A folder outside the perimeter is refused as before.
    let frames = ask(&mut house, "/ask island hello?").await;
    assert!(frames.iter().any(|f| f["type"] == "error" && f["code"] == "refused"), "{frames:?}");
}

#[tokio::test]
async fn failures_are_plain_events_without_paths_or_secrets() {
    let rig = rig().await;
    rig.add_provider("pi-test");
    admin::bind(&rig.store(), "alice", "garden", "pi-test", None, None, 2).unwrap();
    let mut socket = connect(&rig, "garden").await;

    // A rejected credential.
    let frames = ask(&mut socket, "signin-fails please").await;
    let error = frames.iter().find(|f| f["type"] == "error").expect("an error event");
    assert!(error["message"].as_str().unwrap().contains("not signed in"), "{error}");
    assert_eq!(frames.last().unwrap()["stop"], "error");

    // A missing credential file.
    std::fs::remove_file(rig.home.join("pi-test/auth.json")).unwrap();
    let frames = ask(&mut socket, "hello").await;
    let error = frames.iter().find(|f| f["type"] == "error").expect("an error event");
    let shown = error["message"].as_str().unwrap();
    assert!(shown.contains("no credentials"), "{error}");
    let everything = serde_json::to_string(&frames).unwrap();
    assert!(!everything.contains("auth.json") && !everything.contains(rig.dir.path().to_str().unwrap()), "{everything}");
    let failed = runs(&rig, "garden");
    assert!(failed.iter().all(|r| r.state == "failed"), "{failed:?}");

    // A provider that was deleted from the registry while bound cannot happen through the
    // command, but a disabled one can: the person is told.
    rig.store().provider_replace("alice", &{
        let mut row = rig.store().provider_get("alice", "pi-test").unwrap().unwrap();
        row.enabled = false;
        row
    })
    .unwrap();
    let frames = ask(&mut socket, "hello").await;
    let error = frames.iter().find(|f| f["type"] == "error").expect("an error event");
    assert!(error["message"].as_str().unwrap().contains("switched off"), "{error}");
}

// ---- the command line ----------------------------------------------------------------------

fn scribe(rig: &Rig, args: &[&str]) -> (bool, Value, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_scribe"))
        .arg("--db")
        .arg(rig.dir.path().join("arcula.db"))
        .args(["bots"])
        .args(args)
        .env("ARCULA_BOTS_PROVIDERS_HOME", &rig.home)
        .env("ARCULA_BOTS_WORKSPACE_ROOT", rig.dir.path().join("work"))
        .env("ARCULA_BOTS_ALLOW_UNCONFINED", "1")
        .env("ARCULA_BOTS_SERVER_EXE", env!("CARGO_BIN_EXE_scribe"))
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&output.stdout).to_string();
    (output.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), String::from_utf8_lossy(&output.stderr).to_string())
}

fn path_text(path: &Path) -> String {
    path.to_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_command_line_manages_providers_and_bindings_like_the_api() {
    let rig = rig().await;
    let exe = path_text(&rig.exe());
    let add = |extra: &[&str]| {
        let mut args = vec!["provider", "add", "--account", "alice", "--id", "pi-go", "--kind", "pi", "--executable", exe.as_str()];
        args.extend_from_slice(extra);
        scribe(&rig, &args)
    };
    // A secret has no place to go, and a bad value is refused with its field.
    let (ok, _, error) = add(&["--credential-ref", "sk-abcdef0123456789"]);
    assert!(!ok && error.contains("credential_ref"), "{error}");
    let (ok, _, error) = add(&["--effort", "extreme"]);
    assert!(!ok && error.contains("effort"), "{error}");

    let (ok, shown, error) = add(&["--credential-ref", "pi-test", "--default-model", "opencode-go/deepseek-v4.1-flash", "--effort", "low", "--budget-usd", "0.2"]);
    assert!(ok, "{error}");
    assert_eq!((shown["id"].clone(), shown["credentials_present"].clone()), (json!("pi-go"), json!(true)));
    // The row is the one the API reads.
    let row = rig.store().provider_get("alice", "pi-go").unwrap().unwrap();
    assert_eq!((row.kind.as_str(), row.budget_usd, row.effort.as_deref()), ("pi", Some(0.2), Some("low")));
    assert!(!add(&["--credential-ref", "pi-test"]).0, "a second add of the same id is refused");

    let (ok, listed, _) = scribe(&rig, &["provider", "list", "--account", "alice"]);
    assert!(ok);
    assert_eq!(listed["providers"].as_array().unwrap().len(), 1);

    // The test runs a real (scripted) session and reports tokens and cost.
    let (ok, tested, error) = scribe(&rig, &["provider", "test", "pi-go", "--account", "alice"]);
    assert!(ok, "{tested} {error}");
    assert_eq!(tested["report"]["input_tokens"], 120);

    // Bind, change, check what the chat will see, unbind.
    let (ok, _, error) = scribe(&rig, &["bind", "nowhere", "--account", "alice", "--provider", "pi-go"]);
    assert!(!ok && error.contains("unknown folder"), "{error}");
    let (ok, _, error) = scribe(&rig, &["bind", "house", "--account", "alice", "--provider", "missing"]);
    assert!(!ok && error.contains("unknown provider"), "{error}");
    let (ok, _, error) = scribe(&rig, &["bind", "house", "--account", "alice", "--provider", "pi-go", "--effort", "extreme"]);
    assert!(!ok && error.contains("effort"), "{error}");
    let (ok, _, error) = scribe(&rig, &["bind", "house", "--account", "alice", "--provider", "pi-go", "--model", "opencode-go/deepseek-v4.1-flash", "--effort", "high"]);
    assert!(ok, "{error}");
    let settings = rig.store().bot_settings_of("alice").unwrap();
    let house = &settings["house"];
    assert_eq!((house.provider.as_deref(), house.effort.as_deref()), (Some("pi-go"), Some("high")));

    // A provider in use is not removed.
    let (ok, _, error) = scribe(&rig, &["provider", "remove", "pi-go", "--account", "alice"]);
    assert!(!ok && error.contains("house"), "{error}");
    let (ok, _, error) = scribe(&rig, &["unbind", "house", "--account", "alice"]);
    assert!(ok, "{error}");
    assert_eq!(rig.store().bot_settings_of("alice").unwrap()["house"].provider, None);
    let (ok, _, error) = scribe(&rig, &["provider", "remove", "pi-go", "--account", "alice"]);
    assert!(ok, "{error}");
    assert!(rig.store().provider_get("alice", "pi-go").unwrap().is_none());
}

#[tokio::test]
async fn a_folder_without_a_model_files_the_request_instead_of_answering_with_the_demo() {
    let rig = rig().await;
    rig.add_provider("pi-test");
    admin::bind(&rig.store(), "alice", "house", "pi-test", None, None, 2).unwrap();
    let mut island = connect(&rig, "island").await;
    let frames = ask(&mut island, "order a whiteboard").await;
    let reply = text_of(&frames);
    assert!(reply.contains("Island") && reply.contains("ticket"), "{frames:?}");
    assert!(!reply.contains("demo"), "{reply}");
    assert_eq!(frames.last().unwrap()["stop"], "end_turn");
    let filed: Vec<String> = rig
        .store()
        .tickets_in("alice", &["island".to_string()], Some("island"), false, 10, arcula_core::now())
        .unwrap()
        .into_iter()
        .map(|t| t.title)
        .collect();
    assert_eq!(filed, ["order a whiteboard"]);
    // A message longer than a ticket holds is still filed.
    let long = "é".repeat(3900);
    let frames = ask(&mut island, &long).await;
    assert_eq!(frames.last().unwrap()["stop"], "end_turn", "{frames:?}");
    assert!(text_of(&frames).contains("ticket"), "{frames:?}");
}
