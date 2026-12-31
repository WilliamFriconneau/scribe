// SPDX-License-Identifier: AGPL-3.0-only
// Detail panel of a node: status, scope, last use, facts, tools with one switch each (MCP servers),
// and the actions that apply (test, revoke, switch off, remove).

import { KIND_ICON, STATUS_DOT, statusKey, when } from "./model.js";
import { modelName } from "../../core/text.js";

const enc = encodeURIComponent;

export function renderPanel({ ctx, node, container, reload, close, overview }) {
  const { ui } = ctx;
  const { h, icon, iconButton, button, status, banner, toggleSwitch, chip, openDialog, boxedList, row } = ui;
  const tr = ctx.t;
  const label = node.label || tr(`conn.kind.${node.kind}`);
  const head = h("header", null,
    h("span", { class: "prefix" }, icon(KIND_ICON[node.kind] || "plug")),
    h("div", { class: "conn-title" }, h("h3", { id: "conn-detail-h" }, label), h("p", null, tr(`conn.kind.${node.kind}`))),
    iconButton({ icon: "x", label: tr("conn.panel.close"), onClick: close }));
  container.setAttribute("aria-labelledby", "conn-detail-h");

  const facts = [[tr("conn.panel.status"), status({ kind: STATUS_DOT[node.status] || "neutral", label: tr(statusKey(node)) })]];
  if (node.scope) facts.push([tr("conn.panel.scope"), node.scope]);
  if (node.kind === "key" || node.kind === "assistant" || node.kind === "mcp") facts.push([tr("conn.panel.last"), when(ctx, node.last_use, tr("conn.panel.never"))]);
  if (node.kind === "key") facts.push([tr("conn.panel.ends"), node.expires ? when(ctx, node.expires) : tr("conn.panel.none")]);
  if (node.created) facts.push([tr("conn.panel.created"), when(ctx, node.created)]);
  for (const fact of node.facts || []) {
    // The server names its own facts in the reader's language; those added here are named here.
    const name = node.origin === "server" ? fact.name : tr(`conn.fact.${fact.name}`);
    facts.push([name, name === tr("conn.fact.model") ? modelName(fact.value) : fact.value]);
  }
  const dl = h("dl", { class: "conn-facts" });
  for (const [name, value] of facts) dl.append(h("div", null, h("dt", null, name), h("dd", null, value)));

  const body = [dl];
  if (node.status === "error") body.unshift(banner({ kind: "danger", inline: true, text: node.expired ? tr("conn.panel.expired") : tr("conn.panel.error") }));
  if (node.status === "revoked") body.unshift(banner({ kind: "info", inline: true, text: tr("conn.panel.revoked") }));
  if (node.kind === "browser") body.unshift(banner({ kind: "info", inline: true, text: tr("conn.browser.soon.text") }), h("p", { class: "conn-note" }, tr("conn.browser.fixture")));
  if (node.kind === "harness") body.push(h("p", { class: "conn-note" }, tr("conn.harness.text")));
  if (node.kind === "account") body.push(h("p", { class: "conn-note" }, tr("conn.account.text")));
  if (node.kind === "setup") body.push(h("p", { class: "conn-note" }, tr("conn.setup.text")));
  if (node.kind === "provider") body.push(h("p", { class: "conn-note" }, tr("conn.provider.text")));

  const actions = h("div", { class: "conn-actions" });
  const result = h("p", { class: "conn-result", role: "status", "aria-live": "polite" });
  const fail = (key, error) => ctx.toast({ message: error?.code === "last_admin_key" ? tr("conn.action.last_admin") : `${tr(key)} ${error?.message || ""}`.trim() });

  function confirm({ titleKey, textKey, goKey, run, doneKey }) {
    const go = button({ label: tr(goKey), variant: "destructive", onClick: async () => {
      dialog.close();
      try {
        await run();
        ctx.toast({ message: tr(doneKey) });
        await reload();
      } catch (error) {
        fail("conn.action.failed", error);
      }
    } });
    const dialog = openDialog({ title: tr(titleKey), body: h("p", null, tr(textKey, { name: label })), footer: [button({ label: tr("conn.action.cancel"), onClick: () => dialog.close() }), go] });
  }

  if (node.revocable) {
    actions.append(button({ label: tr("conn.action.revoke"), variant: "destructive", onClick: () => confirm({
      titleKey: "conn.action.revoke.confirm.title", textKey: "conn.action.revoke.confirm.text", goKey: "conn.action.revoke", doneKey: "conn.action.revoked",
      run: () => ctx.api.post(`connections/${enc(node.id)}/revoke`, {}),
    }) }));
  }
  if (node.kind === "storage" || node.kind === "markdown") actions.append(button({ label: tr("conn.action.storage"), href: "/storage" }));
  if (node.kind === "provider") actions.append(button({ label: tr("conn.action.providers"), href: "/providers" }));
  if (node.kind === "harness" || node.provider) actions.append(button({ label: tr("conn.action.manage"), href: "#/settings/harnesses" }));
  if (node.provider) {
    actions.append(button({ label: tr("conn.action.test"), onClick: async (event) => {
      const target = event.currentTarget;
      target.disabled = true;
      try {
        const reply = await ctx.api.post(`providers/${enc(node.provider.id)}/test`, {});
        result.textContent = reply.ok ? tr("hx.test.ok", { model: modelName(reply.report?.model) }) : tr("hx.test.failed");
      } catch {
        result.textContent = tr("hx.test.failed");
      }
      target.disabled = false;
    } }));
  }

  const toolsSlot = h("div", { class: "conn-tools" });
  if (node.kind === "mcp" && node.mcp_id) {
    const id = node.mcp_id;
    actions.append(
      button({ label: tr("conn.action.test"), onClick: async (event) => {
        const target = event.currentTarget;
        target.disabled = true;
        try {
          const reply = await ctx.api.post(`mcp-servers/${enc(id)}/test`, {});
          ctx.toast({ message: reply.ok === false ? `${tr("conn.action.test.failed")} ${reply.error?.message || ""}` : tr("conn.action.tested", { n: reply.tools?.length ?? 0 }) });
          await reload();
        } catch (error) {
          ctx.toast({ message: `${tr("conn.action.test.failed")} ${error?.message || ""}` });
        }
        target.disabled = false;
      } }),
      button({ label: node.status === "disabled" ? tr("conn.action.enable") : tr("conn.action.disable"), onClick: async () => {
        try {
          await ctx.api.patch(`mcp-servers/${enc(id)}`, { ...(await serverBody(ctx, id)), enabled: node.status === "disabled" });
          await reload();
        } catch (error) {
          fail("conn.action.failed", error);
        }
      } }),
      button({ label: tr("conn.action.remove"), variant: "destructive", onClick: () => confirm({
        titleKey: "conn.action.remove.confirm.title", textKey: "conn.action.remove.confirm.text", goKey: "conn.action.remove", doneKey: "conn.action.removed",
        run: () => ctx.api.del(`mcp-servers/${enc(id)}`),
      }) }));
    drawTools();
  }

  async function drawTools() {
    const id = node.mcp_id;
    let tools = [];
    try {
      tools = (await ctx.api.get(`mcp-servers/${enc(id)}/tools`, { signal: ctx.signal })).tools || [];
    } catch (error) {
      if (error?.name === "AbortError") return;
    }
    const rows = tools.map((tool) => {
      const write = tool.class === "write";
      const toggle = toggleSwitch({ label: tr("conn.tools.switch", { name: tool.name }), checked: !!tool.enabled, onChange: async (enabled) => {
        try {
          await ctx.api.patch(`mcp-servers/${enc(id)}/tools/${enc(tool.name)}`, { enabled });
        } catch {
          toggle.setAttribute("aria-checked", String(!enabled));
          ctx.toast({ message: tr("conn.tools.failed") });
        }
      } });
      return row({
        title: h("span", { class: "conn-toolname" }, tool.name), subtitle: tool.description || undefined,
        suffix: [chip({ label: write ? tr("conn.tools.ask") : tr("conn.tools.read"), outline: true, title: write ? tr("conn.tools.ask.tip") : undefined, icon: write ? "lock" : "eye" }), toggle],
      });
    });
    toolsSlot.replaceChildren(
      h("h4", null, tr("conn.tools.title")), h("p", { class: "conn-note" }, tr("conn.tools.text")),
      rows.length ? boxedList(rows, { label: tr("conn.tools.title") }) : h("p", { class: "conn-note" }, tr("conn.tools.none")),
      h("p", { class: "conn-note" }, tr("conn.tools.reach")));
  }

  container.replaceChildren(head, ...body, toolsSlot, actions, result);
  void overview;
}

/** A PATCH of a server needs its fields again; read them, drop what the server does not accept back. */
async function serverBody(ctx, id) {
  const s = await ctx.api.get(`mcp-servers/${encodeURIComponent(id)}`, { signal: ctx.signal });
  const pairs = (list) => (list || []).map((p) => (p.secret ? { name: p.name, secret: true } : { name: p.name, value: p.value, secret: false }));
  return { name: s.name, type: s.type, command: s.command, args: s.args, cwd: s.cwd, url: s.url, env: pairs(s.env), headers: pairs(s.headers), connect_timeout_ms: s.connect_timeout_ms, call_timeout_ms: s.call_timeout_ms, max_output_bytes: s.max_output_bytes, net_ports: s.net_ports, read_paths: s.read_paths };
}
