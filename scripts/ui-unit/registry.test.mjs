// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { createRegistry, validate } from "../../crates/server/assets/bots/ui/js/core/registry.js";
import { createHost } from "../../crates/server/assets/bots/ui/js/core/host.js";
import { MODULES } from "../../crates/server/assets/bots/ui/js/modules/index.js";

const good = { id: "memory", kind: "tab", icon: "notes", titleKey: "tab.memory", mount() {} };

test("a valid module is accepted, an invalid one says why", () => {
  assert.equal(validate(good), good);
  assert.throws(() => validate({ ...good, id: "Memory" }), /id must be/);
  assert.throws(() => validate({ ...good, kind: "widget" }), /kind must be/);
  assert.throws(() => validate({ ...good, mount: undefined }), /mount/);
  assert.throws(() => validate({ ...good, id: "extra" }), /tab id must be/);
  assert.throws(() => validate({ ...good, titleKey: undefined }), /titleKey/);
  assert.throws(() => validate({ ...good, unmount: 1 }), /unmount/);
});

test("duplicates are refused and tabs come back in panel order", () => {
  const registry = createRegistry();
  for (const id of ["config", "memory", "laws"]) registry.register({ ...good, id });
  assert.throws(() => registry.register({ ...good, id: "laws" }), /already registered/);
  assert.deepEqual(registry.list("tab").map((def) => def.id), ["memory", "laws", "config"]);
});

test("the shipped modules register: chat, eight tabs, eight pages", () => {
  const registry = createRegistry();
  for (const def of MODULES) registry.register(def);
  assert.deepEqual(registry.list("tab").map((def) => def.id), ["status", "plan", "memory", "files", "todo", "laws", "truths", "config"]);
  assert.deepEqual(registry.list("page").map((def) => def.id).sort(), ["approvals", "connections", "files", "onboarding", "roles", "settings", "tree", "veilleur"]);
  assert.ok(registry.get("chat", "chat"));
});

const box = () => ({ log: [], replaceChildren() { this.log.push("clear"); } });

test("host: mount gets the context with a signal; showing another module unmounts the first", async () => {
  const events = [];
  const host = createHost();
  const container = box();
  const a = { ...good, id: "memory", mount: (_c, ctx) => { events.push("mount a"); ctx.signal.addEventListener("abort", () => events.push("abort a")); return () => events.push("cleanup a"); }, unmount: () => events.push("unmount a") };
  const b = { ...good, id: "files", mount: () => { events.push("mount b"); } };
  await host.show(a, container, () => ({ marker: 1 }));
  assert.equal(host.activeId, "memory");
  await host.show(b, container, () => ({}));
  assert.deepEqual(events, ["mount a", "abort a", "unmount a", "cleanup a", "mount b"]);
});

test("host: a slow mount that is overtaken is discarded and cleaned up", async () => {
  const events = [];
  const host = createHost();
  const container = box();
  let release;
  const slow = { ...good, id: "memory", mount: () => new Promise((resolve) => { release = () => resolve(() => events.push("cleanup slow")); }) };
  const fast = { ...good, id: "files", mount: () => events.push("mount fast") };
  const first = host.show(slow, container, () => ({}));
  await new Promise((r) => setTimeout(r, 5));
  const second = host.show(fast, container, () => ({}));
  release();
  await Promise.all([first, second]);
  assert.equal(host.activeId, "files");
  assert.ok(events.includes("mount fast"));
  assert.ok(events.includes("cleanup slow"));
});

test("host: a failing mount is reported, the host keeps working", async () => {
  const reported = [];
  const host = createHost({ onError: (_c, error) => reported.push(error.message) });
  const originalError = console.error;
  console.error = () => {};
  try {
    await host.show({ ...good, mount() { throw new Error("boom"); } }, box(), () => ({}));
    await host.show(good, box(), () => ({}));
  } finally {
    console.error = originalError;
  }
  assert.deepEqual(reported, ["boom"]);
  assert.equal(host.activeId, "memory");
});
