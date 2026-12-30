// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, statSync } from "node:fs";
import { join } from "node:path";

const MODULES = new URL("../../crates/server/assets/bots/ui/js/modules/", import.meta.url).pathname;
const tables = [];
for (const name of readdirSync(MODULES)) {
  if (statSync(join(MODULES, name)).isDirectory() && readdirSync(join(MODULES, name)).includes("strings.js")) {
    const loaded = await import(join(MODULES, name, "strings.js"));
    tables.push([name, loaded.default ?? loaded.strings ?? loaded.sharedStrings]);
  }
}

test("every module string table has the same keys in both languages", () => {
  assert.ok(tables.length >= 5);
  for (const [name, table] of tables) assert.deepEqual(Object.keys(table.fr).sort(), Object.keys(table.en).sort(), name);
});

test("placeholders match between languages in the module tables", () => {
  const names = (text) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join();
  for (const [name, table] of tables) for (const key of Object.keys(table.fr)) assert.equal(names(table.fr[key]), names(table.en[key]), `${name}: ${key}`);
});

test("module keys are prefixed and never collide across modules", () => {
  const seen = new Map();
  for (const [name, table] of tables) {
    for (const key of Object.keys(table.fr)) {
      assert.ok(!seen.has(key), `${key} is defined in ${seen.get(key)} and ${name}`);
      seen.set(key, name);
    }
  }
});

test("no module string names a server variable", () => {
  for (const [name, table] of tables) for (const lang of ["fr", "en"]) for (const [key, text] of Object.entries(table[lang])) assert.doesNotMatch(text, /\b(ARCULA|SCRIBE)_[A-Z_]+/, `${name} ${lang} ${key}`);
});
