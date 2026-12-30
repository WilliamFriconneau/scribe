// SPDX-License-Identifier: AGPL-3.0-only
// "Add a source": choose what to connect, connect it (with a Test), then allow tools and folders.
// Real routes: `mcp-servers` (create, test, tools, grants). Browser is a "soon" entry (#294); the
// GitHub preset is read only (write mode is another ticket).

import { openWizard } from "./wizard.js";

const enc = encodeURIComponent;
const NAME = /^[A-Za-z0-9_.-]{1,64}$/;

/** Split an arguments line on spaces, keeping "quoted parts" together. */
export function splitArgs(text) {
  return [...String(text).matchAll(/"([^"]*)"|'([^']*)'|(\S+)/g)].map((m) => m[1] ?? m[2] ?? m[3]);
}

export function openAddSource(ctx, { done }) {
  const { ui } = ctx;
  const { h, button, field, input, segmented, toggleSwitch, banner, icon, chip } = ui;
  const tr = ctx.t;
  const wizard = openWizard(ctx, { title: tr("conn.src.title"), total: 3 });
  const draft = { kind: "mcp", name: "", type: "stdio", command: "", args: "", url: "", env: [], headers: [], token: "" };
  let tools = [];
  const enabled = new Map();
  const folders = new Set();

  const cancel = button({ label: tr("conn.action.cancel"), onClick: () => wizard.dialog.close() });

  // ---- step 1 ----
  const CHOICES = [
    ["mcp", "plug", "conn.src.mcp", true], ["github", "branch", "conn.src.github", true], ["browser", "globe", "conn.src.browser", false],
    ["harness", "terminal", "conn.src.harness", true], ["storage", "database", "conn.src.storage", true],
  ];
  function stepChoose() {
    const list = h("ul", { class: "boxed conn-choices", role: "radiogroup", "aria-label": tr("conn.src.choose") });
    const buttons = [];
    const paint = () => buttons.forEach((b) => { b.setAttribute("aria-checked", String(b.dataset.value === draft.kind)); b.tabIndex = b.dataset.value === draft.kind ? 0 : -1; });
    for (const [value, iconName, key, enabledChoice] of CHOICES) {
      const b = h("button", { type: "button", role: "radio", class: "row-hit", "data-value": value, disabled: !enabledChoice, onclick: () => { draft.kind = value; paint(); } },
        h("span", { class: "prefix" }, icon(iconName)), h("span", { class: "body" }, h("span", { class: "rt" }, tr(key)), h("span", { class: "rs" }, tr(`${key}.text`))),
        enabledChoice ? null : chip({ label: tr("conn.status.soon"), outline: true }));
      buttons.push(b);
      list.append(h("li", { class: "row activatable", role: "none" }, b));
    }
    list.addEventListener("keydown", (event) => {
      const at = buttons.findIndex((b) => b === document.activeElement);
      const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[event.key];
      if (at < 0 || !step) return;
      event.preventDefault();
      let next = at;
      do next = (next + step + buttons.length) % buttons.length; while (buttons[next].disabled);
      draft.kind = buttons[next].dataset.value;
      paint();
      buttons[next].focus();
    });
    paint();
    const next = button({ label: tr("conn.next"), variant: "suggested", onClick: () => {
      if (draft.kind === "harness") { wizard.dialog.close(); ctx.router.go("#/settings/harnesses"); return; }
      if (draft.kind === "storage") { location.assign("/storage"); return; }
      if (draft.kind === "github") Object.assign(draft, { name: draft.name || "github", type: "http", url: "https://api.githubcopilot.com/mcp/readonly" });
      stepConnect();
    } });
    wizard.set(1, [h("p", { class: "conn-lead" }, tr("conn.src.choose")), list], [cancel, next]);
  }

  // ---- step 2 ----
  function varsEditor(kind) {
    const rows = draft[kind];
    const box = h("div", { class: "conn-vars" });
    const draw = () => {
      box.replaceChildren(h("p", { class: "conn-note" }, tr("conn.src.var.hint")));
      rows.forEach((entry, i) => {
        const name = input("text", { value: entry.name, placeholder: tr("conn.src.var.name"), "aria-label": `${tr("conn.src.var.name")} ${i + 1}`, autocomplete: "off", spellcheck: "false", maxlength: "100" });
        const value = input(entry.secret ? "password" : "text", { value: entry.value, placeholder: tr("conn.src.var.value"), "aria-label": `${tr("conn.src.var.value")} ${i + 1}`, autocomplete: "off", spellcheck: "false" });
        name.addEventListener("input", () => { entry.name = name.value; });
        value.addEventListener("input", () => { entry.value = value.value; });
        const hide = toggleSwitch({ label: `${tr("conn.src.var.secret")} ${i + 1}`, checked: entry.secret, onChange: (on) => { entry.secret = on; value.type = on ? "password" : "text"; } });
        box.append(h("div", { class: "conn-var" }, name, value, h("label", { class: "conn-var-secret" }, hide, h("span", null, tr("conn.src.var.secret"))),
          ui.iconButton({ icon: "x", label: tr("conn.src.var.remove", { n: i + 1 }), onClick: () => { rows.splice(i, 1); draw(); } })));
      });
      box.append(button({ label: tr("conn.src.var.add"), icon: "plus", variant: "flat", size: "sm", onClick: () => { rows.push({ name: "", value: "", secret: true }); draw(); } }));
    };
    draw();
    return h("fieldset", { class: "conn-fieldset" }, h("legend", null, tr(kind === "env" ? "conn.src.vars.env" : "conn.src.vars.headers")), box);
  }

  function body() {
    const args = splitArgs(draft.args);
    const pairs = (list) => list.filter((p) => p.name.trim()).map((p) => (p.secret ? { name: p.name.trim(), value: p.value || null, secret: true } : { name: p.name.trim(), value: p.value, secret: false }));
    const out = { name: draft.name.trim(), type: draft.type };
    if (draft.kind === "github") {
      out.type = "http";
      out.url = draft.url;
      out.headers = [{ name: "Authorization", value: draft.token ? `Bearer ${draft.token.trim()}` : null, secret: true }, { name: "X-MCP-Toolsets", value: "context,repos,issues,pull_requests", secret: false }];
      return out;
    }
    if (draft.type === "stdio") Object.assign(out, { command: draft.command.trim(), args, env: pairs(draft.env) });
    else Object.assign(out, { url: draft.url.trim(), headers: pairs(draft.headers) });
    return out;
  }

  function stepConnect() {
    const github = draft.kind === "github";
    const problem = h("div", { "aria-live": "polite" });
    const probe = h("div", { "aria-live": "polite", class: "conn-probe" });
    const name = input("text", { value: draft.name, maxlength: "64", autocomplete: "off", spellcheck: "false", autocapitalize: "off" });
    name.addEventListener("input", () => { draft.name = name.value; });
    const parts = [field({ label: tr("conn.src.name"), control: name, hint: tr("conn.src.name.hint") })];
    if (github) {
      const token = input("password", { autocomplete: "new-password", spellcheck: "false", value: draft.token });
      token.addEventListener("input", () => { draft.token = token.value; });
      parts.push(field({ label: tr("conn.src.github.token"), control: token, hint: tr("conn.src.github.token.hint") }));
      const write = toggleSwitch({ label: tr("conn.src.github.write"), checked: false, disabled: true });
      parts.push(h("div", { class: "cfg-inline" }, write, h("span", null, `${tr("conn.src.github.write")}. ${tr("conn.src.github.write.soon")}`)));
    } else {
      const type = segmented({ label: tr("conn.src.type"), value: draft.type, options: [{ value: "stdio", label: tr("conn.src.type.stdio") }, { value: "http", label: tr("conn.src.type.http") }], onChange: (v) => { draft.type = v; sync(); } });
      parts.push(h("div", { class: "field" }, h("span", { class: "label" }, tr("conn.src.type")), type.el));
      const local = h("div", { class: "conn-sub" });
      const remote = h("div", { class: "conn-sub" });
      const command = input("text", { value: draft.command, autocomplete: "off", spellcheck: "false", maxlength: "500" });
      command.addEventListener("input", () => { draft.command = command.value; });
      const args = input("text", { value: draft.args, autocomplete: "off", spellcheck: "false" });
      args.addEventListener("input", () => { draft.args = args.value; });
      local.append(field({ label: tr("conn.src.command"), control: command, hint: tr("conn.src.command.hint") }), field({ label: tr("conn.src.args"), control: args, hint: tr("conn.src.args.hint") }), varsEditor("env"));
      const url = input("url", { value: draft.url, autocomplete: "off", spellcheck: "false", placeholder: "https://" });
      url.addEventListener("input", () => { draft.url = url.value; });
      remote.append(field({ label: tr("conn.src.url"), control: url, hint: tr("conn.src.url.hint") }), varsEditor("headers"));
      const sync = () => { local.hidden = draft.type !== "stdio"; remote.hidden = draft.type !== "http"; };
      parts.push(local, remote);
      sync();
    }
    const test = button({ label: tr("conn.src.test"), onClick: async () => {
      problem.replaceChildren();
      if (!NAME.test(draft.name.trim())) return void problem.replaceChildren(banner({ kind: "danger", inline: true, text: tr("conn.src.field.bad", { message: tr("conn.src.name.hint") }) }));
      test.disabled = true;
      probe.replaceChildren(h("p", { class: "conn-note" }, tr("conn.cli.waiting")));
      try {
        const reply = await ctx.api.post("mcp-servers/test", body());
        if (reply.ok === false) probe.replaceChildren(banner({ kind: "danger", inline: true, text: `${tr("conn.src.test.failed")} ${reply.error?.message || ""}` }));
        else {
          tools = reply.tools || [];
          probe.replaceChildren(banner({ kind: "info", inline: true, text: tr("conn.src.test.ok", { n: tools.length }) }));
        }
      } catch (error) {
        probe.replaceChildren(banner({ kind: "danger", inline: true, text: `${tr("conn.src.field.bad", { message: error?.message || "" })}` }));
      }
      test.disabled = false;
    } });
    const next = button({ label: tr("conn.next"), variant: "suggested", onClick: () => {
      problem.replaceChildren();
      if (!NAME.test(draft.name.trim())) return void problem.replaceChildren(banner({ kind: "danger", inline: true, text: tr("conn.src.field.bad", { message: tr("conn.src.name.hint") }) }));
      stepTools();
    } });
    wizard.set(2, [h("div", { class: "conn-form" }, parts), test, probe, problem], [button({ label: tr("conn.back"), onClick: stepChoose }), next]);
  }

  // ---- step 3 ----
  async function stepTools() {
    for (const tool of tools) if (!enabled.has(tool.name)) enabled.set(tool.name, true);
    const rows = tools.map((tool) => {
      const write = tool.class === "write";
      const sw = toggleSwitch({ label: tr("conn.tools.switch", { name: tool.name }), checked: enabled.get(tool.name) !== false, onChange: (on) => enabled.set(tool.name, on) });
      return ui.row({ title: h("span", { class: "conn-toolname" }, tool.name), subtitle: tool.description || undefined, clamp: 1,
        suffix: [chip({ label: write ? tr("conn.tools.ask") : tr("conn.tools.read"), outline: true, icon: write ? "lock" : "eye", title: write ? tr("conn.tools.ask.tip") : undefined }), sw] });
    });
    const toolList = rows.length ? ui.boxedList(rows, { label: tr("conn.tools.title") }) : h("p", { class: "conn-note" }, tr("conn.tools.none"));
    const folderBox = h("div", { class: "conn-roots" }, ui.skeleton({ rows: 1 }));
    ctx.api.tree().then((data) => {
      const roots = data.tree || [];
      folderBox.replaceChildren(roots.length ? ui.boxedList(roots.map((node) => {
        const sw = toggleSwitch({ label: node.label, checked: folders.has(node.id), onChange: (on) => (on ? folders.add(node.id) : folders.delete(node.id)) });
        return ui.row({ icon: "folder", title: node.label, clamp: 1, suffix: sw });
      }), { label: tr("conn.src.folders") }) : h("p", { class: "conn-note" }, tr("conn.empty.sources")));
    }).catch(() => folderBox.replaceChildren());
    const problem = h("div", { "aria-live": "polite" });
    const create = button({ label: tr("conn.src.create"), variant: "suggested", onClick: async () => {
      create.disabled = true;
      problem.replaceChildren();
      try {
        const server = await ctx.api.post("mcp-servers", body());
        const probe = await ctx.api.post(`mcp-servers/${enc(server.id)}/test`, {}).catch(() => null);
        for (const tool of probe?.tools || tools) {
          const want = enabled.get(tool.name) !== false;
          if (want !== !!tool.enabled) await ctx.api.patch(`mcp-servers/${enc(server.id)}/tools/${enc(tool.name)}`, { enabled: want }).catch(() => {});
        }
        for (const space of folders) await ctx.api.put(`mcp-servers/${enc(server.id)}/grants/${enc(space)}`, { tools: null }).catch(() => {});
        wizard.dialog.close();
        ctx.toast({ message: tr("conn.src.created") });
        done();
      } catch (error) {
        create.disabled = false;
        problem.replaceChildren(banner({ kind: "danger", inline: true, text: `${tr("conn.src.create.failed")} ${error?.message || ""}` }));
      }
    } });
    wizard.set(3, [h("h4", null, tr("conn.src.tools")), h("p", { class: "conn-note" }, tr("conn.src.tools.text")), toolList, h("h4", null, tr("conn.src.folders")), h("p", { class: "conn-note" }, tr("conn.src.folders.text")), folderBox, problem],
      [button({ label: tr("conn.back"), onClick: stepConnect }), create]);
  }

  stepChoose();
}
