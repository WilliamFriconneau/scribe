// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { createApi, ApiError, consumeFragmentToken, TOKEN_KEY } from "../../crates/server/assets/bots/ui/js/core/api.js";
import { createStore } from "../../crates/server/assets/bots/ui/js/core/store.js";
import { createTheme } from "../../crates/server/assets/bots/ui/js/core/theme.js";

const reply = (status, body) => ({ ok: status < 400, status, statusText: "x", json: async () => body });

test("writes carry the CSRF token from the session; reads do not", async () => {
  const calls = [];
  const api = createApi({ base: "http://h.test/api/bots/v1/", fetchImpl: async (url, init) => { calls.push({ url: String(url), init }); return reply(200, url.pathname.endsWith("session") ? { csrf: "tok" } : {}); } });
  await api.session();
  await api.post("spaces/a/laws/items", { text: "x" });
  await api.tree();
  assert.equal(calls[1].init.headers["X-CSRF-Token"], "tok");
  assert.equal(calls[2].init.headers["X-CSRF-Token"], undefined);
  assert.equal(calls[1].url, "http://h.test/api/bots/v1/spaces/a/laws/items");
});

test("errors are ApiError; a network failure is offline; 401 is unauthenticated", async () => {
  const api = createApi({ base: "http://h.test/api/bots/v1/", fetchImpl: async (url) => {
    if (String(url).endsWith("down")) throw new TypeError("network");
    return reply(401, { error: { code: "unauthenticated", message: "Sign in required." }, auth: { login_url: "/x" } });
  } });
  await assert.rejects(() => api.get("down"), (e) => e instanceof ApiError && e.offline);
  await assert.rejects(() => api.get("tree"), (e) => e.unauthenticated && e.auth.login_url === "/x");
});

test("the bearer token is sent when set", async () => {
  let seen;
  const api = createApi({ base: "http://h.test/api/bots/v1/", bearer: "abc", fetchImpl: async (_u, init) => { seen = init.headers.Authorization; return reply(200, {}); } });
  await api.get("tree");
  assert.equal(seen, "Bearer abc");
});

test("a token in the fragment moves to session storage and leaves the address", () => {
  const stored = {};
  const win = {
    location: { hash: "#token=secret", pathname: "/", search: "" },
    sessionStorage: { setItem: (k, v) => { stored[k] = v; }, getItem: (k) => stored[k] ?? null },
    history: { replaceState: (_a, _b, url) => { win.location.hash = url.includes("#") ? url.slice(url.indexOf("#")) : ""; } },
  };
  assert.equal(consumeFragmentToken(win), "secret");
  assert.equal(stored[TOKEN_KEY], "secret");
  assert.equal(win.location.hash, "");
});

test("store survives blocked storage", () => {
  const blocked = { getItem() { throw new Error("blocked"); }, setItem() { throw new Error("blocked"); } };
  const store = createStore(blocked);
  store.set("a", "1");
  assert.equal(store.get("a"), "1");
  store.setJson("j", [1]);
  assert.deepEqual(store.getJson("j", []), [1]);
});

test("theme: auto leaves the attribute off, an explicit choice sets it and persists", () => {
  const attrs = {};
  const root = { setAttribute: (k, v) => { attrs[k] = v; }, removeAttribute: (k) => { delete attrs[k]; }, ownerDocument: { querySelectorAll: () => [] } };
  const mem = {};
  const store = createStore({ getItem: (k) => mem[k] ?? null, setItem: (k, v) => { mem[k] = v; } });
  const theme = createTheme({ store, root, matchMedia: () => ({ matches: true, addEventListener() {} }) });
  theme.apply();
  assert.equal(attrs["data-theme"], undefined);
  assert.equal(theme.effective, "dark");
  theme.set("light");
  assert.equal(attrs["data-theme"], "light");
  assert.equal(mem["scribe.ui.theme"], "light");
  theme.set("auto");
  assert.equal(attrs["data-theme"], undefined);
});
