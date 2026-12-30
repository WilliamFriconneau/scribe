// SPDX-License-Identifier: AGPL-3.0-only
// The nodes of the connections map: what the server's `connections` route returns (keys, assistants,
// storages, model providers, MCP servers), plus the harnesses and accounts of the harness manager,
// plus a "browser" node that is a fixture until the browser source exists (#294).

import { describeProviders, providerHealth } from "../harness/data.js";

export const KIND_ICON = { key: "key", assistant: "bot", storage: "database", markdown: "file", provider: "cloud", mcp: "plug", harness: "terminal", account: "user", setup: "sliders", browser: "globe" };
export const STATUS_DOT = { connected: "ok", idle: "neutral", error: "danger", expired: "neutral", revoked: "neutral", disabled: "neutral", soon: "info" };

/** Expired or revoked accesses: kept out of the way, never shown as a failure. */
export const isStale = (node) => node.status === "expired" || node.status === "revoked";

const CONNECTED = { key: "used", assistant: "used", storage: "available", markdown: "synced", provider: "passed", mcp: "passed", harness: "installed", account: "credentials", setup: "setup" };
const IDLE = { key: "unused", assistant: "unused", markdown: "unsynced", provider: "unchecked", mcp: "unchecked", harness: "installing" };

/** The key of the status word of a node. The same status means different things by kind, and no
 *  word claims more than what was checked. */
export function statusKey({ kind, status, provider }) {
  // Some providers have no credential file to look for: then nothing says their credentials are there.
  if (kind === "account" && status === "connected" && provider?.credentials_present !== true) return "conn.state.setup";
  if (status === "connected" && CONNECTED[kind]) return `conn.state.${CONNECTED[kind]}`;
  if (status === "idle" && IDLE[kind]) return `conn.state.${IDLE[kind]}`;
  if (status === "error") {
    if (kind === "provider" || kind === "mcp") return "conn.state.failed";
    if (kind === "harness" || provider?.executable_present === false) return "conn.state.noprogram";
    if (provider?.credentials_present === false) return kind === "account" ? "conn.state.nocredentials" : "conn.state.credsmissing";
  }
  return `conn.status.${status}`;
}

/** Nodes of the map, normalised: `{ id, side, kind, label, status, scope, last_use, expires, created, facts, revocable, mcp_id, origin }`. */
export function buildNodes({ connections, overview }) {
  // The server reports an expired key as an error; it is a key that needs renewing, not a failing connection.
  const nodes = (connections?.nodes || []).map((node) => ({ ...node, status: node.status === "error" && node.expired ? "expired" : node.status, origin: "server" }));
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
        // A ready-to-use setup with no saved account is not an account: Settings lists it apart.
        id: `account-${row.id}`, side: "sources", kind: row.account ? "account" : "setup", label: row.account?.label || row.label,
        status: providerHealth(row),
        scope: null, last_use: null, created: row.account?.created_at ?? null, expires: null,
        facts: [{ name: "program", value: row.harness?.name || row.kind }, { name: "model", value: row.default_model || "" }].filter((f) => f.value), origin: "provider", provider: row,
      });
    }
  }
  // Working accesses first, old ones last (the sort is stable: the server's order is kept inside each group).
  nodes.sort((a, b) => Number(isStale(a)) - Number(isStale(b)));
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
