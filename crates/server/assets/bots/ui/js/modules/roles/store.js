// SPDX-License-Identifier: AGPL-3.0-only
// Roles: permanent reusable profiles worn by several bots. They live on the server under the
// assistants root (`roles/<role>`, docs/bots-roles.md); this store reads and writes the routes that
// exist, with no browser copy.
//
//   GET  roles                  -> { roles: [{ name, label, method, mode, harness, model, effort,
//                                              tool_ceiling, laws: n, truths: n, skills: [..], worn_by }] }
//   GET  roles/<name>           -> { role } (skills with their procedure)
//   POST roles/<name>/skills    body { name, description, procedure? }
//   GET  spaces/<folder>/roles  -> { own: [name] | null, from, roles: [{ name, label }], available }
//   PUT  spaces/<folder>/roles  body { roles: [name] | null }
//   PUT  spaces/<role>/mode             body { mode: "plan" | "exec" | "hybrid" | null }
//   PUT  spaces/<role>/tool-ceiling     body { tools: [name] | null }
//   POST spaces/<role>/binding          body { provider, model?, effort? }   (engine of the role)
//   POST spaces/<role>/binding/clear
//
// Not served (the screens say so): creating, renaming, duplicating and deleting a role, the working
// method, editing laws and truths (the laws of the role folder do it), removing a skill.
//
// A role is identified by its folder name: `id` is that name, `name` its label.

/** Role as the screens use it, from the library row of the server. */
export function fromServer(row) {
  return {
    id: row.name,
    name: row.label || row.name,
    description: "",
    mode: row.mode || null,
    provider: row.harness || null,
    model: row.model || "",
    effort: row.effort || "",
    // `null` is "no ceiling": an empty list would be a ceiling of nothing.
    ceiling: Array.isArray(row.tool_ceiling) ? row.tool_ceiling : null,
    method: row.method || "",
    counts: { laws: Number(row.laws) || 0, truths: Number(row.truths) || 0, skills: (row.skills || []).length },
    skills: (row.skills || []).map((skill) => ({ id: skill.id, name: skill.name, description: skill.description || "", text: skill.procedure || "" })),
    worn_by: row.worn_by || [],
  };
}

export function rolesStore(ctx) {
  const space = (id) => `spaces/${encodeURIComponent(id)}`;
  return {
    async list() {
      const data = await ctx.api.get("roles", { signal: ctx.signal });
      return (data.roles || []).map(fromServer);
    },
    /** One role with the procedure of each skill. */
    async read(id) {
      const data = await ctx.api.get(`roles/${encodeURIComponent(id)}`, { signal: ctx.signal });
      return fromServer(data.role);
    },
    /** Roles worn at a folder: `{ own, effective: { value, from } }`; ids are role names. */
    async worn(folderId) {
      const data = await ctx.api.get(`${space(folderId)}/roles`, { signal: ctx.signal });
      const names = (data.roles || []).map((r) => r.name);
      return { own: Array.isArray(data.own) ? data.own : null, effective: { value: data.from ? names : null, from: data.from || null }, available: data.available || [] };
    },
    async setWorn(folderId, ids) {
      await ctx.api.put(`${space(folderId)}/roles`, { roles: ids });
    },
    async setMode(id, mode) {
      await ctx.api.put(`${space(id)}/mode`, { mode });
    },
    async setCeiling(id, tools) {
      await ctx.api.put(`${space(id)}/tool-ceiling`, { tools });
    },
    async setEngine(id, { provider, model, effort }) {
      if (!provider) return ctx.api.post(`${space(id)}/binding/clear`, {});
      return ctx.api.post(`${space(id)}/binding`, { provider, model: model || undefined, effort: effort || undefined });
    },
    async addSkill(id, { name, description, text }) {
      await ctx.api.post(`roles/${encodeURIComponent(id)}/skills`, { name, description, procedure: text || undefined });
    },
  };
}
