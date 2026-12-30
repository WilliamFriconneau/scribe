// SPDX-License-Identifier: AGPL-3.0-only
// Unit tests of the hash router (pure functions and a fake window). Run: node --test scripts/ui-unit
import test from "node:test";
import assert from "node:assert/strict";
import { parseHash, buildHash, createRouter, TABS } from "../../crates/server/assets/bots/ui/js/core/router.js";

test("home and unknown fragments", () => {
  assert.equal(parseHash("").view, "home");
  assert.equal(parseHash("#/").view, "home");
  // the local sign-in token fragment must never be read as a route
  assert.equal(parseHash("#token=abc").view, "home");
  assert.equal(parseHash("#/nowhere/at/all").view, "notfound");
});

test("folder routes", () => {
  assert.deepEqual(parseHash("#/f/garden"), { view: "folder", folder: "garden", tab: "chat", rest: [], query: {} });
  for (const tab of TABS) assert.equal(parseHash(`#/f/garden/${tab}`).tab, tab);
  const deep = parseHash("#/f/a%20b/todo/12/edit?x=1&y=2");
  assert.equal(deep.folder, "a b");
  assert.equal(deep.tab, "todo");
  assert.deepEqual(deep.rest, ["12", "edit"]);
  assert.deepEqual(deep.query, { x: "1", y: "2" });
  // an unknown tab falls back to the chat and keeps the segment for the chat module
  const odd = parseHash("#/f/garden/message-9");
  assert.equal(odd.tab, "chat");
  assert.deepEqual(odd.rest, ["message-9"]);
});

test("page routes", () => {
  for (const page of ["connections", "files", "settings", "approvals"]) assert.equal(parseHash(`#/${page}`).page, page);
  assert.deepEqual(parseHash("#/settings/accounts/3").rest, ["accounts", "3"]);
});

test("build and parse round trip", () => {
  const routes = [
    { view: "home" },
    { view: "folder", folder: "garden", tab: "chat" },
    { view: "folder", folder: "a/b c", tab: "laws", rest: ["x y"], query: { q: "1" } },
    { view: "page", page: "settings", rest: ["accounts"] },
  ];
  for (const route of routes) {
    const parsed = parseHash(buildHash(route));
    assert.equal(parsed.view, route.view);
    if (route.folder) assert.equal(parsed.folder, route.folder);
    if (route.tab) assert.equal(parsed.tab, route.tab);
    if (route.page) assert.equal(parsed.page, route.page);
    assert.deepEqual(parsed.rest, route.rest || []);
  }
});

test("router notifies on hash change and on replace", () => {
  const listeners = {};
  const win = {
    location: { hash: "#/" },
    history: { replaceState: (_s, _t, hash) => { win.location.hash = hash; } },
    addEventListener: (name, fn) => { listeners[name] = fn; },
  };
  const router = createRouter(win);
  const seen = [];
  const off = router.onChange((route) => seen.push(route.view));
  win.location.hash = "#/f/x";
  listeners.hashchange();
  router.go("#/settings", { replace: true });
  assert.deepEqual(seen, ["folder", "page"]);
  off();
  router.go("#/connections", { replace: true });
  assert.equal(seen.length, 2);
  assert.equal(router.current.page, "connections");
});
