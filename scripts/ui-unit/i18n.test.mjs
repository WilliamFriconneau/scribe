// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { createI18n, pluralOf } from "../../crates/server/assets/bots/ui/js/core/i18n.js";
import fr from "../../crates/server/assets/bots/ui/locales/fr.js";
import en from "../../crates/server/assets/bots/ui/locales/en.js";

const UI = new URL("../../crates/server/assets/bots/ui/", import.meta.url).pathname;

test("both languages have exactly the same keys", () => {
  assert.deepEqual(Object.keys(fr).sort(), Object.keys(en).sort());
});

test("placeholders match between languages", () => {
  const names = (text) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join();
  for (const key of Object.keys(fr)) assert.equal(names(fr[key]), names(en[key]), key);
});

test("plural rules and substitution", () => {
  assert.equal(pluralOf("fr", 0), "one");
  assert.equal(pluralOf("fr", 2), "other");
  assert.equal(pluralOf("en", 0), "other");
  const i18n = createI18n({ tables: { fr, en } });
  assert.equal(i18n.t("tab.todo.badge", { n: 1 }), "1 tâche non terminée");
  assert.equal(i18n.t("tab.todo.badge", { n: 5 }), "5 tâches non terminées");
  i18n.setLang("en");
  assert.equal(i18n.t("tab.todo.badge", { n: 1 }), "1 unfinished task");
  assert.equal(i18n.t("chat.empty.text", { name: "Garden" }), 'The bot of "Garden" will answer your questions there.');
});

test("French is the default, a missing key falls back then reports", () => {
  const missing = [];
  const i18n = createI18n({ tables: { fr: { only: "seul" }, en: {} }, lang: "en", onMissing: (k) => missing.push(k) });
  assert.equal(i18n.t("only"), "seul");
  assert.equal(i18n.t("nope"), "nope");
  assert.deepEqual(missing, ["nope"]);
  assert.equal(createI18n({ tables: { fr, en } }).lang, "fr");
});

test("modules can add their own strings", () => {
  const i18n = createI18n({ tables: { fr, en } });
  i18n.add({ fr: { "memory.x": "x fr" }, en: { "memory.x": "x en" } });
  assert.equal(i18n.t("memory.x"), "x fr");
});

test("every literal t(\"key\") in the interface code exists in the French table", async () => {
  const files = [];
  (function walk(dir) {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) walk(path);
      else if (path.endsWith(".js") && !path.includes("/locales/")) files.push(path);
    }
  })(join(UI, "js"));
  const used = new Set();
  for (const file of files) {
    for (const match of readFileSync(file, "utf8").matchAll(/\b(?:t|tr)\(\s*["']([a-z][\w.]*)["']/g)) used.add(match[1]);
  }
  // Modules with several files keep their strings in `js/modules/<module>/strings.js`.
  const moduleKeys = [];
  for (const name of readdirSync(join(UI, "js/modules"))) {
    const path = join(UI, "js/modules", name, "strings.js");
    if (statSync(join(UI, "js/modules", name)).isDirectory() && readdirSync(join(UI, "js/modules", name)).includes("strings.js")) {
      const loaded = await import(path);
      moduleKeys.push(...Object.keys((loaded.default ?? loaded.strings ?? loaded.sharedStrings).fr));
    }
  }
  // The chat module adds its own table in `locales/chat.js`.
  const { STRINGS } = await import(join(UI, "locales/chat.js"));
  moduleKeys.push(...Object.keys(STRINGS.fr));
  const known = new Set([...Object.keys(fr), ...moduleKeys].map((key) => key.replace(/\.(one|other)$/, "")));
  const unknown = [...used].filter((key) => !known.has(key));
  assert.deepEqual(unknown, []);
  assert.ok(used.size > 40, "the scan found the keys");
});

test("tab and page placeholders have their strings", () => {
  for (const id of ["memory", "files", "todo", "laws", "truths", "config"]) {
    assert.ok(fr[`tab.${id}`] && fr[`tab.${id}.empty.title`] && fr[`tab.${id}.empty.text`], id);
  }
  for (const id of ["connections", "files", "settings"]) assert.ok(fr[`page.${id}.title`], id);
});
