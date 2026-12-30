// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { buildModel, resolveBinding, previewAssignment, layout, search, defaultCollapsed, setOwn, visibleIds, descendants, isBound } from "../../crates/server/assets/bots/ui/js/modules/tree/model.js";
import { makeFixture } from "../../crates/server/assets/bots/ui/js/modules/tree/fixture.js";
import treeStrings from "../../crates/server/assets/bots/ui/js/modules/tree/strings.js";
import veilleurStrings from "../../crates/server/assets/bots/ui/js/modules/veilleur/strings.js";
import { resolveMode, defaultMode, resolveRoles, layout as lay2, edgePath, SIZE, WORKER_PREFIX } from "../../crates/server/assets/bots/ui/js/modules/tree/model.js";
import { groupByCreator, workerInfo, durationParts } from "../../crates/server/assets/bots/ui/js/modules/tree/workers.js";
import { usageLevel, poolInfo, currentShares, shareChanges, makeBudgets } from "../../crates/server/assets/bots/ui/js/modules/tree/budgets.js";
import { usageOf, ageParts, goalStatus } from "../../crates/server/assets/bots/ui/js/modules/veilleur/autonomy.js";

const UI = new URL("../../crates/server/assets/bots/ui/js/modules/", import.meta.url);
const nodes = [
  { id: "root", label: "Root", children: [
    { id: "house", label: "House", children: [{ id: "garden", label: "Jardin", children: [] }, { id: "kitchen", label: "Kitchen", children: [{ id: "oven", label: "Oven", children: [] }] }] },
    { id: "work", label: "Work", children: [] },
  ] },
  { id: "other", label: "Other", children: [] },
];
const overview = { root: { own: { provider: "pi-go", model: "m1" }, laws: 2, tickets_open: 1 }, house: { own: { provider: "claude-main" } }, kitchen: { own: { provider: "demo" } }, oven: { own: { provider: "pi-local", model: "q" } } };

test("the binding is the own one, else the nearest bound ancestor, else none (as the server)", () => {
  const model = buildModel(nodes, overview);
  assert.equal(resolveBinding(model, "house").explicit, true);
  const garden = resolveBinding(model, "garden");
  assert.deepEqual([garden.provider, garden.from, garden.explicit], ["claude-main", "house", false]);
  assert.equal(resolveBinding(model, "work").from, "root");
  assert.equal(resolveBinding(model, "kitchen").from, "house", "the demo value does not hide an ancestor");
  assert.equal(resolveBinding(model, "other"), null);
  assert.equal(isBound({ provider: "demo" }), false);
  assert.equal(isBound({ provider: "" }), false);
});

test("the preview lists who follows and who keeps its own choice", () => {
  const model = buildModel(nodes, overview);
  const onRoot = previewAssignment(model, "root");
  assert.deepEqual(onRoot.inherit, ["work"]);
  assert.deepEqual(onRoot.keep.sort(), ["house"]);
  assert.equal(onRoot.shadowed, 1 + descendants(model, "house").length, "house and everything below it");
  const onHouse = previewAssignment(model, "house");
  assert.deepEqual(onHouse.inherit.sort(), ["garden", "kitchen"]);
  assert.deepEqual(onHouse.keep, ["oven"]);
  setOwn(model, "garden", { provider: "pi-go" });
  assert.deepEqual(previewAssignment(model, "house").keep.sort(), ["garden", "oven"]);
  setOwn(model, "garden", null);
  assert.equal(resolveBinding(model, "garden").from, "house");
});

test("layout: one row per visible leaf, parents centred, folding hides the children", () => {
  const model = buildModel(nodes, overview);
  const open = layout(model);
  assert.deepEqual(open.order, ["root", "house", "garden", "kitchen", "oven", "work", "other"]);
  const rows = new Set([...open.nodes.values()].map((n) => n.y));
  assert.equal(rows.size >= 4, true);
  const folded = layout(model, { collapsed: new Set(["house"]) });
  assert.deepEqual(folded.order, ["root", "house", "work", "other"]);
  assert.equal(folded.nodes.has("garden"), false);
  const focused = layout(model, { focus: "kitchen" });
  assert.deepEqual(focused.order, ["kitchen", "oven"]);
  assert.deepEqual(defaultCollapsed(model).has("house"), true);
  assert.equal(defaultCollapsed(model).has("root"), false);
});

test("stacked layout (narrow screens): a row per node, children below their parent and indented", () => {
  const model = buildModel(nodes, overview);
  const size = { ...SIZE, w: 320, h: 100, rowH: 112, indent: 16 };
  const lay = layout(model, { size });
  assert.deepEqual(lay.order.map((id) => lay.nodes.get(id).y), lay.order.map((_, row) => row * 112), "one row each, in reading order");
  assert.deepEqual(lay.order.map((id) => lay.nodes.get(id).x), [0, 16, 32, 32, 48, 16, 0]);
  assert.equal(lay.w, 48 + 320, "as wide as the deepest card, not one column per level");
  const edge = edgePath(lay.nodes.get("root"), lay.nodes.get("house"), size);
  assert.deepEqual([edge.x1, edge.y1, edge.x2, edge.y2], [8, 100, 16, 162], "from under the parent to the side of the child");
});

test("search ignores accents and case, and keeps tree order", () => {
  const model = buildModel(nodes, overview);
  assert.deepEqual(search(model, "JARDIN"), ["garden"]);
  assert.deepEqual(search(model, "jardín"), ["garden"]);
  assert.deepEqual(search(model, "o"), ["root", "house", "oven", "work", "other"]);
  assert.deepEqual(search(model, "  "), []);
});

test("virtualisation: only the nodes near the window are selected", () => {
  const { tree, overview: over } = makeFixture(400);
  const model = buildModel(tree, over);
  assert.equal(model.byId.size, 400);
  const lay = layout(model, { collapsed: new Set() });
  const all = visibleIds(lay, { x: -1e6, y: -1e6, w: 2e6, h: 2e6 });
  assert.equal(all.length, 400);
  const some = visibleIds(lay, { x: 0, y: 0, w: 1200, h: 700 });
  assert.ok(some.length > 0 && some.length < 60, `window holds ${some.length}`);
});

test("the fixture has six levels and long names", () => {
  const { tree } = makeFixture(55);
  const model = buildModel(tree, {});
  assert.equal(model.byId.size, 55);
  assert.ok(Math.max(...[...model.byId.values()].map((f) => f.depth)) >= 3);
  assert.ok([...model.byId.values()].some((f) => f.label.length > 200));
});

test("both languages of the new screens have the same keys and placeholders", () => {
  for (const strings of [treeStrings, veilleurStrings]) {
    assert.deepEqual(Object.keys(strings.fr).sort(), Object.keys(strings.en).sort());
    const names = (text) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join();
    for (const key of Object.keys(strings.fr)) assert.equal(names(strings.fr[key]), names(strings.en[key]), key);
  }
});

test("every literal L(\"key\") of the new screens exists in their tables or the frame", () => {
  const files = ["page-tree.js", "page-veilleur.js", "tree/diagram.js", "tree/outline.js", "tree/assign.js", "tree/workers.js", "tree/budgets.js", "veilleur/thread.js"];
  const known = new Set([...Object.keys(treeStrings.fr), ...Object.keys(veilleurStrings.fr)].map((k) => k.replace(/\.(one|other)$/, "")));
  const frameText = readFileSync(new URL("../../locales/fr.js", UI), "utf8");
  const unknown = [];
  for (const file of files) {
    for (const match of readFileSync(new URL(file, UI), "utf8").matchAll(/\bL\(\s*"([a-z][\w.]*)"/g)) {
      const key = match[1];
      if (!known.has(key) && !frameText.includes(`"${key}"`)) unknown.push(`${file}: ${key}`);
    }
  }
  assert.deepEqual(unknown, []);
});

test("autonomy helpers: usage fields, ages, goal status", () => {
  assert.deepEqual(usageOf({ cost: 1.5, tokens_in: 3, tokens_out: 4, complete: false }), { cost: 1.5, tokens: 7, complete: false });
  assert.deepEqual(usageOf(undefined), { cost: null, tokens: null, complete: true });
  assert.deepEqual(ageParts(12), { unit: "s", n: 12 });
  assert.deepEqual(ageParts(300), { unit: "m", n: 5 });
  assert.deepEqual(ageParts(7200), { unit: "h", n: 2 });
  assert.equal(goalStatus({ status: "active", progress: { needs_you: 1 } }).key, "waiting");
  assert.equal(goalStatus({ status: "done" }).dot, "ok");
});

test("mode: explicit is solid, the default comes from the position and is not inherited", () => {
  const model = buildModel(nodes, { house: { mode: "exec" }, root: { mode: null } });
  assert.deepEqual(resolveMode(model, "house"), { mode: "exec", explicit: true });
  assert.deepEqual(resolveMode(model, "root"), { mode: "plan", explicit: false }, "a root plans");
  assert.deepEqual(resolveMode(model, "kitchen"), { mode: "plan", explicit: false }, "a folder with sub-folders plans");
  assert.deepEqual(resolveMode(model, "garden"), { mode: "hybrid", explicit: false }, "a leaf is hybrid, whatever its parent says");
  assert.equal(defaultMode(model, "other"), "plan", "a root without children still plans");
  assert.equal(model.modeSupported, true);
  assert.equal(buildModel(nodes, overview).modeSupported, false);
});

test("roles: given to a branch they reach every folder below, unless it has roles of its own", () => {
  const model = buildModel(nodes, { house: { roles: ["developer"] }, kitchen: { roles: ["writer", "reviewer"] } });
  assert.equal(model.rolesSupported, true);
  assert.deepEqual(resolveRoles(model, "house"), { roles: ["developer"], from: "house", explicit: true });
  assert.deepEqual(resolveRoles(model, "garden"), { roles: ["developer"], from: "house", explicit: false });
  assert.deepEqual(resolveRoles(model, "oven"), { roles: ["writer", "reviewer"], from: "kitchen", explicit: false });
  assert.equal(resolveRoles(model, "work"), null);
});

test("disposable bots are dotted leaves under their creator while they live", () => {
  const model = buildModel(nodes, overview);
  const workers = groupByCreator([
    { id: "a", creator: "kitchen", state: "running" },
    { id: "b", creator: "kitchen", state: "disposed" },
    { id: "c", creator: "work", state: "created" },
  ]);
  const withWorkers = lay2(model, { workers });
  assert.deepEqual(withWorkers.order, ["root", "house", "garden", "kitchen", "oven", `${WORKER_PREFIX}a`, "work", `${WORKER_PREFIX}c`, "other"]);
  assert.ok(withWorkers.edges.some(([from, to]) => from === "kitchen" && to === "w:a"));
  assert.equal(lay2(model, { workers, collapsed: new Set(["kitchen"]) }).order.includes("w:a"), false, "folding hides them");
  const info = workerInfo({ id: "a", creator: "kitchen", task: "t", state: "running", created_at: 100, spent: { amount: 0.5, complete: false }, budget: { amount: 2 }, remaining_seconds: 600 }, 400, 100);
  assert.deepEqual([info.age, info.remaining, info.spentComplete, info.budget], [300, 300, false, 2]);
  assert.deepEqual(durationParts(3600 * 3), { unit: "h", n: 3 });
});

test("budgets: levels, pools, shares and the preview of a move", () => {
  assert.deepEqual(["low", "mid", "high", "over", "none"], [usageLevel(10), usageLevel(50), usageLevel(80), usageLevel(101), usageLevel(null)]);
  const info = poolInfo({ allocated: { day: 2, week: 10 }, spent: { day: { amount: 1.5, complete: false }, week: { amount: 3, complete: true } }, pace: "slow" });
  assert.deepEqual([info.day.percent, info.day.level, info.day.complete, info.week.percent, info.pace], [75, "mid", false, 30, "slow"]);
  assert.equal(poolInfo(undefined), null);
  const model = buildModel(nodes, overview);
  const budgets = makeBudgets(model, 12, 70);
  const shares = currentShares(budgets, ["house", "work"]);
  assert.equal(shares.house + shares.work, 100);
  assert.deepEqual(shareChanges({ a: 50, b: 50 }, { a: 70, b: 30 }), [{ id: "a", delta: 20 }, { id: "b", delta: -20 }]);
});
