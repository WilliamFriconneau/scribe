// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { indexFolders, ancestorsOf, resolveField, stateOf, reachOf, descendantsOf } from "../../crates/server/assets/bots/ui/js/modules/harness/inherit.js";

const own = (provider, model, effort) => ({ provider, model, effort });
const tree = indexFolders([
  { id: "dev", parent: null, own: own("claude-main", "opus", null) },
  { id: "app", parent: "dev", own: own(null, null, "high") },
  { id: "lib", parent: "app", own: own(null, "sonnet", null) },
  { id: "home", parent: null, own: own(null, null, null) },
]);

test("each field comes from the nearest folder that sets it", () => {
  assert.deepEqual(resolveField(tree, "lib", "provider"), { value: "claude-main", from: "dev" });
  assert.deepEqual(resolveField(tree, "lib", "model"), { value: "sonnet", from: "lib" });
  assert.deepEqual(resolveField(tree, "lib", "effort"), { value: "high", from: "app" });
  assert.deepEqual(resolveField(tree, "home", "provider"), { value: null, from: null });
});

test("state tells own, inherited and unset apart", () => {
  assert.equal(stateOf(tree, "app", "effort").kind, "own");
  assert.equal(stateOf(tree, "app", "model").kind, "inherited");
  assert.equal(stateOf(tree, "home", "model").kind, "unset");
});

test("reach counts the folders that follow a value, not the ones that override it", () => {
  assert.equal(reachOf(tree, "dev", "model"), 1);
  assert.equal(reachOf(tree, "dev", "provider"), 2);
  assert.deepEqual(descendantsOf(tree, "dev").sort(), ["app", "lib"]);
});

test("a cycle in the data cannot hang the walk", () => {
  const loop = indexFolders([{ id: "a", parent: "b", own: {} }, { id: "b", parent: "a", own: {} }]);
  assert.deepEqual(ancestorsOf(loop, "a"), ["b"]);
  assert.equal(resolveField(loop, "a", "model").value, null);
  assert.deepEqual(descendantsOf(loop, "a"), ["b"]);
});

import { defaultMode } from "../../crates/server/assets/bots/ui/js/modules/config/mode.js";

test("the default mode follows the position in the tree", () => {
  assert.deepEqual(defaultMode({ parent: null, node: { children: [] } }), { mode: "plan", why: "root" });
  assert.deepEqual(defaultMode({ parent: "a", node: { children: [{ id: "x" }] } }), { mode: "plan", why: "parent" });
  assert.deepEqual(defaultMode({ parent: "a", node: { children: [] } }), { mode: "hybrid", why: "leaf" });
});
