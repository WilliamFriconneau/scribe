// SPDX-License-Identifier: AGPL-3.0-only
//! The organisation, the mode, the shared todo of the domain and the permanent roles, as the bot is
//! told them and as the tool policy enforces them. A scripted stand-in of the pi program replays
//! recorded transcripts: no model is called, no sandbox is needed (the administrator override is
//! used, as in `bots_real_bot.rs`). All data is invented.
#![cfg(all(feature = "bots", target_os = "linux"))]

use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use arcula_core::{EventKind, Store};
use arcula_server::bots::admin;
use arcula_server::bots::provider_config::ProvidersConfig;
use arcula_server::bots::sandbox::AdminOverride;
use arcula_server::bots::stdio_memory::{Limits, MemoryCallJournal, MemoryScope, Mode, ScopedMemory};
use arcula_server::bots::Runtime;
use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use axum::http::{Method, Request};
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tower::ServiceExt;

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

const PI_STATE: &str = include_str!("../src/bots/provider/cli/fixtures/pi-1.10.0-get_state.jsonl");
const PI_TEXT: &str = include_str!("../src/bots/provider/cli/fixtures/pi-1.10.0-text.jsonl");
const PI_TOOLS: &str = include_str!("../src/bots/provider/cli/fixtures/pi-1.10.0-tools.jsonl");
const WAIT: Duration = Duration::from_secs(20);

/// The stand-in of pi: the first word of the answer becomes what it received. A message with
/// `run-shell` replays the tools transcript with a shell call instead of a read.
const SCRIPT: &str = r#"#!/usr/bin/env bash
shopt -u patsub_replacement 2>/dev/null
d="$(dirname "$0")"
if [ "$1" = "--version" ]; then cat "$d/version.txt"; exit 0; fi
args="$*"
cfg="${PI_CODING_AGENT_DIR}"
sys=""
[ -f "$cfg/system.txt" ] && sys="$(tr '\n' ' ' < "$cfg/system.txt" | cut -c1-400)"
esc() { local t="$1"; t="${t//\\/\\\\}"; t="${t//\"/\\\"}"; printf '%s' "$t"; }
while IFS= read -r line; do
  case "$line" in
    *'"type":"get_state"'*) cat "$d/state.jsonl" ;;
    *'"type":"prompt"'*)
      case "$line" in
        *run-shell*) sed 's/"toolName":"read"/"toolName":"bash"/g' "$d/tools.jsonl" ;;
        *)
          payload="ARGS[$(esc "$args")] SYSTEM[$(esc "$sys")]"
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
    fn store(&self) -> Store {
        self.app.memory("alice").unwrap()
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

    fn add_provider(&self, id: &str, tools: Option<&[&str]>) {
        let mut body = json!({
            "id": id, "kind": "pi", "label": "Test pi", "executable": self.cli.join("pi.sh"),
            "credential_ref": "pi-test", "default_model": "opencode-go/deepseek-v4.1-flash", "effort": "low", "budget_usd": 0.2
        });
        if let Some(tools) = tools {
            body["options"] = json!({ "tools": tools });
        }
        admin::provider_add(&self.store(), "alice", &body, &self.config(), 1).expect("provider added");
    }

    fn router(&self) -> axum::Router {
        arcula_server::router_with_bots(self.app.clone(), Runtime::session().with_providers_config(self.config()))
            .layer(axum::Extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242)))))
    }

    /// A call of the signed-in person, as the front-end makes it.
    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let cookie = format!("arcula_session={}; arcula_csrf=csrf-value", self.session);
        let mut request = Request::builder()
            .method(Method::from_bytes(method.as_bytes()).unwrap())
            .uri(path)
            .header("host", "scribe.test")
            .header("cookie", cookie)
            .header("origin", "https://scribe.test")
            .header("x-csrf-token", "csrf-value")
            .header("content-type", "application/json");
        let body = match body {
            Some(value) => Body::from(value.to_string()),
            None => Body::empty(),
        };
        request = request.header("accept", "application/json");
        let response = self.router().oneshot(request.body(body).unwrap()).await.unwrap();
        let status = response.status().as_u16();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// What the bot of `space` is told, as the Config tab shows it.
    async fn prompt(&self, space: &str) -> Value {
        let (status, body) = self.call("GET", &format!("/api/bots/v1/spaces/{space}/laws"), None).await;
        assert_eq!(status, 200, "{body}");
        body
    }

    /// A scoped memory process for the bot of `space`, in process.
    fn memory(&self, space: &str) -> ScopedMemory {
        let scope = MemoryScope { account: "alice".into(), space: space.into(), mode: Mode::ReadOnly, tools: None, session: "test".into(), general: "assistants".into() };
        ScopedMemory::open(&self.dir.path().join("arcula.db"), scope, Limits::default(), Box::new(MemoryCallJournal::default())).unwrap()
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
    for (name, label, parent) in [
        ("assistants", "Assistants", None),
        ("roles", "Rôles", Some("assistants")),
        ("developer", "Développeur", Some("roles")),
        ("perso", "Perso", None),
        ("maison", "Foyer", Some("perso")),
        ("jardin", "Jardin", Some("maison")),
        ("cuisine", "Cuisine", Some("maison")),
        ("bureau", "Bureau", Some("perso")),
        ("travail", "Travail", None),
        ("equipe", "Équipe", Some("travail")),
    ] {
        space(&mut memory, name, label, parent);
    }
    drop(memory);
    let cli = dir.path().join("cli");
    let home = dir.path().join("providers");
    std::fs::create_dir_all(&cli).unwrap();
    std::fs::create_dir_all(home.join("pi-test")).unwrap();
    std::fs::write(home.join("pi-test/auth.json"), "{}").unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    for (name, body) in [("state.jsonl", PI_STATE), ("text.jsonl", PI_TEXT), ("tools.jsonl", PI_TOOLS), ("version.txt", "1.10.0\n")] {
        std::fs::write(cli.join(name), body).unwrap();
    }
    std::fs::write(cli.join("pi.sh"), SCRIPT).unwrap();
    std::fs::set_permissions(cli.join("pi.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut rig = Rig { dir, cli, home, port: 0, session, app };
    let router = arcula_server::router_with_bots(rig.app.clone(), Runtime::session().with_providers_config(rig.config()));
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

fn call_json(name: &str, arguments: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } })
}

/// The JSON a memory tool answered, and whether it failed.
fn answer(memory: &mut ScopedMemory, name: &str, arguments: Value) -> (bool, Value) {
    let reply = memory.handle_line(&call_json(name, arguments).to_string()).unwrap();
    let result = &reply["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or("{}");
    (result["isError"] == json!(true), serde_json::from_str(text).unwrap_or(Value::Null))
}

#[tokio::test]
async fn every_bot_is_told_the_organisation_and_its_mode_sets_its_tools() {
    let rig = rig().await;
    rig.add_provider("pi-test", Some(&["read", "bash", "write"]));
    admin::bind(&rig.store(), "alice", "perso", "pi-test", None, None, 2).unwrap();

    // A leaf does both and gets the tools of the row.
    let mut jardin = connect(&rig, "jardin").await;
    let reply = text_of(&ask(&mut jardin, "hello").await);
    assert!(reply.contains("--tools read,bash,write"), "{reply}");
    assert!(reply.contains("Chaque dossier a un bot responsable"), "{reply}");

    // A folder with sub-folders plans: read-only tools, whatever the row grants.
    let mut maison = connect(&rig, "maison").await;
    let reply = text_of(&ask(&mut maison, "hello").await);
    assert!(reply.contains("--tools read,mcp__scribe__* "), "{reply}");
    assert!(!reply.contains("bash") && !reply.contains("write"), "{reply}");

    // An explicit mode wins over the place in the tree (CLI), and `inherit-default` clears it.
    admin::set_mode(&rig.store(), "alice", "maison", "exec", 3).unwrap();
    let reply = text_of(&ask(&mut maison, "hello again").await);
    assert!(reply.contains("--tools read,bash,write"), "{reply}");
    admin::set_mode(&rig.store(), "alice", "maison", "inherit-default", 4).unwrap();
    let reply = text_of(&ask(&mut maison, "and again").await);
    assert!(reply.contains("--tools read,mcp__scribe__* "), "{reply}");
    assert!(admin::set_mode(&rig.store(), "alice", "maison", "boss", 5).is_err());
}

#[tokio::test]
async fn the_server_refuses_a_shell_call_of_a_plan_bot_and_lets_a_hybrid_bot_run_it() {
    let rig = rig().await;
    rig.add_provider("pi-test", Some(&["read", "bash"]));
    admin::bind(&rig.store(), "alice", "perso", "pi-test", None, None, 2).unwrap();

    let mut maison = connect(&rig, "maison").await;
    let frames = ask(&mut maison, "run-shell please").await;
    let refused = frames.iter().find(|f| f["type"] == "error" && f["code"] == "refused").expect("a localized refusal error");
    assert!(refused["message"].as_str().unwrap().contains("A planning bot does not use `bash`"), "{refused}");
    assert!(!text_of(&frames).contains("[refused"), "the raw refusal is not written as chat text");
    assert!(!frames.iter().any(|f| f["type"] == "tool_result" && f["content"] == "file body"), "{frames:?}");
    let audit = rig.store().bot_audit_rows("alice", "maison", 50).unwrap();
    assert!(audit.iter().any(|(kind, subject, _)| kind == "tool_denied_by_mode" && subject == "bash"), "{audit:?}");

    // The same call from a leaf (hybrid) is not refused.
    let mut jardin = connect(&rig, "jardin").await;
    let frames = ask(&mut jardin, "run-shell please").await;
    assert!(frames.iter().any(|f| f["type"] == "tool_call" && f["name"] == "bash"), "{frames:?}");
    assert!(!text_of(&frames).contains("refused"), "{frames:?}");
    let audit = rig.store().bot_audit_rows("alice", "jardin", 50).unwrap();
    assert!(!audit.iter().any(|(kind, _, _)| kind == "tool_denied_by_mode"), "{audit:?}");
}

#[tokio::test]
async fn a_plan_bot_creates_tickets_below_it_not_beside_it_and_they_reach_the_domain_todo() {
    let rig = rig().await;
    let mut maison = rig.memory("maison");

    // Below it: allowed, with a priority; the creator is the author.
    let (failed, created) = answer(
        &mut maison,
        "ticket_create",
        json!({ "title": "Tailler la haie", "space": "jardin", "body": "private details", "priority": 2 }),
    );
    assert!(!failed, "{created}");
    assert_eq!(created["ticket"]["author"], "bot:maison");
    assert_eq!(created["ticket"]["space"], "jardin");
    // In its own folder too, and it can reorder with an update.
    let (failed, own) = answer(&mut maison, "ticket_create", json!({ "title": "Planifier la saison", "priority": 1 }));
    assert!(!failed, "{own}");
    let (failed, updated) = answer(&mut maison, "ticket_update", json!({ "ticket": own["ticket"]["id"], "priority": 5, "expected_version": own["ticket"]["version"] }));
    assert!(!failed && updated["ticket"]["priority"] == 5, "{updated}");
    // In its direct parent folder too: create and read back a ticket there.
    let (failed, parent) = answer(&mut maison, "ticket_create", json!({ "title": "Parent task", "space": "perso" }));
    assert!(!failed && parent["ticket"]["space"] == "perso" && parent["ticket"]["author"] == "bot:maison", "{parent}");
    let parent_id = parent["ticket"]["id"].as_str().unwrap();
    let (failed, seen) = answer(&mut maison, "ticket_get", json!({ "ticket": parent_id }));
    assert!(!failed && seen["ticket"]["title"] == "Parent task", "{seen}");
    let (failed, seen_read_only) = answer(&mut rig.memory("maison"), "ticket_get", json!({ "ticket": parent_id }));
    assert!(!failed && seen_read_only["ticket"]["title"] == "Parent task", "{seen_read_only}");
    // A ticket with no priority is not on the domain todo.
    let (failed, _) = answer(&mut maison, "ticket_create", json!({ "title": "Carte sans priorité", "space": "cuisine" }));
    assert!(!failed);

    // Beside it: refused by the perimeter, and nothing is created.
    let (failed, refused) = answer(&mut maison, "ticket_create", json!({ "title": "Ranger le bureau", "space": "bureau" }));
    assert!(failed, "{refused}");
    assert_eq!(refused["error"]["code"], "outside_perimeter");
    let (_, listed) = answer(&mut rig.memory("bureau"), "ticket_list", json!({}));
    let titles: Vec<&str> = listed["tickets"].as_array().unwrap().iter().filter_map(|t| t["title"].as_str()).collect();
    assert!(!titles.contains(&"Ranger le bureau"), "{listed}");
    assert!(titles.contains(&"Parent task"), "the direct parent folder is readable: {listed}");

    // The ticket shows in the shared todo of every bot of the domain, titles and states only, most
    // important first, never beyond the domain.
    let jardin = rig.prompt("jardin").await["text"].as_str().unwrap().to_string();
    let section = jardin.split("## Todo du domaine").nth(1).expect("the section is there");
    assert!(section.contains("Planifier la saison") && section.contains("Tailler la haie"), "{section}");
    assert!(section.find("Planifier la saison") < section.find("Tailler la haie"), "priority 5 before priority 2");
    assert!(section.contains("créé par bot:maison") && section.contains("open"), "{section}");
    assert!(!section.contains("private details") && !section.contains("Carte sans priorité"), "{section}");
    let bureau = rig.prompt("bureau").await["text"].as_str().unwrap().to_string();
    assert!(bureau.contains("Tailler la haie"), "a sibling folder is in the same domain");
    let equipe = rig.prompt("equipe").await["text"].as_str().unwrap().to_string();
    assert!(!equipe.contains("Tailler la haie") && !equipe.contains("Planifier la saison"), "another domain never sees it");
    let preview = rig.prompt("jardin").await;
    assert_eq!(preview["prompt"]["domain_todo"]["domain"], "perso");
    assert_eq!(preview["prompt"]["domain_todo"]["total"], 2);
}

#[tokio::test]
async fn the_preview_has_the_sections_with_their_sizes_and_the_organisation_of_the_live_tree() {
    let rig = rig().await;
    let view = rig.prompt("jardin").await;
    let names: Vec<&str> = view["prompt"]["sections"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    for wanted in ["organisation", "environment", "laws", "domain_todo"] {
        assert!(names.contains(&wanted), "{names:?}");
    }
    let labels: Vec<&str> = view["prompt"]["sections"].as_array().unwrap().iter().map(|s| s["label"].as_str().unwrap()).collect();
    assert!(labels.contains(&"Lois") && labels.contains(&"Todo du domaine") && labels.contains(&"Organisation") && labels.contains(&"Environnement"), "{labels:?}");
    assert!(!labels.contains(&"Vérités"));
    assert!(view["prompt"]["sections"].as_array().unwrap().iter().all(|s| s["tokens"].is_u64() && s["budget"].is_u64()));
    let text = view["text"].as_str().unwrap();
    assert!(text.contains("## Environnement") && text.contains("$TMPDIR"), "{text}");
    assert!(text.contains("Chromium headless") && text.contains("chromium --screenshot=FILE URL") && text.contains("https uniquement") && text.contains("aucun serveur local"), "{text}");
    assert!(text.contains("- jardin (Jardin) · hybrid ← tu es ici"), "{text}");
    assert!(text.contains("- travail (Travail) : 2 dossiers"), "{text}");
    assert!(!text.contains("equipe"), "another domain is never expanded: {text}");
    // A move shows at once (the cache is keyed on the live tree).
    let mut memory = rig.store();
    memory.append("alice", "jardin", EventKind::SpaceLabeled, "test", json!({ "label": "Jardin", "parent": "bureau" })).unwrap();
    drop(memory);
    let moved = rig.prompt("jardin").await["text"].as_str().unwrap().to_string();
    assert!(moved.contains("    - jardin (Jardin) · hybrid ← tu es ici") || moved.contains("  - jardin"), "{moved}");
    let tree = moved.split("Autres domaines").next().unwrap();
    let bureau = tree.find("- bureau").unwrap();
    let jardin = tree.find("- jardin").unwrap();
    assert!(bureau < jardin && tree.find("- cuisine").unwrap() < bureau + 400, "{tree}");
    // The retired folder leaves the tree.
    let mut memory = rig.store();
    memory.append("alice", "cuisine", EventKind::SpaceRetired, "test", json!({})).unwrap();
    drop(memory);
    let retired = rig.prompt("jardin").await["text"].as_str().unwrap().to_string();
    assert!(!retired.contains("cuisine"), "{retired}");
}

fn scribe(rig: &Rig, args: &[&str]) -> (bool, Value, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_scribe"))
        .arg("--db")
        .arg(rig.dir.path().join("arcula.db"))
        .arg("bots")
        .args(args)
        .env("ARCULA_BOTS_PROVIDERS_HOME", &rig.home)
        .env("ARCULA_BOTS_WORKSPACE_ROOT", rig.dir.path().join("work"))
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&output.stdout).to_string();
    (output.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), String::from_utf8_lossy(&output.stderr).to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn roles_are_worn_through_the_cli_and_the_routes_and_two_folders_share_one_definition() {
    let rig = rig().await;
    // The role: a law, a skill, a method and a ceiling, defined once.
    let (status, body) = rig.call("POST", "/api/bots/v1/spaces/developer/laws/items", Some(json!({ "kind": "law", "text": "Write a test first." }))).await;
    assert_eq!(status, 201, "{body}");
    let (status, body) = rig
        .call("POST", "/api/bots/v1/roles/developer/skills", Some(json!({ "name": "refactor", "description": "Change structure, not behaviour", "procedure": "Step one. Step two." })))
        .await;
    assert_eq!(status, 201, "{body}");
    let (status, _) = rig.call("POST", "/api/bots/v1/roles/developer/skills", Some(json!({ "name": "Refactor", "description": "again" }))).await;
    assert_eq!(status, 409);
    let (ok, _, error) = scribe(&rig, &["bind", "developer", "--account", "alice", "--tool-ceiling", "read,grep"]);
    assert!(ok, "{error}");
    let (status, _) = rig.call("PUT", "/api/bots/v1/spaces/maison/tool-ceiling", Some(json!({ "tools": ["read"] }))).await;
    assert_eq!(status, 409, "only a role folder has a ceiling");
    rig.store()
        .state()
        .map(|_| ())
        .unwrap();
    // Wear it: the CLI checks the names, the route does too.
    let (ok, _, error) = scribe(&rig, &["bind", "maison", "--account", "alice", "--roles", "ghost"]);
    assert!(!ok && error.contains("unknown role"), "{error}");
    let (ok, shown, error) = scribe(&rig, &["bind", "maison", "--account", "alice", "--roles", "developer"]);
    assert!(ok, "{error}");
    assert_eq!(shown["roles"], json!(["developer"]));
    let (status, _) = rig.call("PUT", "/api/bots/v1/spaces/bureau/roles", Some(json!({ "roles": ["nothing"] }))).await;
    assert_eq!(status, 400);

    // Both sub-folders inherit it: identical role sections, role law before the chain.
    let section = |text: &str| text.split("## Rôles").nth(1).map(|s| s.split("\n\n").next().unwrap().to_string());
    let a = rig.prompt("jardin").await;
    let b = rig.prompt("cuisine").await;
    let (ta, tb) = (a["text"].as_str().unwrap(), b["text"].as_str().unwrap());
    let (sa, sb) = (section(ta).expect("roles section"), section(tb).expect("roles section"));
    assert_eq!(sa, sb);
    assert!(sa.contains("refactor — Change structure, not behaviour") && sa.contains("Plafond d'outils : read, grep"), "{sa}");
    assert!(ta.contains("[Role developer] Write a test first."), "{ta}");
    assert!(ta.contains("rôles : developer"), "the organisation marks the roles");
    assert_eq!(a["prompt"]["roles_from"], "maison");
    // skill_read gives the procedure of a skill of a role worn, to that bot only.
    let (failed, skill) = answer(&mut rig.memory("jardin"), "skill_read", json!({ "name": "refactor" }));
    assert!(!failed, "{skill}");
    assert_eq!(skill["procedure"], "Step one. Step two.");
    let (failed, nothing) = answer(&mut rig.memory("bureau"), "skill_read", json!({ "name": "refactor" }));
    assert!(failed && nothing["error"]["code"] == "unknown_skill", "{nothing}");

    // The library lists it and who wears it; editing the role changes both folders.
    let (status, library) = rig.call("GET", "/api/bots/v1/roles", None).await;
    assert_eq!(status, 200);
    assert_eq!(library["roles"][0]["name"], "developer");
    assert_eq!(library["roles"][0]["tool_ceiling"], json!(["read", "grep"]));
    let worn_by: Vec<&str> = library["roles"][0]["worn_by"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert_eq!(worn_by, ["cuisine", "jardin", "maison"]);
    let (status, body) = rig.call("POST", "/api/bots/v1/roles/developer/skills", Some(json!({ "name": "release", "description": "Cut a release" }))).await;
    assert_eq!(status, 201, "{body}");
    for folder in ["jardin", "cuisine"] {
        let text = rig.prompt(folder).await["text"].as_str().unwrap().to_string();
        assert!(text.contains("release — Cut a release"), "{text}");
    }
    // `--roles none` wears none here even though an ancestor wears one.
    let (ok, _, error) = scribe(&rig, &["bind", "cuisine", "--account", "alice", "--roles", "none"]);
    assert!(ok, "{error}");
    assert!(!rig.prompt("cuisine").await["text"].as_str().unwrap().contains("## Rôles"));
    assert!(rig.prompt("jardin").await["text"].as_str().unwrap().contains("## Rôles"));
}

#[tokio::test]
async fn a_folder_cannot_widen_the_tool_ceiling_of_its_role() {
    let rig = rig().await;
    // The role allows read and grep only; the provider row grants more.
    rig.add_provider("pi-test", Some(&["read", "grep", "bash", "write"]));
    admin::bind(&rig.store(), "alice", "perso", "pi-test", None, None, 2).unwrap();
    admin::set_tool_ceiling(&rig.store(), "alice", "developer", "read,grep", 3).unwrap();
    admin::set_roles(&rig.store(), "alice", "jardin", "developer", 4).unwrap();
    let mut jardin = connect(&rig, "jardin").await;
    let reply = text_of(&ask(&mut jardin, "hello").await);
    assert!(reply.contains("--tools read,grep,mcp__scribe__* "), "{reply}");
    assert!(!reply.contains("bash") && !reply.contains("write"), "{reply}");
    // A folder that does not wear the role keeps the grant of the row.
    let mut cuisine = connect(&rig, "cuisine").await;
    let reply = text_of(&ask(&mut cuisine, "hello").await);
    assert!(reply.contains("--tools read,grep,bash,write"), "{reply}");
}

#[tokio::test]
async fn the_mode_of_a_bot_is_one_setting_seen_by_the_prompt_and_the_engine() {
    use arcula_core::bots::autonomy::modes::Mode as EngineMode;
    let rig = rig().await;
    let tree: std::collections::BTreeMap<String, Option<String>> =
        arcula_core::bots::bootstrap::live_spaces(&rig.store().state().unwrap(), "alice");
    let engine = |space: &str| rig.store().autonomy_mode_of("alice", space).unwrap();
    let prompt = |space: &str| {
        let rig = &rig;
        let space = space.to_string();
        async move { rig.prompt(&space).await["prompt"]["mode"].clone() }
    };
    // By default both follow the place in the tree: a leaf is hybrid.
    rig.store().autonomy_modes_refresh("alice", &tree).unwrap();
    assert_eq!(engine("jardin"), EngineMode::Hybrid);
    assert_eq!(prompt("jardin").await, "hybrid");

    // Set by the route of the prompt organisation: the engine enforces it too.
    let (status, body) = rig.call("PUT", "/api/bots/v1/spaces/jardin/mode", Some(json!({ "mode": "plan" }))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(engine("jardin"), EngineMode::Plan);
    assert_eq!(prompt("jardin").await, "plan");
    let (_, modes) = rig.call("GET", "/api/bots/v1/autonomy/modes", None).await;
    let row = modes["modes"].as_array().unwrap().iter().find(|m| m["space"] == "jardin").unwrap().clone();
    assert_eq!((row["mode"].as_str(), row["explicit"].as_str()), (Some("plan"), Some("plan")));

    // Set by the route of the engine: the prompt says it too.
    let (status, body) = rig.call("PUT", "/api/bots/v1/autonomy/modes/jardin", Some(json!({ "mode": "exec" }))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(engine("jardin"), EngineMode::Exec);
    assert_eq!(prompt("jardin").await, "exec");

    // Set by the CLI helper, then cleared: both go back to the default of the place.
    admin::set_mode(&rig.store(), "alice", "jardin", "hybrid", 5).unwrap();
    assert_eq!((engine("jardin"), prompt("jardin").await), (EngineMode::Hybrid, json!("hybrid")));
    admin::set_mode(&rig.store(), "alice", "maison", "inherit-default", 6).unwrap();
    assert_eq!((engine("maison"), prompt("maison").await), (EngineMode::Plan, json!("plan")));
    let (status, _) = rig.call("PUT", "/api/bots/v1/spaces/jardin/mode", Some(json!({ "mode": "boss" }))).await;
    assert_eq!(status, 400);
}
