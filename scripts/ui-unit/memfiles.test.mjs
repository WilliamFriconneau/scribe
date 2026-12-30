// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fold, matchesAll, formatSize, uniqueName } from "../../crates/server/assets/bots/ui/js/core/text.js";
import { buildTree, squarify } from "../../crates/server/assets/bots/ui/js/modules/files/codemap.js";
import { toItems } from "../../crates/server/assets/bots/ui/js/modules/search/register.js";
import memory from "../../crates/server/assets/bots/ui/js/modules/memory/strings.js";
import files from "../../crates/server/assets/bots/ui/js/modules/files/strings.js";
import { sharedStrings } from "../../crates/server/assets/bots/ui/js/modules/shared/strings.js";

const MODULES = new URL("../../crates/server/assets/bots/ui/js/modules/", import.meta.url).pathname;

test("fold ignores case, accents and ligatures", () => {
  assert.equal(fold("Éléphant ÇA"), "elephant ca");
  assert.equal(fold("Cœur d’été"), "coeur d'ete");
  assert.ok(matchesAll("Liste des courses de l’été", "ETE courses"));
  assert.ok(!matchesAll("jardin", "jardin cuisine"));
});

test("sizes and unique names", () => {
  assert.equal(formatSize(999, "en"), "999 B");
  assert.equal(formatSize(1500, "fr"), "1,5 Ko");
  assert.equal(uniqueName("a.txt", new Set(["a.txt"])), "a (2).txt");
  assert.equal(uniqueName("a.txt", new Set(["a.txt", "a (2).txt"])), "a (3).txt");
  assert.equal(uniqueName("noext", new Set(["noext"])), "noext (2)");
  assert.equal(uniqueName("b.txt", new Set(["a.txt"])), "b.txt");
});

test("the code map tree sums lines and the layout fills the box", () => {
  const tree = buildTree([["src/a.rs", 10], ["src/b/c.rs", 30], ["README.md", 5]]);
  assert.equal(tree.lines, 45);
  assert.equal(tree.children.get("src").children.get("b").lines, 30);
  const rects = squarify([...tree.children.values()], { x: 0, y: 0, w: 100, h: 100 });
  const area = rects.reduce((sum, rect) => sum + rect.w * rect.h, 0);
  assert.ok(Math.abs(area - 10000) < 1, `area ${area}`);
});

test("search hits become palette items with a deep link", () => {
  const items = toItems({ notes: [{ id: "n1", space: "a b", title: "T", place: "A / B" }], files: [{ id: "f1", space: "x", name: "p.png", place: "X" }], tasks: [], laws: [{ space: "x", kind: "truth", title: "L", place: "X" }] });
  assert.equal(items[0].hash, "#/f/a%20b/memory/n1");
  assert.equal(items[1].hash, "#/f/x/files?file=f1");
  assert.equal(items[2].hash, "#/f/x/truths");
});

test("module string tables have the same keys and placeholders in both languages", () => {
  for (const [name, table] of Object.entries({ memory, files, shared: sharedStrings })) {
    assert.deepEqual(Object.keys(table.fr).sort(), Object.keys(table.en).sort(), name);
    const names = (text) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join();
    for (const key of Object.keys(table.fr)) assert.equal(names(table.fr[key]), names(table.en[key]), key);
  }
});

test("every literal tx(\"key\") of the memory and files screens has a string", () => {
  const known = new Set([...Object.keys(memory.fr), ...Object.keys(files.fr), ...Object.keys(sharedStrings.fr)].map((key) => key.replace(/\.(one|other)$/, "")));
  const used = new Set();
  (function walk(dir) {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) walk(path);
      else if (path.endsWith(".js")) for (const match of readFileSync(path, "utf8").matchAll(/\btx\(\s*["']([a-z][\w.]*)["']/g)) used.add(match[1]);
    }
  })(MODULES);
  assert.deepEqual([...used].filter((key) => !known.has(key)), []);
  assert.ok(used.size > 100);
});
