// SPDX-License-Identifier: AGPL-3.0-only
// Synthetic organisation for development, tests and screenshots: `#/tree?fixture=55` (or 400).
// Invented names only. Includes hostile cases: very long names, six levels, many siblings.

import { buildModel, setOwn, setMode, setRoles, isBound } from "./model.js";
import { makeBudgets, applyShares } from "./budgets.js";

function rng(seed) {
  let x = seed >>> 0 || 1;
  return () => {
    x ^= x << 13; x >>>= 0;
    x ^= x >>> 17;
    x ^= x << 5; x >>>= 0;
    return x / 4294967296;
  };
}

const WORDS = ["Garden", "Kitchen", "Budget", "Travel", "Library", "Workshop", "Studio", "Archive", "Planning", "Research", "Journal", "Garage", "Network", "Reading", "Cooking", "Repairs", "Courses", "Cellar", "Orchard", "Roadmap"];

export const FIXTURE_PROVIDERS = [
  { id: "claude-main", kind: "claude", label: "Claude Code", default_model: "claude-opus", enabled: true },
  { id: "claude-light", kind: "claude", label: "Claude Code (second account)", default_model: "claude-sonnet", enabled: true },
  { id: "pi-go", kind: "pi", label: "Pi with a coding plan", default_model: "glm-5", enabled: true },
  { id: "pi-local", kind: "pi", label: "Pi on a local model", default_model: "qwen3-coder", enabled: true },
];
export const FIXTURE_ROLES = [
  { id: "developer", label: "Developer" },
  { id: "writer", label: "Writer" },
  { id: "reviewer", label: "Reviewer" },
];
export const FIXTURE_KINDS = [
  { kind: "claude", efforts: ["low", "medium", "high", "xhigh", "max"] },
  { kind: "pi", efforts: ["off", "minimal", "low", "medium", "high", "xhigh", "max"] },
];

/** `count` folders over up to six levels, as `GET tree` nodes plus an `overview` map. */
export function makeFixture(count = 55, seed = 7) {
  const rand = rng(seed);
  const flat = [];
  const roots = [];
  const make = (parent, depth) => {
    const id = `f${flat.length}`;
    const long = flat.length === 5 || flat.length === 23;
    const base = WORDS[Math.floor(rand() * WORDS.length)];
    const node = { id, label: long ? `${base} ${"with a deliberately long name to test the ellipsis and the wrapping ".repeat(5)}`.slice(0, 300) : `${base} ${flat.length}`, has_bot: true, tickets_open: 0, children: [], depth };
    flat.push(node);
    (parent ? parent.children : roots).push(node);
    return node;
  };
  for (let i = 0; i < 3; i += 1) make(null, 0);
  while (flat.length < count) {
    const candidates = flat.filter((n) => n.depth < 5 && n.children.length < (n.depth === 0 ? 40 : 7));
    const parent = candidates[Math.floor(rand() * candidates.length)];
    make(parent, parent.depth + 1);
  }
  const overview = {};
  for (const n of flat) overview[n.id] = { own: null, laws: Math.floor(rand() * 9), tickets_open: Math.floor(rand() * 12) };
  for (const n of flat) {
    overview[n.id].mode = null;
    overview[n.id].roles = [];
  }
  overview[roots[0].id].mode = "exec";
  overview[roots[1].id].mode = "hybrid";
  if (roots[0].children[1]) overview[roots[0].children[1].id].mode = "plan";
  overview[roots[0].id].roles = ["developer"];
  if (roots[1].children[0]) overview[roots[1].children[0].id].roles = ["writer", "reviewer"];
  overview[roots[0].id].own = { provider: "claude-main", model: "claude-opus", effort: "high" };
  overview[roots[1].id].own = { provider: "pi-go", model: "glm-5", effort: "medium" };
  if (roots[0].children[0]) overview[roots[0].children[0].id].own = { provider: "pi-local", model: "qwen3-coder", effort: null };
  const total = (n) => (n.tickets_open = overview[n.id].tickets_open + n.children.reduce((sum, k) => sum + total(k), 0));
  roots.forEach(total);
  return { tree: roots, overview };
}

/** Disposable bots of the fixture: two under the first root, one under a deeper folder, one disposed. */
function makeWorkers(tree) {
  const now = Math.floor(Date.now() / 1000);
  const first = tree[0];
  const deep = first.children[0]?.children[0] || first.children[0] || first;
  return [
    { id: "a1", creator: first.id, task: "Compare three quotes for the roof repair and report the cheapest", state: "running", created_at: now - 420, spent: { amount: 0.42, complete: true }, budget: { amount: 1 }, remaining_seconds: 780 },
    { id: "a2", creator: first.id, task: "Check the warranty documents", state: "created", created_at: now - 20, spent: { amount: 0, complete: true }, budget: { amount: 0.5 }, remaining_seconds: 1500 },
    { id: "a3", creator: deep.id, task: `Summarise the notes of the last month ${"and keep going ".repeat(25)}`.slice(0, 300), state: "reported", created_at: now - 1500, spent: { amount: 0.31, complete: false }, budget: null, remaining_seconds: null },
    { id: "a4", creator: first.id, task: "Old finished job", state: "disposed", created_at: now - 7200, spent: { amount: 0.1, complete: true }, budget: { amount: 1 }, remaining_seconds: null },
  ];
}

/** A source with the same interface as the live one, over local data. */
export function fixtureSource(count) {
  const data = makeFixture(count);
  let model = null;
  let list = null;
  let budgets = null;
  const workers = () => list;
  return {
    kind: "fixture",
    async workers() {
      return structuredClone(list);
    },
    async budgets() {
      return structuredClone(budgets);
    },
    async allocate(parent, shares) {
      applyShares(budgets, model, parent, shares);
    },
    async setPace(id, pace) {
      if (budgets.pools[id]) budgets.pools[id].pace = pace;
    },
    async stopWorker(id) {
      const worker = list.find((w) => w.id === id);
      if (worker) worker.state = "disposed";
    },
    async load() {
      model = buildModel(data.tree, data.overview);
      list = makeWorkers(data.tree);
      budgets = makeBudgets(model);
      const states = new Map();
      const costs = new Map();
      const names = ["idle", "idle", "idle", "idle", "running", "waiting", "stuck", "paused"];
      let at = 0;
      for (const id of model.byId.keys()) {
        states.set(id, names[(at * 7) % names.length]);
        costs.set(id, ((at * 37) % 160) / 100);
        at += 1;
      }
      return { model, providers: FIXTURE_PROVIDERS, kinds: FIXTURE_KINDS, rolesLibrary: FIXTURE_ROLES, states, costs, dispatcher: data.tree[0].id, autonomyLive: false, workers: workers(), budgets: structuredClone(budgets) };
    },
    async bind(id, own) {
      setOwn(model, id, own);
      setMode(model, id, own.mode);
      setRoles(model, id, own.roles);
    },
    async clear(id) {
      setOwn(model, id, null);
    },
  };
}

export { isBound };
