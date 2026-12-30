// SPDX-License-Identifier: AGPL-3.0-only
// Calls of the memory tab (routes in crates/server/src/bots/memory_routes.rs).
const enc = encodeURIComponent;

export function notesApi(api, folder) {
  const base = `spaces/${enc(folder)}`;
  const note = (id) => `${base}/notes/${enc(id)}`;
  return {
    list(params, options) {
      const query = new URLSearchParams();
      for (const [key, value] of Object.entries(params)) if (value !== "" && value !== undefined && value !== null && value !== false) query.set(key, value === true ? "1" : value);
      return api.get(`${base}/notes?${query}`, options);
    },
    read: (id, options) => api.get(note(id), options),
    history: (id, options) => api.get(`${note(id)}/history`, options),
    create: (body) => api.post(`${base}/notes`, body),
    edit: (id, body) => api.post(note(id), body),
    retire: (id, reason) => api.post(`${note(id)}/retire`, { reason }),
    restore: (id) => api.post(`${note(id)}/restore`),
    pin: (id, pinned) => api.post(`${note(id)}/pin`, { pinned }),
    tags: (id, tags) => api.post(`${note(id)}/tags`, { tags }),
    move: (id, to, extra = {}) => api.post(`${note(id)}/move`, { to, ...extra }),
    bases: (options) => api.get(`${base}/bases`, options),
    baseRows: (id, offset, options) => api.get(`${base}/bases/${enc(id)}/rows?offset=${offset}&limit=100`, options),
  };
}

/** Sums of notes per folder of a subtree, from the per-folder counts of the list answer. */
export function subtreeCount(node, counts) {
  return (counts[node.id] || 0) + (node.children || []).reduce((sum, child) => sum + subtreeCount(child, counts), 0);
}
