// SPDX-License-Identifier: AGPL-3.0-only
// Roles: permanent reusable profiles worn by several bots. They live under the assistants root on
// the server (`Rôles/<role>`, resolver and `roles` setting of the prompt organisation work). Until it
// lands, this store follows the contract below and keeps the data in this browser (a fixture).
//
//   GET    roles                  -> { roles: [Role] }
//   POST   roles                  body Role (without id) -> Role
//   PUT    roles/<id>             body Role -> Role
//   DELETE roles/<id>
//   POST   roles/<id>/duplicate   -> Role
//   GET    spaces/<folder>/roles  -> { own: [id] | null, effective: { value: [id] | null, from } }
//   PUT    spaces/<folder>/roles  body { value: [id] | null }
//
//   Role = { id, name, description, mode, provider, model, effort, ceiling: [server name],
//            method, laws: [{ id, text }], truths: [{ id, text }],
//            skills: [{ id, name, description, text }], worn_by: [folder id] }
// `worn_by` is computed by the server; the fixture computes it from the folder settings.

const KEY = "scribe.fixture.roles";
const memory = { roles: null };

function read() {
  if (memory.roles) return memory.roles;
  try {
    const parsed = JSON.parse(localStorage.getItem(KEY) || "null");
    if (Array.isArray(parsed)) return (memory.roles = parsed);
  } catch {
    /* start again from the sample */
  }
  return null;
}

function write(list) {
  memory.roles = list;
  try {
    localStorage.setItem(KEY, JSON.stringify(list));
  } catch {
    /* kept for this page only */
  }
}

let counter = 0;
const newId = () => `role-${Date.now().toString(36)}${(counter += 1)}`;

export const blankRole = (name = "") => ({ id: "", name, description: "", mode: "hybrid", provider: null, model: "", effort: "", ceiling: [], method: "", laws: [], truths: [], skills: [], worn_by: [] });

export function rolesStore(ctx) {
  // Set when the server answers with another shape than the contract above (see `list`).
  let misaligned = false;
  const tr = ctx.t;
  const sample = () => ({
    ...blankRole(tr("roles.sample.name")), id: "role-sample", description: tr("roles.sample.description"), method: tr("roles.sample.method"),
    laws: [{ id: "l1", text: tr("roles.sample.law") }], truths: [{ id: "t1", text: tr("roles.sample.truth") }],
    skills: [{ id: "s1", name: tr("roles.sample.skill"), description: tr("roles.sample.skill.description"), text: tr("roles.sample.skill.text") }],
  });
  const folderRoles = () => {
    try { return JSON.parse(localStorage.getItem("scribe.fixture.roles-worn") || "{}") || {}; } catch { return {}; }
  };
  const withWorn = (list) => {
    const worn = folderRoles();
    return list.map((role) => ({ ...role, worn_by: Object.keys(worn).filter((folder) => (worn[folder] || []).includes(role.id)) }));
  };
  async function serverOr(fn, fallback) {
    try {
      return { data: await fn(), soon: false };
    } catch (error) {
      if (error?.status === 404 || error?.status === 405) return { data: await fallback(), soon: true };
      throw error;
    }
  }
  return {
    async list() {
      return serverOr(async () => {
        const roles = (await ctx.api.get("roles", { signal: ctx.signal })).roles || [];
        // The library of the server names roles instead of numbering them: until the two contracts
        // are aligned, a list that does not have the documented shape leaves the fixture in place.
        if (roles.some((role) => !role.id)) {
          misaligned = true;
          throw Object.assign(new Error("another shape"), { status: 404 });
        }
        return roles;
      }, async () => {
        let list = read();
        if (!list) write((list = [sample()]));
        return withWorn(list);
      });
    },
    async save(role) {
      const body = { ...role };
      delete body.worn_by;
      return serverOr(
        () => (role.id ? ctx.api.put(`roles/${encodeURIComponent(role.id)}`, body) : ctx.api.post("roles", body)),
        async () => {
          const list = read() || [];
          const saved = { ...body, id: role.id || newId() };
          write(role.id ? list.map((r) => (r.id === role.id ? saved : r)) : [...list, saved]);
          return saved;
        });
    },
    async remove(id) {
      return serverOr(() => ctx.api.del(`roles/${encodeURIComponent(id)}`), async () => write((read() || []).filter((r) => r.id !== id)));
    },
    async duplicate(role) {
      const copy = { ...structuredClone(role), id: "", name: tr("roles.copy", { name: role.name }), worn_by: [] };
      return this.save(copy);
    },
    /** Roles worn at a folder: `{ own, effective: { value, from }, soon }`. */
    async worn(folderId) {
      return serverOr(async () => {
        const data = await ctx.api.get(`spaces/${encodeURIComponent(folderId)}/roles`, { signal: ctx.signal });
        if (!data.effective) {
          misaligned = true;
          throw Object.assign(new Error("another shape"), { status: 404 });
        }
        return data;
      }, async () => {
        const map = folderRoles();
        const chain = (ctx.folder?.path || []).map((part) => part.id);
        const at = chain.indexOf(folderId);
        const up = at >= 0 ? chain.slice(0, at + 1).reverse() : [folderId];
        const found = up.find((id) => Array.isArray(map[id]));
        return { own: map[folderId] ?? null, effective: { value: found ? map[found] : null, from: found || null } };
      });
    },
    async setWorn(folderId, ids) {
      return serverOr(() => (misaligned ? Promise.reject(Object.assign(new Error("another shape"), { status: 404 })) : ctx.api.put(`spaces/${encodeURIComponent(folderId)}/roles`, { value: ids })), async () => {
        const map = folderRoles();
        if (ids === null) delete map[folderId];
        else map[folderId] = ids;
        try { localStorage.setItem("scribe.fixture.roles-worn", JSON.stringify(map)); } catch { /* kept for this page only */ }
      });
    },
  };
}
