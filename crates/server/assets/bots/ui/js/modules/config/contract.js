// SPDX-License-Identifier: AGPL-3.0-only
// Settings whose server route does not exist yet (icon, browser, repository options, budget). The
// screen is written against the documented contract (docs/ui/config-screens.md). The setting is kept
// in this browser (a fixture) and the screen shows "Soon". A route that is known not to exist is not
// called (`served: false`): no request, so no 404 in the console. When the server has the route, the
// contract is declared served (the default) and the same code uses it; a 404 then still falls back.
// What the server does serve in another shape lives in served.js, not here.
//
//   GET  spaces/<id>/<path>   -> { own: <value or null>, effective: { value, from } }
//   PUT  spaces/<id>/<path>   body: { value: <value or null> }   (null goes back to inheritance)

const KEY = "scribe.fixture.";

function readAll(name) {
  try {
    return JSON.parse(localStorage.getItem(KEY + name) || "{}") || {};
  } catch {
    return {};
  }
}

function writeAll(name, map) {
  try {
    localStorage.setItem(KEY + name, JSON.stringify(map));
  } catch {
    /* kept for this page only */
    memory.set(name, map);
  }
}

const memory = new Map();
const all = (name) => (memory.has(name) ? memory.get(name) : readAll(name));

/**
 * contract(ctx, { name, path, inherits }) -> { get(folderId), put(folderId, value) }
 * `inherits`: the value of a folder is inherited along the tree (browser, budget).
 * `served: false`: the route does not exist, go straight to the fixture without a request.
 * `get` returns `{ own, effective: { value, from }, soon }`.
 */
export function contract(ctx, { name, path, inherits = false, served = true }) {
  const ancestors = (folderId) => {
    const chain = ctx.folder?.path?.map((part) => part.id) || [folderId];
    const at = chain.indexOf(folderId);
    return at >= 0 ? chain.slice(0, at + 1).reverse() : [folderId];
  };
  let fixtureOnly = !served;
  const fixtureGet = (folderId) => {
    const map = all(name);
    const own = map[folderId] ?? null;
    let effective = { value: own, from: own === null ? null : folderId };
    if (inherits && own === null) {
      const chain = ancestors(folderId);
      effective = { value: null, from: null };
      for (const id of chain) {
        if (map[id] !== undefined && map[id] !== null) {
          effective = { value: map[id], from: id };
          break;
        }
      }
    }
    return { own, effective, soon: true };
  };
  return {
    async get(folderId) {
      if (fixtureOnly) return fixtureGet(folderId);
      try {
        const data = await ctx.api.get(`spaces/${encodeURIComponent(folderId)}/${path}`, { signal: ctx.signal });
        return { own: data.own ?? null, effective: data.effective || { value: data.own ?? null, from: data.own == null ? null : folderId }, soon: false };
      } catch (error) {
        if (error?.status === 404 || error?.status === 405) {
          fixtureOnly = true;
          return fixtureGet(folderId);
        }
        throw error;
      }
    },
    async put(folderId, value) {
      try {
        // The read found no route (or no read route): the write would not match the contract either.
        if (fixtureOnly) throw Object.assign(new Error("no route"), { status: 404 });
        await ctx.api.put(`spaces/${encodeURIComponent(folderId)}/${path}`, { value }, { signal: ctx.signal });
        return { soon: false };
      } catch (error) {
        if (error?.status !== 404 && error?.status !== 405) throw error;
        const map = { ...all(name) };
        if (value === null || value === undefined) delete map[folderId];
        else map[folderId] = value;
        writeAll(name, map);
        return { soon: true };
      }
    },
  };
}
