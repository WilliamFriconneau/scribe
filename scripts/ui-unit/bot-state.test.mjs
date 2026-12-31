// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { BOT_SHAPES, durationParts, botStateText, botStateAria, botStateOf, childStateText } from "../../crates/server/assets/bots/ui/js/frame/bot-state.js";

function table(name) {
  const text = readFileSync(new URL(`../../crates/server/assets/bots/ui/locales/${name}.js`, import.meta.url), "utf8");
  const entries = {};
  for (const match of text.matchAll(/"([a-z0-9_.]+)":\s*"((?:[^"\\]|\\.)*)"/g)) entries[match[1]] = match[2];
  return entries;
}
const fr = table("fr");
const en = table("en");
const makeT = (table) => (key, values = {}) => {
  assert.ok(key in table, `missing string ${key}`);
  return table[key].replace(/\{(\w+)\}/g, (_, name) => String(values[name]));
};

test("bot state shapes and elapsed time are words and shape, not colour alone", () => {
  assert.deepEqual(BOT_SHAPES, { working: "busy", waiting: "warn", error: "danger", idle: "" });
  assert.equal(botStateOf({ botState: "odd" }), "idle");
  assert.equal(botStateOf(null), "idle");
  assert.deepEqual(durationParts(-3), { unit: "s", n: 0 });
  assert.deepEqual(durationParts(12), { unit: "s", n: 12 });
  assert.deepEqual(durationParts(89), { unit: "s", n: 89 });
  assert.deepEqual(durationParts(540), { unit: "m", n: 9 });
  assert.deepEqual(durationParts(720), { unit: "m", n: 12 });
  assert.deepEqual(durationParts(5400), { unit: "h", n: 2 });
  assert.deepEqual(durationParts(172800), { unit: "d", n: 2 });
  const t = makeT(en);
  const now = 1735000000;
  const working = botStateText({ botState: "working", stateSince: now - 12 * 60, taskTitle: "Plan the spring sowing" }, t, "en", now);
  assert.equal(working.label, "Working for 12 min");
  assert.equal(working.detail, "Plan the spring sowing");
  assert.equal(working.shape, "busy");
  assert.equal(botStateAria({ botState: "working", stateSince: now - 720, taskTitle: "Plan" }, t, "en", now), "Working for 12 min · Plan");
});

test("waiting says what it waits for: person, another bot or a build, with its detail", () => {
  const t = makeT(fr);
  const now = 1735000000;
  assert.equal(botStateText({ botState: "waiting", waitingFor: "person", waitingDetail: "Quelle couleur ?" }, t, "fr", now).label, "En attente d’une personne");
  assert.equal(botStateText({ botState: "waiting", waitingFor: "bot", waitingDetail: "Le Jardin" }, t, "fr", now).label, "En attente d’un autre bot");
  assert.deepEqual(botStateText({ botState: "waiting", waitingFor: "build", waitingDetail: "Compiler la version" }, t, "fr", now), { state: "waiting", shape: "warn", label: "En attente d’une compilation", detail: "Compiler la version" });
  assert.equal(botStateText({ botState: "waiting", waitingFor: "weird" }, t, "fr", now).label, "En attente d’une personne", "an unknown reason falls back to the person");
});

test("idle tells the time of the last activity, error says stopped, and French and English match", () => {
  const tEn = makeT(en);
  const tFr = makeT(fr);
  const now = 1735000000;
  const idle = botStateText({ botState: "idle", lastActivityAt: now - 3600 }, tEn, "en", now);
  assert.equal(idle.label, "Idle");
  assert.match(idle.detail, /^Last activity /);
  assert.equal(botStateText({ botState: "idle" }, tEn, "en", now).detail, "No activity yet");
  assert.equal(botStateText({ botState: "error" }, tEn, "en", now).label, "Stopped on an error");
  assert.equal(botStateText({ botState: "error" }, tFr, "fr", now).label, "Arrêté sur une erreur");
  for (const key of ["tree.working", "tree.waiting.person", "tree.waiting.bot", "tree.waiting.build", "tree.idle.last", "tree.idle.never", "tree.child.working", "tree.child.waiting", "tree.child.error", "tree.dur.s", "tree.dur.m", "tree.dur.h", "tree.dur.d", "tree.state.idle", "tree.state.error"]) {
    assert.ok(key in fr && key in en, key);
    assert.deepEqual([...fr[key].matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort(), [...en[key].matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort(), key);
  }
});

test("a parent summary names the strongest child state with its shape", () => {
  const tEn = makeT(en);
  const tFr = makeT(fr);
  assert.equal(childStateText({}, tEn), null);
  assert.deepEqual(childStateText({ childState: "error" }, tEn), { state: "error", shape: "danger", label: "Subfolder stopped on an error" });
  assert.deepEqual(childStateText({ childState: "waiting" }, tFr), { state: "waiting", shape: "warn", label: "Sous-dossier en attente" });
  assert.deepEqual(childStateText({ childState: "working" }, tEn), { state: "working", shape: "busy", label: "Subfolder working" });
  assert.equal(childStateText({ childActive: true }, tEn).state, "working");
});
