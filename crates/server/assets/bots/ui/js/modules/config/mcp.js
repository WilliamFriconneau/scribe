// SPDX-License-Identifier: AGPL-3.0-only
// "MCP servers" group of the Config tab: a picker over the global registry (Connections declares
// servers), one switch per server for this folder. Real routes: `mcp-servers` and its grants.
// Inheritance is tighten-only: a grant covers the folder and everything below; a folder below can
// narrow it (an empty list) and never widen it, which the server also enforces.
import { whyFailed } from "../../core/errors.js";

const enc = encodeURIComponent;

export function mcpGroup(ctx, folderId, labelOf) {
  const { ui } = ctx;
  const { h, boxedList, row, toggleSwitch, group, skeleton, banner } = ui;
  const tr = ctx.t;
  const chain = (ctx.folder?.path || []).map((part) => part.id);
  const ancestors = chain.slice(0, chain.indexOf(folderId)).reverse();
  const slot = h("div", null, skeleton({ rows: 2 }));
  const section = group({ title: tr("config.mcp.title"), description: tr("config.mcp.text"), content: slot });

  const rowFor = (server, grants) => {
    const mine = (grants.grants || []).find((grant) => grant.space === folderId);
    const above = ancestors.map((id) => (grants.grants || []).find((grant) => grant.space === id)).find(Boolean);
    const effective = grants.effective?.[folderId] || [];
    const on = effective.length > 0;
    const notes = [];
    if (!on) notes.push(tr("config.mcp.tools.none"));
    else notes.push(tr("config.mcp.tools", { n: effective.length }));
    if (above && !mine) notes.push(tr("config.mcp.inherited", { from: labelOf(above.space) }));
    if (mine && above) notes.push(tr("config.mcp.narrowed"));
    if (!server.enabled) notes.push(tr("config.mcp.disabled"));
    else if (server.status === "error") notes.push(tr("config.mcp.status.down"));
    const toggle = toggleSwitch({
      label: tr("config.mcp.switch", { name: server.name }),
      checked: on,
      onChange: async (next) => {
        toggle.disabled = true;
        try {
          if (next) {
            if (mine && above) await ctx.api.del(`mcp-servers/${enc(server.id)}/grants/${enc(folderId)}`);
            else await ctx.api.put(`mcp-servers/${enc(server.id)}/grants/${enc(folderId)}`, { tools: null });
          } else if (above) {
            await ctx.api.put(`mcp-servers/${enc(server.id)}/grants/${enc(folderId)}`, { tools: [] });
          } else {
            await ctx.api.del(`mcp-servers/${enc(server.id)}/grants/${enc(folderId)}`);
          }
        } catch (error) {
          ctx.toast({ message: `${tr("config.mcp.failed")} ${error?.message || ""}`.trim() });
        }
        await refreshRow(server);
      },
    });
    const li = row({ icon: "plug", title: server.name, subtitle: notes.join(" · "), suffix: toggle });
    li.dataset.server = server.id;
    return li;
  };

  const rows = new Map();
  async function refreshRow(server) {
    const old = rows.get(server.id);
    try {
      const grants = await ctx.api.get(`mcp-servers/${enc(server.id)}/grants`, { signal: ctx.signal });
      const next = rowFor(server, grants);
      old?.replaceWith(next);
      rows.set(server.id, next);
      next.querySelector(".switch")?.focus();
    } catch {
      /* keep the row as it was */
    }
  }

  (async () => {
    let servers;
    try {
      servers = (await ctx.api.get("mcp-servers", { signal: ctx.signal })).servers || [];
    } catch (error) {
      if (error?.name === "AbortError") return;
      slot.replaceChildren(banner({ kind: "info", inline: true, text: error?.status === 404 ? tr("config.mcp.unavailable") : whyFailed(error, tr("config.error.text"), tr("err.failed")) }));
      return;
    }
    const entries = await Promise.all(servers.map(async (server) => {
      try {
        return [server, await ctx.api.get(`mcp-servers/${enc(server.id)}/grants`, { signal: ctx.signal })];
      } catch {
        return [server, { grants: [], effective: {} }];
      }
    }));
    if (ctx.signal.aborted) return;
    const items = entries.map(([server, grants]) => {
      const li = rowFor(server, grants);
      rows.set(server.id, li);
      return li;
    });
    if (!items.length) items.push(row({ icon: "plug", title: tr("config.mcp.empty") }));
    items.push(row({ icon: "plus", title: tr("config.mcp.add"), subtitle: tr("config.mcp.add.text"), onActivate: () => ctx.router.go("#/connections?add=source") }));
    slot.replaceChildren(boxedList(items, { label: tr("config.mcp.title") }));
  })();
  return section;
}
