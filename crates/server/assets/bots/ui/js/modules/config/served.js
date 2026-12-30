// SPDX-License-Identifier: AGPL-3.0-only
// Settings the server serves in a shape of its own: the mode of a folder's bot and the task source.
// Each adapter answers like `contract()` (`get(folderId)` -> `{ own, effective: { value, from } }`,
// `put(folderId, value)`), so the groups keep one way of reading a setting, but nothing is kept in
// the browser: a failure is raised and the screen says so.
//
//   mode         GET autonomy/modes -> { modes: [{ space, mode, source, explicit }] }
//                PUT spaces/<id>/mode   body { mode: "plan" | "exec" | "hybrid" | null }
//   todo-source  GET spaces/<id>/todo-source -> { source: null | "native" | "git" | "none", repo }
//                POST spaces/<id>/todo-source body { source, repo? } (`repo: ""` unlinks the repository)
//
// The mode is the one the autonomy engine enforces and the prompt states: one store on the server.

const enc = encodeURIComponent;

/** Mode of the bot of a folder. `get` also tells the effective value and why (`root`, `parent`, `leaf`). */
export function modeStore(ctx) {
  return {
    async get(folderId) {
      const data = await ctx.api.get("autonomy/modes", { signal: ctx.signal });
      const row = (data.modes || []).find((entry) => entry.space === folderId);
      const why = /root/.test(row?.source || "") ? "root" : /sub-folders/.test(row?.source || "") ? "parent" : /leaf/.test(row?.source || "") ? "leaf" : null;
      return { own: row?.explicit ?? null, effective: { value: row?.mode ?? null, from: row?.explicit ? folderId : null }, why };
    },
    async put(folderId, value) {
      await ctx.api.put(`spaces/${enc(folderId)}/mode`, { mode: value });
    },
  };
}

/** Task source and linked repository of a folder (not inherited: the server keeps one choice per folder). */
export function todoSourceStore(ctx) {
  return {
    async get(folderId) {
      const data = await ctx.api.get(`spaces/${enc(folderId)}/todo-source`, { signal: ctx.signal });
      const own = data.source ?? null;
      return { own, repo: data.repo ?? null, effective: { value: own, from: own ? folderId : null } };
    },
    /** `value` is "native", "git" or "none"; the server cannot go back to "not chosen". */
    async put(folderId, value, repo) {
      if (!value) throw Object.assign(new Error("The task source cannot be cleared."), { status: 400 });
      return ctx.api.post(`spaces/${enc(folderId)}/todo-source`, repo === undefined ? { source: value } : { source: value, repo });
    },
  };
}
