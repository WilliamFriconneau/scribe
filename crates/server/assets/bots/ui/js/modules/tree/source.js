// SPDX-License-Identifier: AGPL-3.0-only
// The live source of the tree view: the folders, their bindings, the providers and, when the
// autonomy routes exist on the server, the state of each folder's bot.

import { buildModel } from "./model.js";

const missing = (error) => error?.status === 404 || error?.status === 501;

/** `GET autonomy/status` and `GET autonomy/folders`: state per folder, or null when not served. */
export async function loadStates(api, signal) {
  const states = new Map();
  let live = false;
  let dispatcher = null;
  try {
    const status = await api.get("autonomy/status", { signal });
    live = true;
    dispatcher = status.dispatcher?.space ?? null;
    const stuckAfter = status.stuck_after_seconds ?? 900;
    for (const run of status.running || []) states.set(run.space, (run.silent_seconds ?? 0) > stuckAfter ? "stuck" : "running");
  } catch (error) {
    if (error?.name === "AbortError") throw error;
    if (!missing(error)) console.warn("autonomy status", error);
    return { states, live, dispatcher };
  }
  try {
    const folders = await api.get("autonomy/folders", { signal });
    const list = Array.isArray(folders.folders) ? folders.folders : Object.entries(folders.folders || {}).map(([space, value]) => ({ space, ...value }));
    for (const item of list) if (item.enabled === false && !states.has(item.space)) states.set(item.space, "paused");
  } catch (error) {
    if (error?.name === "AbortError") throw error;
  }
  return { states, live, dispatcher };
}

/** `GET autonomy/workers`: the disposable bots, or an empty list when the route is not served. */
export async function loadWorkers(api, signal) {
  try {
    const answer = await api.get("autonomy/workers?include=disposed", { signal });
    return answer.workers || [];
  } catch (error) {
    if (error?.name === "AbortError") throw error;
    if (!missing(error)) console.warn("autonomy workers", error);
    return [];
  }
}

/** The Roles library (under the Assistants root): `GET roles`, or an empty list when not served. */
export async function loadRolesLibrary(api, signal) {
  try {
    const answer = await api.get("roles", { signal });
    return (answer.roles || []).map((r) => ({ id: r.id, label: r.label || r.id }));
  } catch (error) {
    if (error?.name === "AbortError") throw error;
    if (!missing(error)) console.warn("roles", error);
    return [];
  }
}

/** `GET autonomy/budgets`: the pools, or null when the route is not served. */
export async function loadBudgets(api, signal) {
  try {
    const answer = await api.get("autonomy/budgets", { signal });
    return { root: answer.root || null, pools: answer.pools || {} };
  } catch (error) {
    if (error?.name === "AbortError") throw error;
    if (!missing(error)) console.warn("autonomy budgets", error);
    return null;
  }
}

export function liveSource(api, signal) {
  let model = null;
  return {
    kind: "live",
    async load() {
      const [tree, overview, providers, autonomy, workers, budgets, rolesLibrary] = await Promise.all([
        api.tree({ signal }),
        api.get("overview", { signal }),
        api.providers({ signal }).catch((error) => {
          if (error?.name === "AbortError") throw error;
          return { providers: [], kinds: [], failed: true };
        }),
        loadStates(api, signal),
        loadWorkers(api, signal),
        loadBudgets(api, signal),
        loadRolesLibrary(api, signal),
      ]);
      model = buildModel(tree.tree || [], overview.spaces || {});
      return {
        model,
        providers: (providers.providers || []).filter((p) => p.enabled !== false),
        kinds: providers.kinds || [],
        providersFailed: Boolean(providers.failed),
        states: autonomy.states,
        costs: new Map(),
        dispatcher: autonomy.dispatcher || tree.general || null,
        autonomyLive: autonomy.live,
        workers,
        budgets,
        rolesLibrary,
      };
    },
    workers: () => loadWorkers(api, signal),
    budgets: () => loadBudgets(api, signal),
    async allocate(parent, shares) {
      await api.post("autonomy/budgets/allocate", { parent, shares }, { signal });
    },
    async setPace(id, pace) {
      await api.post(`autonomy/budgets/${encodeURIComponent(id)}/pace`, { pace }, { signal });
    },
    async stopWorker(id) {
      await api.post(`autonomy/workers/${encodeURIComponent(id)}/stop`, {}, { signal });
    },
    async bind(id, own) {
      await api.post(`spaces/${encodeURIComponent(id)}/binding`, { provider: own.provider, model: own.model || null, effort: own.effort || null, ...(own.mode !== undefined ? { mode: own.mode || null } : {}), ...(own.roles !== undefined ? { roles: own.roles } : {}) });
    },
    async clear(id) {
      await api.post(`spaces/${encodeURIComponent(id)}/binding/clear`, {});
    },
  };
}
