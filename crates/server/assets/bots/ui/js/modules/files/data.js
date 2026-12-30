// SPDX-License-Identifier: AGPL-3.0-only
// Calls of the files screens (routes in crates/server/src/bots/files_routes.rs).
const enc = encodeURIComponent;

/** Files of one folder and its subtree. The server refuses (403) any folder or file outside it. */
export function filesApi(api, root) {
  const base = `spaces/${enc(root)}`;
  const file = (id) => `${base}/files/${enc(id)}`;
  return {
    root,
    list(params, options) {
      const query = new URLSearchParams();
      for (const [key, value] of Object.entries(params)) if (value !== "" && value !== undefined && value !== null) query.set(key, value);
      return api.get(`${base}/files?${query}`, options);
    },
    one: (id, options) => api.get(file(id), options),
    uploadPath: (name, within) => `${base}/files?name=${enc(name)}${within && within !== root ? `&in=${enc(within)}` : ""}`,
    contentPath: (id, download = false) => `${file(id)}/content${download ? "?download=1" : ""}`,
    rename: (id, name) => api.post(`${file(id)}/rename`, { name }),
    move: (id, to) => api.post(`${file(id)}/move`, { to }),
    trash: (id) => api.post(`${file(id)}/trash`),
    restore: (id) => api.post(`${file(id)}/restore`),
    code: (options) => api.get(`${base}/code`, options),
  };
}

/** The explicit global view: every file of the account. */
export function allFilesApi(api) {
  return {
    list(params, options) {
      const query = new URLSearchParams();
      for (const [key, value] of Object.entries(params)) if (value !== "" && value !== undefined) query.set(key, value);
      return api.get(`files?${query}`, options);
    },
    contentPath: (id, download = false) => `files/${enc(id)}/content${download ? "?download=1" : ""}`,
  };
}

export const KIND_ICON = { image: "image", pdf: "file", text: "notes", model: "cube", archive: "files", audio: "file", video: "file", other: "file" };
