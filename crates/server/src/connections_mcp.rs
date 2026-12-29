// SPDX-License-Identifier: AGPL-3.0-only
//! The registry of MCP servers on the Connections page (#265, #267): nodes of the map, the
//! "Add MCP server" entry of the chooser, the form (with presets and a Test step), and the script
//! that drives the panel of a server through `/api/bots/v1/mcp-servers`.
//!
//! Built only with the `bots` feature, and shown only when the module is switched on at run time:
//! without it the API does not exist, and the chooser keeps the planned entry.

use crate::assistants::{day, window};
use crate::connections::{safe_id, Node, NodeKind, Side, Status};
use crate::i18n::{mcp as t, Language};
use crate::site::escape;
use crate::App;

/// Add the servers of the account as nodes. Returns whether the registry is available.
pub(crate) fn collect(app: &App, account: &str, language: Language, nodes: &mut Vec<Node>) -> bool {
    if !crate::bots::BotsConfig::from_env().enabled {
        return false;
    }
    let Some(store) = app.memory(account) else { return true };
    for row in store.mcp_servers_of(account).unwrap_or_default() {
        let status = if !row.enabled {
            Status::Disabled
        } else {
            match row.status.as_str() {
                "connected" => Status::Connected,
                "error" => Status::Error,
                _ => Status::Idle,
            }
        };
        let id = safe_id("mcp", &row.id);
        let mut node = Node::new(id, Side::Sources, NodeKind::Mcp, row.name.clone(), status);
        node.created = Some(row.created_at);
        node.last_use = row.last_test_at;
        let target = if row.kind == "stdio" {
            std::iter::once(row.command.clone()).chain(row.args.iter().cloned()).collect::<Vec<_>>().join(" ")
        } else {
            row.url.clone()
        };
        node.facts.push((language.text(t::TYPE).to_string(), if row.kind == "stdio" { "STDIO" } else { "HTTP" }.to_string()));
        node.facts.push((language.text(t::TARGET).to_string(), target));
        node.facts.push((language.text(t::TOOL_COUNT).to_string(), row.tool_count.to_string()));
        node.facts.push((
            language.text(t::LAST_TEST).to_string(),
            row.last_test_at.map(|at| day(at, language)).unwrap_or_else(|| language.text(t::NEVER_TESTED).to_string()),
        ));
        if !row.status_detail.is_empty() {
            node.facts.push((language.text(t::DETAIL).to_string(), row.status_detail.clone()));
        }
        // The panel of a server is drawn by the script, from the API.
        node.actions = format!("<div class=\"mcp-mount\" data-mcp-id=\"{}\"></div>", escape(&row.id));
        nodes.push(node);
    }
    true
}

/// The enabled entry of the chooser of sources.
pub(crate) fn chooser_item(language: Language) -> String {
    format!(
        "<li><button type=\"button\" class=\"choice\" data-open=\"ajouter-mcp\" data-mcp-add aria-haspopup=\"dialog\"><span class=\"c-name\">{}</span><span class=\"muted\">{}</span></button></li>",
        language.text(t::ADD),
        language.text(t::ADD_HINT),
    )
}

fn field(label: &str, control: &str) -> String {
    format!("<label class=\"mcp-field\"><span>{label}</span>{control}</label>")
}

/// The form of the window: the same one adds and edits.
pub(crate) fn dialog(language: Language) -> String {
    let l = |label| language.text(label);
    let presets = format!(
        "<select id=\"mcp-preset\"><option value=\"\">{}</option><option value=\"github-local\">{}</option><option value=\"github-remote\">{}</option></select>",
        l(t::PRESET_CUSTOM),
        l(t::PRESET_GH_LOCAL),
        l(t::PRESET_GH_REMOTE),
    );
    let form = format!(
        "<form id=\"mcp-form\" class=\"mcp-form\" novalidate autocomplete=\"off\">\
<p class=\"muted\">{hint}</p>\
{preset}<p class=\"muted\" id=\"mcp-preset-help\" hidden></p>\
{name}\
<fieldset class=\"mcp-type\"><legend>{type_}</legend>\
<label><input type=\"radio\" name=\"mcp-type\" value=\"stdio\" checked> {stdio}</label> <label><input type=\"radio\" name=\"mcp-type\" value=\"http\"> {http}</label></fieldset>\
<div id=\"mcp-stdio\">{command}{args}{cwd}{ports}{paths}\
<fieldset><legend>{env}</legend><div id=\"mcp-env\" class=\"mcp-rows\"></div><button type=\"button\" class=\"secondary small\" data-mcp-row=\"env\">{vadd}</button></fieldset></div>\
<div id=\"mcp-http\" hidden>{url}\
<fieldset><legend>{headers}</legend><div id=\"mcp-headers\" class=\"mcp-rows\"></div><button type=\"button\" class=\"secondary small\" data-mcp-row=\"headers\">{vadd}</button></fieldset></div>\
<p class=\"muted\">{secret_note}</p>\
<div class=\"mcp-numbers\">{t_connect}{t_call}{t_out}</div>\
<div class=\"mcp-buttons\"><button type=\"button\" class=\"secondary\" id=\"mcp-test\">{test}</button><button type=\"submit\" id=\"mcp-save\">{save}</button><button type=\"button\" class=\"secondary\" id=\"mcp-cancel\">{cancel}</button></div>\
<div id=\"mcp-result\" class=\"mcp-result\" role=\"status\" aria-live=\"polite\"></div></form>",
        hint = l(t::ADD_HINT),
        preset = field(l(t::PRESET), &presets),
        name = field(l(t::NAME), "<input type=\"text\" id=\"mcp-name\" maxlength=\"64\" spellcheck=\"false\">"),
        type_ = l(t::TYPE),
        stdio = l(t::TYPE_STDIO),
        http = l(t::TYPE_HTTP),
        command = field(l(t::COMMAND), "<input type=\"text\" id=\"mcp-command\" maxlength=\"500\" spellcheck=\"false\">"),
        args = field(l(t::ARGS), "<textarea id=\"mcp-args\" rows=\"3\" spellcheck=\"false\"></textarea>"),
        cwd = field(l(t::CWD), "<input type=\"text\" id=\"mcp-cwd\" maxlength=\"1000\" spellcheck=\"false\">"),
        ports = field(l(t::PORTS), "<input type=\"text\" id=\"mcp-ports\" inputmode=\"numeric\" spellcheck=\"false\">"),
        paths = field(l(t::READ_PATHS), "<textarea id=\"mcp-paths\" rows=\"2\" spellcheck=\"false\"></textarea>"),
        env = l(t::ENV),
        headers = l(t::HEADERS),
        vadd = l(t::VAR_ADD),
        url = field(l(t::URL), "<input type=\"text\" id=\"mcp-url\" maxlength=\"2000\" spellcheck=\"false\">"),
        secret_note = l(t::SECRET_NOTE),
        t_connect = field(l(t::TIMEOUT_CONNECT), "<input type=\"number\" id=\"mcp-connect\" min=\"1\" max=\"120\" value=\"10\">"),
        t_call = field(l(t::TIMEOUT_CALL), "<input type=\"number\" id=\"mcp-call\" min=\"1\" max=\"300\" value=\"30\">"),
        t_out = field(l(t::MAX_OUTPUT), "<input type=\"number\" id=\"mcp-output\" min=\"1\" max=\"1024\" value=\"64\">"),
        test = l(t::TEST),
        save = l(t::SAVE),
        cancel = l(t::CANCEL),
    );
    window("ajouter-mcp", l(t::ADD), &format!("<style>{CSS}</style>{form}"), language)
}

const CSS: &str = r#"
.mcp-form { display: grid; gap: .8rem; }
.mcp-form fieldset { border: 1px solid var(--line-strong); border-radius: 10px; margin: 0; padding: .6rem .8rem; display: grid; gap: .5rem; }
.mcp-field { display: grid; gap: .25rem; }
.mcp-field input[type="text"], .mcp-field input[type="number"], .mcp-field textarea, .mcp-field select, .mcp-row input[type="text"], .mcp-row input[type="password"] { width: 100%; min-height: 2.5rem; box-sizing: border-box; font: inherit; }
.mcp-rows { display: grid; gap: .5rem; }
.mcp-row { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1.4fr) auto auto; gap: .4rem; align-items: center; }
.mcp-row label { display: inline-flex; gap: .3rem; align-items: center; min-height: 2.5rem; }
.mcp-numbers { display: grid; grid-template-columns: repeat(auto-fit, minmax(10rem, 1fr)); gap: .6rem; }
.mcp-buttons { display: flex; flex-wrap: wrap; gap: .6rem; }
.mcp-result:empty { display: none; }
.mcp-result .bad { color: var(--bad); }
.mcp-tools { list-style: none; margin: .4rem 0; padding: 0; display: grid; gap: .35rem; }
.mcp-tools li { display: grid; gap: .1rem; overflow-wrap: anywhere; padding-bottom: .5rem; border-bottom: 1px solid var(--line); }
.mcp-tools label { display: inline-flex; gap: .45rem; align-items: center; min-height: 2.25rem; font-weight: 600; }
.mcp-badge { font-size: .8rem; font-weight: 400; border: 1px solid var(--line-strong); border-radius: 999px; padding: 0 .5rem; }
.mcp-badge.write { border-style: dashed; }
.mcp-tree { list-style: none; margin: .4rem 0; padding: 0; display: grid; gap: .3rem; }
.mcp-tree li { display: grid; gap: .2rem; }
.mcp-tree .row { display: flex; flex-wrap: wrap; gap: .3rem .8rem; align-items: center; min-height: 2.25rem; }
.mcp-tree details { margin-left: 1.6rem; }
.mcp-panel h4 { margin: 1rem 0 .2rem; }
.mcp-panel .calls { font-size: .9rem; overflow-wrap: anywhere; }
@media (max-width: 760px) { .mcp-row { grid-template-columns: minmax(0, 1fr) auto; } .mcp-row input[type="text"], .mcp-row input[type="password"] { grid-column: 1 / -1; } }
"#;

/// Every text the script shows, in the page language.
fn strings(language: Language) -> String {
    let pairs: Vec<(&str, &str)> = vec![
        ("test", language.text(t::TEST)),
        ("save", language.text(t::SAVE)),
        ("add", language.text(t::ADD)),
        ("edit", language.text(t::EDIT)),
        ("testing", language.text(t::TESTING)),
        ("saving", language.text(t::SAVING)),
        ("test_ok", language.text(t::TEST_OK)),
        ("test_none", language.text(t::TEST_NONE)),
        ("test_fail", language.text(t::TEST_FAIL)),
        ("failed", language.text(t::FAILED)),
        ("read", language.text(t::TOOL_READ)),
        ("write", language.text(t::TOOL_WRITE)),
        ("tools", language.text(t::TOOLS)),
        ("tools_note", language.text(t::TOOLS_NOTE)),
        ("retest", language.text(t::RETEST)),
        ("disable", language.text(t::DISABLE)),
        ("enable", language.text(t::ENABLE)),
        ("delete", language.text(t::DELETE)),
        ("delete_ask", language.text(t::DELETE_ASK)),
        ("grants", language.text(t::GRANTS)),
        ("grants_note", language.text(t::GRANTS_NOTE)),
        ("grant_direct", language.text(t::GRANT_DIRECT)),
        ("grant_inherited", language.text(t::GRANT_INHERITED)),
        ("grant_narrow", language.text(t::GRANT_NARROW)),
        ("calls", language.text(t::CALLS)),
        ("no_calls", language.text(t::NO_CALLS)),
        ("no_tree", language.text(t::NO_TREE)),
        ("var_name", language.text(t::VAR_NAME)),
        ("var_value", language.text(t::VAR_VALUE)),
        ("var_secret", language.text(t::VAR_SECRET)),
        ("var_secret_set", language.text(t::VAR_SECRET_SET)),
        ("var_remove", language.text(t::VAR_REMOVE)),
        ("help_gh_local", language.text(t::HELP_GH_LOCAL)),
        ("help_gh_remote", language.text(t::HELP_GH_REMOTE)),
        ("docs", language.text(t::DOCS)),
        ("gh_doc_link", language.text(t::GH_DOC_LINK)),
        ("plain_db", language.text(t::PLAIN_DB)),
        ("required", language.text(t::FIELD_REQUIRED)),
    ];
    let map: serde_json::Map<String, serde_json::Value> = pairs.into_iter().map(|(k, v)| (k.to_string(), serde_json::Value::String(v.to_string()))).collect();
    // Never closes the script element, whatever a label holds.
    serde_json::Value::Object(map).to_string().replace('<', "\\u003c")
}

pub(crate) fn script(language: Language) -> String {
    format!("<script id=\"mcp-i18n\" type=\"application/json\">{}</script><script>{SCRIPT}</script>", strings(language))
}

const SCRIPT: &str = r#"
(function () {
  var T = JSON.parse(document.getElementById("mcp-i18n").textContent);
  var BASE = "/api/bots/v1/mcp-servers";
  var csrf = null;
  function token() {
    if (csrf !== null) { return Promise.resolve(csrf); }
    return fetch("/api/bots/v1/session", { credentials: "same-origin" }).then(function (r) { return r.json(); }).then(function (d) { csrf = d.csrf || ""; return csrf; });
  }
  function api(method, path, body) {
    return token().then(function (t) {
      return fetch(path, { method: method, credentials: "same-origin", headers: { "Content-Type": "application/json", "X-CSRF-Token": t }, body: body === undefined ? undefined : JSON.stringify(body) });
    }).then(function (r) { return r.json().catch(function () { return {}; }).then(function (d) { return { status: r.status, data: d }; }); });
  }
  function el(tag, attrs) {
    var node = document.createElement(tag);
    Object.keys(attrs || {}).forEach(function (k) {
      if (k === "text") { node.textContent = attrs[k]; } else if (k === "class") { node.className = attrs[k]; } else { node.setAttribute(k, attrs[k]); }
    });
    for (var i = 2; i < arguments.length; i++) { if (arguments[i]) { node.appendChild(arguments[i]); } }
    return node;
  }
  function $(id) { return document.getElementById(id); }
  function message(data) { return (data && data.error && data.error.message) || "?"; }

  // ---- the form ---------------------------------------------------------------------------
  var dialog = $("ajouter-mcp"), form = $("mcp-form"), editing = null, result = $("mcp-result");
  var PRESETS = {
    "github-local": { name: "github", type: "stdio", command: "github-mcp-server", args: ["stdio", "--read-only", "--toolsets=context,repos,issues,pull_requests"], ports: [443], env: [{ name: "GITHUB_PERSONAL_ACCESS_TOKEN", secret: true }], help: "help_gh_local", link: true },
    "github-remote": { name: "github-remote", type: "http", url: "https://api.githubcopilot.com/mcp/readonly", headers: [{ name: "Authorization", secret: true }, { name: "X-MCP-Toolsets", value: "context,issues,pull_requests,repos" }], help: "help_gh_remote", link: true }
  };
  function typeNow() { return form.querySelector('input[name="mcp-type"]:checked').value; }
  function showType() {
    var stdio = typeNow() === "stdio";
    $("mcp-stdio").hidden = !stdio; $("mcp-http").hidden = stdio;
  }
  function row(kind, item) {
    var secret = !!item.secret, isSet = secret && item.set;
    var name = el("input", { type: "text", "aria-label": T.var_name, placeholder: T.var_name, spellcheck: "false" });
    name.value = item.name || "";
    var value = el("input", { type: secret ? "password" : "text", "aria-label": T.var_value, placeholder: isSet ? T.var_secret_set : T.var_value, autocomplete: "off", spellcheck: "false" });
    if (!secret) { value.value = item.value || ""; }
    var box = el("input", { type: "checkbox" });
    box.checked = secret;
    box.addEventListener("change", function () { value.type = box.checked ? "password" : "text"; });
    var remove = el("button", { type: "button", class: "secondary small", text: "×", "aria-label": T.var_remove });
    var line = el("div", { class: "mcp-row" }, name, value, el("label", {}, box, el("span", { text: T.var_secret })), remove);
    line._isSet = isSet;
    remove.addEventListener("click", function () { line.remove(); });
    $("mcp-" + kind).appendChild(line);
  }
  function rows(kind) {
    return [].map.call($("mcp-" + kind).children, function (line) {
      var inputs = line.querySelectorAll("input");
      return { name: inputs[0].value.trim(), value: inputs[1].value, secret: inputs[2].checked, set: line._isSet };
    }).filter(function (r) { return r.name; });
  }
  function lines(id) { return $(id).value.split("\n").map(function (s) { return s.trim(); }).filter(Boolean); }
  function reset(server) {
    editing = server ? server.id : null;
    result.textContent = ""; $("mcp-preset").value = ""; $("mcp-preset-help").hidden = true;
    $("mcp-env").textContent = ""; $("mcp-headers").textContent = "";
    server = server || {};
    $("mcp-name").value = server.name || "";
    form.querySelector('input[name="mcp-type"][value="' + (server.type || "stdio") + '"]').checked = true;
    $("mcp-command").value = server.command || "";
    $("mcp-args").value = (server.args || []).join("\n");
    $("mcp-cwd").value = server.cwd || "";
    $("mcp-ports").value = (server.net_ports || []).join(", ");
    $("mcp-paths").value = (server.read_paths || []).join("\n");
    $("mcp-url").value = server.url || "";
    $("mcp-connect").value = Math.round((server.connect_timeout_ms || 10000) / 1000);
    $("mcp-call").value = Math.round((server.call_timeout_ms || 30000) / 1000);
    $("mcp-output").value = Math.round((server.max_output_bytes || 65536) / 1024);
    (server.env || []).forEach(function (e) { row("env", e); });
    (server.headers || []).forEach(function (e) { row("headers", e); });
    $("ajouter-mcp-titre").textContent = editing ? T.edit : T.add;
    showType();
  }
  function applyPreset(key) {
    var p = PRESETS[key], help = $("mcp-preset-help");
    if (!p) { help.hidden = true; return; }
    reset(null);
    $("mcp-preset").value = key;
    $("mcp-name").value = p.name;
    form.querySelector('input[name="mcp-type"][value="' + p.type + '"]').checked = true;
    $("mcp-command").value = p.command || "";
    $("mcp-args").value = (p.args || []).join("\n");
    $("mcp-ports").value = (p.ports || []).join(", ");
    $("mcp-url").value = p.url || "";
    (p.env || []).forEach(function (e) { row("env", e); });
    (p.headers || []).forEach(function (e) { row("headers", e); });
    help.textContent = T[p.help] + " ";
    help.appendChild(el("a", { href: T.gh_doc_link, target: "_blank", rel: "noopener", text: T.docs }));
    help.hidden = false;
    showType();
  }
  function body() {
    var stdio = typeNow() === "stdio";
    var data = {
      name: $("mcp-name").value.trim(), type: typeNow(),
      connect_timeout_ms: Math.round(Number($("mcp-connect").value) * 1000),
      call_timeout_ms: Math.round(Number($("mcp-call").value) * 1000),
      max_output_bytes: Math.round(Number($("mcp-output").value) * 1024)
    };
    function pairs(kind) { return rows(kind).map(function (r) { return r.secret ? { name: r.name, value: r.value, secret: true } : { name: r.name, value: r.value }; }); }
    if (stdio) {
      data.command = $("mcp-command").value.trim(); data.args = lines("mcp-args"); data.cwd = $("mcp-cwd").value.trim();
      data.net_ports = $("mcp-ports").value.split(",").map(function (s) { return parseInt(s.trim(), 10); }).filter(function (n) { return n > 0; });
      data.read_paths = lines("mcp-paths"); data.env = pairs("env");
    } else { data.url = $("mcp-url").value.trim(); data.headers = pairs("headers"); }
    return data;
  }
  function showTools(tools) {
    var list = el("ul", { class: "mcp-tools" });
    tools.forEach(function (tool) {
      list.appendChild(el("li", {}, el("span", {}, el("strong", { text: tool.name }), document.createTextNode(" "),
        el("span", { class: "mcp-badge " + tool.class, text: tool.read_only ? T.read : T.write })), el("span", { class: "muted", text: tool.description || "" })));
    });
    return list;
  }
  function showTest(data) {
    result.textContent = "";
    if (!data.ok) {
      var err = data.error || {};
      var p = el("p", { class: "bad" }, el("strong", { text: T.test_fail + " " }), document.createTextNode(err.message || "?"));
      result.appendChild(p);
      if (err.code === "command_not_found" && $("mcp-preset").value === "github-local") {
        result.appendChild(el("p", {}, el("a", { href: T.gh_doc_link, target: "_blank", rel: "noopener", text: T.docs })));
      }
      return;
    }
    var head = (data.server && data.server.name ? data.server.name + " " + (data.server.version || "") + ", " : "") + data.millis + " ms. ";
    result.appendChild(el("p", {}, el("strong", { text: (data.tools.length ? T.test_ok : T.test_none) + " " }), document.createTextNode(head + data.tools.length + " tools")));
    if (data.tools.length) { result.appendChild(showTools(data.tools)); result.appendChild(el("p", { class: "muted", text: T.tools_note })); }
  }
  function busy(on, label) {
    $("mcp-test").disabled = on; $("mcp-save").disabled = on;
    if (on) { result.textContent = label; }
  }
  function validate() {
    var data = body();
    if (!data.name) { result.textContent = T.required; $("mcp-name").focus(); return null; }
    return data;
  }
  $("mcp-preset").addEventListener("change", function () { applyPreset($("mcp-preset").value); });
  [].forEach.call(form.querySelectorAll('input[name="mcp-type"]'), function (r) { r.addEventListener("change", showType); });
  [].forEach.call(form.querySelectorAll("[data-mcp-row]"), function (b) { b.addEventListener("click", function () { row(b.dataset.mcpRow, {}); }); });
  $("mcp-cancel").addEventListener("click", function () { dialog.close(); });
  $("mcp-test").addEventListener("click", function () {
    var data = validate(); if (!data) { return; }
    if (editing) { data.id = editing; }
    busy(true, T.testing);
    api("POST", BASE + "/test", data).then(function (r) {
      busy(false);
      if (r.status !== 200) { result.textContent = T.failed + " " + message(r.data); return; }
      showTest(r.data);
    });
  });
  form.addEventListener("submit", function (event) {
    event.preventDefault();
    var data = validate(); if (!data) { return; }
    busy(true, T.saving);
    var call = editing ? api("PATCH", BASE + "/" + editing, data) : api("POST", BASE, data);
    call.then(function (r) {
      if (r.status !== 200 && r.status !== 201) { busy(false); result.textContent = T.failed + " " + message(r.data); return null; }
      // Connect once so the tools and the status are known.
      return api("POST", BASE + "/" + r.data.id + "/test").then(function () {
        try { sessionStorage.setItem("mcp-open", "mcp-" + r.data.id); } catch (e) { /* no storage */ }
        location.reload();
      });
    });
  });
  [].forEach.call(document.querySelectorAll("[data-mcp-add]"), function (b) { b.addEventListener("click", function () { reset(null); }); });

  // ---- the panel of a server ----------------------------------------------------------------
  function walk(nodes, parent, depth, out) {
    nodes.forEach(function (n) { out.push({ id: n.id, label: n.label, parent: parent, depth: depth }); walk(n.children || [], n.id, depth + 1, out); });
    return out;
  }
  function when(at) { return at ? new Date(at * 1000).toLocaleString() : ""; }

  function render(mount, id) {
    Promise.all([api("GET", BASE + "/" + id), api("GET", BASE + "/" + id + "/tools"), api("GET", BASE + "/" + id + "/grants"), api("GET", "/api/bots/v1/tree"), api("GET", BASE + "/" + id + "/calls?limit=5"), api("GET", BASE)]).then(function (all) {
      var server = all[0].data, tools = (all[1].data.tools || []), grants = all[2].data, tree = walk(all[3].data.tree || [], null, 0, []), calls = (all[4].data.calls || []);
      mount.textContent = "";
      var panel = el("div", { class: "mcp-panel" });
      var note = el("p", { class: "conn-result", role: "status", "aria-live": "polite" });
      function refresh() { render(mount, id); }
      var buttons = el("div", { class: "conn-actions" });
      var edit = el("button", { type: "button", class: "secondary", text: T.edit });
      edit.addEventListener("click", function () { reset(server); dialog.showModal(); });
      var retest = el("button", { type: "button", class: "secondary", text: T.retest });
      retest.addEventListener("click", function () {
        note.textContent = T.testing;
        api("POST", BASE + "/" + id + "/test").then(function (r) {
          if (!r.data.ok) { note.textContent = T.test_fail + " " + ((r.data.error || {}).message || "?"); return; }
          refresh();
        });
      });
      var toggle = el("button", { type: "button", class: "secondary", text: server.enabled ? T.disable : T.enable });
      toggle.addEventListener("click", function () {
        var data = { name: server.name, type: server.type, command: server.command, args: server.args, cwd: server.cwd, url: server.url, net_ports: server.net_ports, read_paths: server.read_paths,
          connect_timeout_ms: server.connect_timeout_ms, call_timeout_ms: server.call_timeout_ms, max_output_bytes: server.max_output_bytes, enabled: !server.enabled,
          env: server.env.map(function (e) { return e.secret ? { name: e.name, secret: true } : { name: e.name, value: e.value }; }),
          headers: server.headers.map(function (e) { return e.secret ? { name: e.name, secret: true } : { name: e.name, value: e.value }; }) };
        api("PATCH", BASE + "/" + id, data).then(function () { try { sessionStorage.setItem("mcp-open", "mcp-" + id); } catch (e) { /* no storage */ } location.reload(); });
      });
      var del = el("button", { type: "button", class: "danger", text: T.delete });
      del.addEventListener("click", function () {
        if (!del.classList.contains("asking")) { del.classList.add("asking"); del.textContent = T.delete_ask; return; }
        api("DELETE", BASE + "/" + id).then(function () { location.reload(); });
      });
      del.addEventListener("blur", function () { del.classList.remove("asking"); del.textContent = T.delete; });
      [edit, retest, toggle, del].forEach(function (b) { buttons.appendChild(b); });
      panel.appendChild(buttons); panel.appendChild(note);

      // tools
      panel.appendChild(el("h4", { text: T.tools }));
      panel.appendChild(el("p", { class: "muted", text: T.tools_note }));
      var list = el("ul", { class: "mcp-tools" });
      tools.forEach(function (tool) {
        var box = el("input", { type: "checkbox", "data-tool": tool.name });
        box.checked = tool.enabled;
        box.addEventListener("change", function () {
          api("PATCH", BASE + "/" + id + "/tools/" + encodeURIComponent(tool.name), { enabled: box.checked }).then(refresh);
        });
        list.appendChild(el("li", {}, el("label", {}, box, el("span", { text: tool.name }), el("span", { class: "mcp-badge " + tool.class, text: tool.read_only ? T.read : T.write })), el("span", { class: "muted", text: tool.description || "" })));
      });
      panel.appendChild(list);

      // grants: a tree of the branches
      panel.appendChild(el("h4", { text: T.grants }));
      panel.appendChild(el("p", { class: "muted", text: T.grants_note }));
      var direct = {}, effective = grants.effective || {};
      (grants.grants || []).forEach(function (g) { direct[g.space] = g; });
      var tr = el("ul", { class: "mcp-tree" });
      if (!tree.length) { panel.appendChild(el("p", { class: "muted", text: T.no_tree })); }
      tree.forEach(function (space) {
        var box = el("input", { type: "checkbox", "data-space": space.id });
        box.checked = !!direct[space.id];
        box.addEventListener("change", function () {
          (box.checked ? api("PUT", BASE + "/" + id + "/grants/" + encodeURIComponent(space.id), { tools: null }) : api("DELETE", BASE + "/" + id + "/grants/" + encodeURIComponent(space.id))).then(function (r) {
            if (r.status >= 400) { note.textContent = T.failed + " " + message(r.data); }
            refresh();
          });
        });
        var line = el("div", { class: "row", style: "padding-left:" + (space.depth * 1.2) + "rem" }, el("label", {}, box, el("span", { text: space.label })));
        var eff = effective[space.id];
        if (eff && !direct[space.id]) { line.appendChild(el("span", { class: "mcp-badge", text: T.grant_inherited })); }
        var item = el("li", {}, line);
        if (eff) {
          var up = space.parent && effective[space.parent] ? effective[space.parent] : null;
          var candidates = up || tools.filter(function (x) { return x.enabled; }).map(function (x) { return x.name; });
          var more = el("details", {}, el("summary", { text: T.grant_narrow + " (" + eff.length + ")" }));
          var boxes = candidates.map(function (name) {
            var b = el("input", { type: "checkbox", "data-narrow": name }); b.checked = eff.indexOf(name) >= 0;
            more.appendChild(el("label", { style: "display:block" }, b, document.createTextNode(" " + name)));
            return b;
          });
          var apply = el("button", { type: "button", class: "secondary small", text: T.save });
          apply.addEventListener("click", function () {
            var chosen = boxes.filter(function (b) { return b.checked; }).map(function (b) { return b.dataset.narrow; });
            api("PUT", BASE + "/" + id + "/grants/" + encodeURIComponent(space.id), { tools: chosen.length === candidates.length && !direct[space.id] ? null : chosen }).then(function (r) {
              if (r.status >= 400) { note.textContent = T.failed + " " + message(r.data); return; }
              refresh();
            });
          });
          more.appendChild(apply); item.appendChild(more);
        }
        tr.appendChild(item);
      });
      panel.appendChild(tr);

      // recent calls
      panel.appendChild(el("h4", { text: T.calls }));
      if (!calls.length) { panel.appendChild(el("p", { class: "muted", text: T.no_calls })); }
      var log = el("ul", { class: "calls" });
      calls.forEach(function (c) { log.appendChild(el("li", { text: when(c.at) + " · " + c.space + " · " + c.tool + " · " + c.status })); });
      panel.appendChild(log);
      if (all[5].data && all[5].data.database_encrypted === false) { panel.appendChild(el("p", { class: "muted", text: T.plain_db })); }
      mount.appendChild(panel);
    });
  }
  [].forEach.call(document.querySelectorAll('.node[data-node^="mcp-"]'), function (node) {
    node.addEventListener("click", function () {
      setTimeout(function () {
        var panel = document.getElementById("panel-" + node.dataset.node);
        if (!panel || panel.hidden) { return; }
        var mount = panel.querySelector(".mcp-mount");
        if (mount) { render(mount, mount.dataset.mcpId); }
      }, 0);
    });
  });
  var wanted = null;
  try { wanted = sessionStorage.getItem("mcp-open"); sessionStorage.removeItem("mcp-open"); } catch (e) { /* no storage */ }
  if (wanted) { var target = document.getElementById("node-" + wanted); if (target) { target.click(); } }
})();
"#;
