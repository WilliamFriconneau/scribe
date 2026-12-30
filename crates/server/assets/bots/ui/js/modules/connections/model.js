// SPDX-License-Identifier: AGPL-3.0-only
// The nodes of the connections map: what the server's `connections` route returns (keys, assistants,
// storages, model providers, MCP servers), plus the harnesses and accounts of the harness manager,
// plus a "browser" node that is a fixture until the browser source exists (#294).

import { describeProviders } from "../harness/data.js";

export const KIND_ICON = { key: "key", assistant: "bot", storage: "database", markdown: "file", provider: "cloud", mcp: "plug", harness: "terminal", account: "user", browser: "globe" };
export const STATUS_DOT = { connected: "ok", idle: "neutral", error: "danger", revoked: "danger", disabled: "neutral", soon: "info" };

/** Nodes of the map, normalised: `{ id, side, kind, label, status, scope, last_use, expires, created, facts, revocable, mcp_id, origin }`. */
export function buildNodes({ connections, overview }) {
  const nodes = (connections?.nodes || []).map((node) => ({ ...node, origin: "server" }));
  const have = new Set(nodes.map((node) => node.kind));
  if (overview) {
    for (const harness of overview.harnesses || []) {
      if (!harness.current && !harness.running_job) continue;
      nodes.push({
        id: `harness-${harness.id}`, side: "sources", kind: "harness", label: harness.name,
        status: harness.current && harness.current_ready ? "connected" : harness.running_job ? "idle" : "error",
        scope: null, last_use: null, created: null, expires: null,
        facts: [{ name: "version", value: harness.current || "" }], origin: "harness", harness,
      });
    }
    for (const row of describeProviders(overview)) {
      nodes.push({
        id: `account-${row.id}`, side: "sources", kind: "account", label: row.account?.label || row.label,
        status: row.credentials_present && row.executable_present !== false ? "connected" : "error",
        scope: null, last_use: null, created: row.account?.created_at ?? null, expires: null,
        facts: [{ name: "harness", value: row.harness?.name || row.kind }, { name: "model", value: row.default_model || "" }].filter((f) => f.value), origin: "provider", provider: row,
      });
    }
  }
  if (!have.has("browser")) {
    nodes.push({ id: "browser-fixture", side: "sources", kind: "browser", label: "", status: "soon", scope: null, last_use: null, created: null, expires: null, facts: [], origin: "fixture" });
  }
  return nodes;
}

export const sideOf = (nodes, side) => nodes.filter((node) => node.side === side);

/** Epoch seconds to a display string, or the fallback. */
export function when(ctx, seconds, fallback) {
  if (!seconds) return fallback;
  return ctx.i18n.date(seconds * 1000, { dateStyle: "medium", timeStyle: "short" });
}
