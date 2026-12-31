// SPDX-License-Identifier: AGPL-3.0-only
// The data model of the tree view: folders, the binding of each (own or inherited), the layout of
// the diagram and the preview of an assignment. Pure functions, no DOM, unit tested.
//
// Inheritance matches the server (`bots/binding.rs`): the binding of a folder is its own when its
// settings row names a real provider, else the one of its nearest ancestor that has one, else none.
// The value `demo` and an empty provider count as "not bound".

export const DEMO = "demo";
export const NODE_W = 244;
export const NODE_H = 136;
export const COL_W = 300;
export const ROW_H = 152;
/** The card and the grid it sits on; the diagram passes its own when text is larger or names wrap. */
export const SIZE = { w: NODE_W, h: NODE_H, colW: COL_W, rowH: ROW_H };
export const MODES = ["plan", "exec", "hybrid"];

/** An own binding is real when it names a provider other than the built-in demo one. */
export function isBound(own) {
  return Boolean(own && typeof own.provider === "string" && own.provider !== "" && own.provider !== DEMO);
}

/**
 * Build the model from the nodes of `GET tree` and the `spaces` of `GET overview`.
 * Folder: { id, label, parent, children, depth, own, laws, ticketsOwn, hasBot }.
 */
export function buildModel(apiNodes, overview = {}) {
  const byId = new Map();
  const roots = [];
  // The mode (plan, exec, hybrid) and the roles (reusable profiles) are settings of the bot that the
  // server may not serve yet: each is supported when the overview carries its key for a folder.
  const modeSupported = Object.values(overview).some((info) => info && "mode" in info);
  const rolesSupported = Object.values(overview).some((info) => info && "roles" in info);
  const walk = (list, parent, depth) => {
    const ids = [];
    for (const node of list) {
      const info = overview[node.id] || {};
      const entry = {
        id: node.id,
        label: node.label || node.id,
        parent,
        children: [],
        depth,
        own: isBound(info.own) ? { provider: info.own.provider, model: info.own.model ?? null, effort: info.own.effort ?? null } : null,
        mode: MODES.includes(info.mode) ? info.mode : null,
        roles: Array.isArray(info.roles) ? info.roles.filter((r) => typeof r === "string") : [],
        laws: Number.isFinite(info.laws) ? info.laws : null,
        ticketsOwn: Number.isFinite(info.tickets_open) ? info.tickets_open : null,
        ticketsTotal: node.tickets_open ?? 0,
        hasBot: Boolean(node.has_bot),
        botState: ["working", "waiting", "error", "idle"].includes(node.state) ? node.state : null,
        stateSince: node.state_since ?? null,
        taskTitle: node.task_title || "",
        waitingFor: node.waiting_for || "",
        waitingDetail: node.waiting_detail || "",
        lastActivityAt: node.last_activity_at ?? null,
        childActive: Boolean(node.child_active),
        childState: ["working", "waiting", "error"].includes(node.child_state) ? node.child_state : null,
      };
      byId.set(node.id, entry);
      entry.children = walk(node.children || [], node.id, depth + 1);
      ids.push(node.id);
    }
    return ids;
  };
  roots.push(...walk(apiNodes, null, 0));
  return { byId, roots, modeSupported, rolesSupported };
}

export function ancestors(model, id) {
  const out = [];
  for (let at = model.byId.get(id)?.parent; at; at = model.byId.get(at)?.parent) out.push(at);
  return out;
}

export function descendants(model, id) {
  const out = [];
  const walk = (key) => {
    for (const child of model.byId.get(key)?.children || []) {
      out.push(child);
      walk(child);
    }
  };
  walk(id);
  return out;
}

/** The binding a folder runs on: `{ provider, model, effort, from, explicit }` or null. */
export function resolveBinding(model, id) {
  for (let at = id; at; at = model.byId.get(at)?.parent) {
    const own = model.byId.get(at)?.own;
    if (own) return { ...own, from: at, explicit: at === id };
  }
  return null;
}

/**
 * The mode of the bot of a folder: `plan` (orders the todo and helps think, does not execute),
 * `exec` (takes tickets and does the work) or `hybrid` (both). It is not inherited: an explicit
 * mode is the one set on the folder; otherwise the default comes from the position, `plan` for a
 * root or a folder with sub-folders, `hybrid` for a leaf.
 */
export function defaultMode(model, id) {
  const entry = model.byId.get(id);
  return !entry || entry.parent === null || entry.children.length ? "plan" : "hybrid";
}

/** `{ mode, explicit }` for a folder. */
export function resolveMode(model, id) {
  const mode = model.byId.get(id)?.mode;
  return mode ? { mode, explicit: true } : { mode: defaultMode(model, id), explicit: false };
}

/**
 * The roles (permanent profiles from the library) a bot wears: the ones set on the folder, else
 * the ones of its nearest ancestor that has some, so a role given to a branch reaches every
 * folder below it. `{ roles, from, explicit }` or null when no folder of the chain has any.
 */
export function resolveRoles(model, id) {
  for (let at = id; at; at = model.byId.get(at)?.parent) {
    const roles = model.byId.get(at)?.roles || [];
    if (roles.length) return { roles, from: at, explicit: at === id };
  }
  return null;
}

/**
 * What assigning a binding to `id` changes: the folders that will follow it (`inherit`), the
 * folders that keep their own choice (`keep`, the topmost ones) and how many folders sit under
 * those (`keptBelow` counts every folder shadowed by an override, overriding ones included).
 */
export function previewAssignment(model, id, hasOwn = (entry) => Boolean(entry.own)) {
  const inherit = [];
  const keep = [];
  let shadowed = 0;
  const walk = (key) => {
    for (const child of model.byId.get(key)?.children || []) {
      if (hasOwn(model.byId.get(child))) {
        keep.push(child);
        shadowed += 1 + descendants(model, child).length;
      } else {
        inherit.push(child);
        walk(child);
      }
    }
  };
  walk(id);
  return { inherit, keep, shadowed };
}

/** A name cut for a title or a toast (the full name stays in tooltips and lists). */
export function shorten(text, max = 60) {
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

export function norm(text) {
  return String(text).normalize("NFD").replace(/[̀-ͯ]/g, "").toLowerCase();
}

/** Folders whose name contains the query (accents and case ignored), in tree order. */
export function search(model, query) {
  const needle = norm(query).trim();
  if (!needle) return [];
  const hits = [];
  const walk = (ids) => {
    for (const id of ids) {
      const entry = model.byId.get(id);
      if (norm(entry.label).includes(needle)) hits.push(id);
      walk(entry.children);
    }
  };
  walk(model.roots);
  return hits;
}

/** Default folding: roots open, every folder of the first level folded. */
export function defaultCollapsed(model) {
  const set = new Set();
  for (const entry of model.byId.values()) if (entry.depth >= 1 && entry.children.length) set.add(entry.id);
  return set;
}

/**
 * Left to right layout: one row per visible leaf, parents centred on their children. A size with an
 * `indent` asks for the stacked layout of narrow screens instead: one row per node, children below
 * their parent and indented, as in a file list.
 * `focus` limits the diagram to one subtree. `workers` (creator folder to live disposable bots)
 * adds them as dotted leaves under their creator. Returns `{ nodes: Map(id -> {x, y, depth}),
 * edges, order, w, h }` where `order` is the visible nodes in reading order.
 */
export const WORKER_PREFIX = "w:";
export const isWorkerId = (id) => typeof id === "string" && id.startsWith(WORKER_PREFIX);

export function layout(model, { collapsed = new Set(), focus = null, workers = new Map(), size = SIZE } = {}) {
  const nodes = new Map();
  const edges = [];
  const order = [];
  let row = 0;
  const place = (id, depth) => {
    order.push(id);
    let kids = [];
    if (!isWorkerId(id) && !collapsed.has(id)) {
      kids = [...model.byId.get(id).children, ...(workers.get(id) || []).map((worker) => WORKER_PREFIX + worker.id)];
    }
    let y = row * size.rowH;
    if (size.indent || !kids.length) row += 1;
    if (kids.length) {
      const ys = kids.map((kid) => {
        edges.push([id, kid]);
        return place(kid, depth + 1);
      });
      if (!size.indent) y = (ys[0] + ys[ys.length - 1]) / 2;
    }
    nodes.set(id, { x: depth * (size.indent || size.colW), y, depth });
    return y;
  };
  const roots = focus && model.byId.has(focus) ? [focus] : model.roots;
  for (const root of roots) place(root, 0);
  let maxX = 0;
  for (const node of nodes.values()) maxX = Math.max(maxX, node.x);
  return { nodes, edges, order, roots, size, w: maxX + size.w, h: Math.max(0, row * size.rowH - (size.rowH - size.h)) };
}

/** Ids whose box meets the world rectangle `{ x, y, w, h }`. */
export function visibleIds(lay, rect) {
  const out = [];
  for (const [id, node] of lay.nodes) {
    if (node.x + lay.size.w >= rect.x && node.x <= rect.x + rect.w && node.y + lay.size.h >= rect.y && node.y <= rect.y + rect.h) out.push(id);
  }
  return out;
}

/**
 * The elbow path of an edge: from the right middle of the parent to the left middle of the child, or,
 * stacked, down from under the parent and across to the child.
 */
export function edgePath(a, b, size = SIZE) {
  const x1 = size.indent ? a.x + size.indent / 2 : a.x + size.w;
  const y1 = size.indent ? a.y + size.h : a.y + size.h / 2;
  const x2 = b.x;
  const y2 = b.y + size.h / 2;
  const turn = size.indent ? "" : `H${x1 + (size.colW - size.w) / 2}`;
  return { d: `M${x1} ${y1}${turn}V${y2}H${x2}`, arrow: `M${x2 - 6} ${y2 - 4}L${x2} ${y2}L${x2 - 6} ${y2 + 4}`, y1, y2, x1, x2 };
}

/** The mode of one folder, locally (null goes back to the default). */
export function setMode(model, id, mode) {
  const entry = model.byId.get(id);
  if (entry) entry.mode = MODES.includes(mode) ? mode : null;
}

/** The roles of one folder, locally (an empty list goes back to inheriting). */
export function setRoles(model, id, roles) {
  const entry = model.byId.get(id);
  if (entry) entry.roles = Array.isArray(roles) ? [...roles] : [];
}

/** Apply a binding locally (own binding of one folder, or null to go back to inheriting). */
export function setOwn(model, id, own) {
  const entry = model.byId.get(id);
  if (entry) entry.own = isBound(own) ? { provider: own.provider, model: own.model ?? null, effort: own.effort ?? null } : null;
}
