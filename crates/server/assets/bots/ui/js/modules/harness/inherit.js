// SPDX-License-Identifier: AGPL-3.0-only
// Inheritance of a setting along the folder tree. Pure functions (no DOM), reused by the Config
// tab, the harness assignment component and the tree view.
//
// `folders` is the list the API returns (`GET harness/folders`): each item is
// `{ id, parent, label, own: { provider, model, effort }, effective: { <field>: { value, from } } }`.

export const FIELDS = ["provider", "model", "effort"];

/** Map id to folder. */
export function indexFolders(list) {
  return new Map((list || []).map((folder) => [folder.id, folder]));
}

/** Ancestors of `id`, nearest first, without `id` itself. A cycle in the data stops the walk. */
export function ancestorsOf(index, id) {
  const out = [];
  const seen = new Set([id]);
  let current = index.get(id)?.parent;
  while (current && index.has(current) && !seen.has(current)) {
    out.push(current);
    seen.add(current);
    current = index.get(current).parent;
  }
  return out;
}

/** `{ value, from }` of a field at a folder, from the folders' own values: own, else the nearest ancestor's. */
export function resolveField(index, id, field) {
  for (const at of [id, ...ancestorsOf(index, id)]) {
    const value = index.get(at)?.own?.[field];
    if (value !== null && value !== undefined && value !== "") return { value, from: at };
  }
  return { value: null, from: null };
}

/** The same for any map of own values (`ownOf(id)` returns the own value or undefined). */
export function resolveWith(index, id, ownOf) {
  for (const at of [id, ...ancestorsOf(index, id)]) {
    const value = ownOf(at);
    if (value !== null && value !== undefined && value !== "") return { value, from: at };
  }
  return { value: null, from: null };
}

/** Descendants of `id` (all levels). */
export function descendantsOf(index, id) {
  const children = new Map();
  for (const folder of index.values()) {
    if (!children.has(folder.parent)) children.set(folder.parent, []);
    children.get(folder.parent).push(folder.id);
  }
  const out = [];
  const stack = [...(children.get(id) || [])];
  const seen = new Set([id]);
  while (stack.length) {
    const next = stack.pop();
    if (seen.has(next)) continue;
    seen.add(next);
    out.push(next);
    stack.push(...(children.get(next) || []));
  }
  return out;
}

/** How many folders below `id` take their value of `field` from `id` (the reach of a change made there). */
export function reachOf(index, id, field) {
  return descendantsOf(index, id).filter((child) => resolveField(index, child, field).from === id).length;
}

/** Display state of a field at a folder: "own", "inherited" (from an ancestor) or "unset". */
export function stateOf(index, id, field) {
  const own = index.get(id)?.own?.[field];
  if (own !== null && own !== undefined && own !== "") return { kind: "own", value: own, from: id };
  const found = resolveField(index, id, field);
  return found.from ? { kind: "inherited", ...found } : { kind: "unset", value: null, from: null };
}
