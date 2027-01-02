// SPDX-License-Identifier: AGPL-3.0-only
// Pure functions behind the live status panel. Every figure comes from a server answer (tickets,
// workers, runs, budgets, approvals, goals); when a datum is missing the function returns null or
// an empty list so the view hides the line. Nothing here touches the DOM. Unit tested.

import { plainSummary } from "../../core/text.js";

/** Result text written on a suggestion that the owner discards: such a ticket is not counted as work done. */
export const DISCARD_RESULT = "Discarded by the owner from the live status panel.";

const WAITING = new Set(["waiting", "needs_you", "needs_review"]);
const num = (value) => (typeof value === "number" && Number.isFinite(value) ? value : null);

export const isDiscarded = (ticket) => ticket.state === "done" && ticket.result === DISCARD_RESULT;

/** The tickets that count: the ones the owner discarded are left out. */
export const counted = (tickets) => (Array.isArray(tickets) ? tickets.filter((ticket) => !isDiscarded(ticket)) : []);

// ---- folders ------------------------------------------------------------------------------------

/** The newest live state note (tag `state`) of a folder itself, or null. Notes of sub-folders never stand in for it. */
export function stateNoteOf(answer, space) {
  const items = Array.isArray(answer?.items) ? answer.items : [];
  let best = null;
  for (const note of items) {
    if (!note || note.space !== space || note.status === "retired") continue;
    if (!Array.isArray(note.tags) || !note.tags.includes("state")) continue;
    const updated = Number(note.updated_at) || 0;
    const bestUpdated = best ? Number(best.updated_at) || 0 : -1;
    if (!best || updated > bestUpdated || (updated === bestUpdated && String(note.id) > String(best.id))) best = note;
  }
  return best;
}

/** Title and Markdown body of a note as its own page shows them: a first line that is the title goes to the heading. */
export function notePage(note) {
  const body = String(note?.body ?? "");
  const title = String(note?.title ?? "").trim();
  const lines = body.split("\n");
  const first = lines.findIndex((line) => line.trim());
  if (first < 0) return { title: plainSummary(title), text: "" };
  const head = lines[first].trim().replace(/^#+\s*/, "");
  const cut = title.endsWith("…");
  if (head && (head === title || (cut && head.startsWith(title.slice(0, -1))))) {
    return { title: plainSummary(head) || head, text: lines.slice(first + 1).join("\n").replace(/^\n+/, "") };
  }
  return { title: plainSummary(title) || title, text: body };
}

/** `Map(id -> label)` of a tree node and everything below it (API tree node: `{ id, label, children }`). */
export function subtreeLabels(node) {
  const labels = new Map();
  const walk = (item) => {
    if (!item) return;
    labels.set(item.id, item.label);
    for (const child of item.children || []) walk(child);
  };
  walk(node);
  return labels;
}

export const hasChildren = (node) => Array.isArray(node?.children) && node.children.length > 0;

// ---- budgets ------------------------------------------------------------------------------------

/** The node of `GET autonomy/budgets` (`{ budgets: [node] }`, node `{ space, pools, paused, slow, children }`) for a folder. */
export function findBudget(answer, space) {
  const walk = (list) => {
    for (const node of list || []) {
      if (node.space === space) return node;
      const found = walk(node.children);
      if (found) return found;
    }
    return null;
  };
  return walk(answer?.budgets);
}

/** Start and end (Unix seconds) of the UTC window the period counts in: the day, or the week from Monday. */
export function windowOf(period, nowSec) {
  const day = 86400;
  const start = Math.floor(nowSec / day) * day;
  if (period === "day") return { start, end: start + day };
  // 1970-01-01 was a Thursday: three days after Monday.
  const weekStart = Math.floor((nowSec - 4 * day) / (7 * day)) * (7 * day) + 4 * day;
  return { start: weekStart, end: weekStart + 7 * day };
}

/**
 * One period of a pool for display, or null when there is nothing to say (no limit and nothing spent).
 * `percent` follows the tighter of the token and cost limits. `pace` is the projection of the spend to the end
 * of the window at the rate so far: `holds` (it stays under the limit) or the seconds until the limit is reached.
 */
export function periodView(pool, period, nowSec) {
  if (!pool) return null;
  const maxTokens = num(pool.max_tokens);
  const maxCost = num(pool.max_cost);
  const spentTokens = num(pool.spent_tokens) ?? 0;
  const spentCost = num(pool.spent_cost) ?? 0;
  if (maxTokens === null && maxCost === null && spentTokens === 0 && spentCost === 0) return null;
  const ratios = [];
  if (maxTokens) ratios.push(spentTokens / maxTokens);
  if (maxCost) ratios.push(spentCost / maxCost);
  const ratio = ratios.length ? Math.max(...ratios) : null;
  const window = windowOf(period, nowSec);
  const elapsed = nowSec - window.start;
  const resetIn = Math.max(0, window.end - nowSec);
  let pace = null;
  // Under 2 % of the window the rate says nothing: no projection.
  if (ratio !== null && elapsed / (window.end - window.start) >= 0.02 && ratio > 0) {
    const projected = ratio * ((window.end - window.start) / elapsed);
    if (ratio >= 1) pace = { holds: false, in: 0 };
    else if (projected <= 1) pace = { holds: true };
    else pace = { holds: false, in: Math.round((1 - ratio) / (ratio / elapsed)) };
  } else if (ratio !== null && ratio === 0) pace = { holds: true };
  return {
    period,
    spentTokens,
    spentCost,
    maxTokens,
    maxCost,
    costComplete: pool.cost_complete !== false,
    percent: ratio === null ? null : Math.round(ratio * 100),
    soft: num(pool.soft_percent),
    resetIn,
    pace,
  };
}

/** `{ day, week, paused, slow }` of a folder's budget node, or null when the server gave nothing for it. */
export function budgetView(node, nowSec) {
  if (!node) return null;
  const day = periodView(node.pools?.day, "day", nowSec);
  const week = periodView(node.pools?.week, "week", nowSec);
  if (!day && !week && !node.paused && !node.slow) return null;
  return { day, week, paused: Boolean(node.paused), slow: Boolean(node.slow) };
}

/** `ok` under the soft threshold, `high` from it, `over` at the limit. */
export function level(percent, soft) {
  if (percent === null || percent === undefined) return "none";
  if (percent >= 100) return "over";
  if (percent >= (soft || 80)) return "high";
  return "ok";
}

// ---- approvals ----------------------------------------------------------------------------------

/** The approvals waiting in a set of folders, oldest first (the one that waited longest is the banner). */
export function approvalsIn(answer, ids) {
  const list = Array.isArray(answer?.approvals) ? answer.approvals : [];
  return list.filter((item) => ids.has(item.space)).sort((a, b) => (a.at || 0) - (b.at || 0));
}

// ---- layout ----------------------------------------------------------------------------------

/**
 * `team` for a manager, `agent` for every other bot. The role is the mode of the folder (`plan` is a manager; `autonomy/modes`
 * says it, with its default from the place in the tree); without that answer, having sub-folders is the default.
 */
export function layoutOf(modes, space, node) {
  const row = (Array.isArray(modes?.modes) ? modes.modes : []).find((item) => item.space === space);
  if (row?.mode) return row.mode === "plan" ? "team" : "agent";
  return hasChildren(node) ? "team" : "agent";
}

// ---- work ---------------------------------------------------------------------------------------

/**
 * One count per state, under the words the Todo columns use: `open` is the state open alone, never "everything not done".
 * `working` is the state in progress.
 */
export function stats(tickets) {
  const list = counted(tickets);
  const out = { working: 0, done: 0, open: 0, waiting: 0, needs_you: 0, needs_review: 0, total: list.length };
  for (const ticket of list) {
    if (ticket.state === "in_progress") out.working += 1;
    else if (ticket.state === "done" || WAITING.has(ticket.state)) out[ticket.state] += 1;
    else out.open += 1;
  }
  return out;
}

export function segments(counts, max = 20) {
  // The last share is everything neither done nor at work, waiting ones included.
  const left = counts.open + (counts.waiting || 0) + (counts.needs_you || 0) + (counts.needs_review || 0);
  const total = counts.done + counts.working + left;
  if (!total) return [];
  const cells = Math.min(total, max);
  const raw = [counts.done, counts.working, left].map((n) => (n / total) * cells);
  const base = raw.map(Math.floor);
  let rest = cells - base.reduce((a, b) => a + b, 0);
  raw.map((value, at) => [value - Math.floor(value), at]).sort((a, b) => b[0] - a[0]).forEach(([, at]) => {
    if (rest > 0) {
      base[at] += 1;
      rest -= 1;
    }
  });
  const kinds = ["done", "working", "open"];
  return base.flatMap((n, at) => Array.from({ length: n }, () => kinds[at]));
}

const rowKind = (ticket) => (ticket.state === "in_progress" ? "working" : ticket.state === "done" ? "done" : WAITING.has(ticket.state) ? "waiting" : "todo");

/**
 * Rows of "bots at work", in four groups: `working`, `waiting` (for someone), `todo` (not started) and `done` (the latest first).
 * `runs` are the live runs of `autonomy/status`, `workers` those of `autonomy/workers`; they give the elapsed time and,
 * when a worker has a wall-clock budget, the time left at most. Both may be absent.
 * `limit` caps the rows shown in total (working and waiting always come first); `hidden` counts the open ones left out.
 */
export function workRows(tickets, { labels, runs = [], workers = [], nowSec, doneLimit = 3, todoLimit = 4, limit = 10 }) {
  const list = counted(tickets);
  const runOf = new Map(runs.filter((run) => run.ticket).map((run) => [String(run.ticket), run]));
  const workerOf = new Map(workers.filter((w) => w.ticket && w.state === "running").map((w) => [String(w.ticket), w]));
  const make = (ticket) => {
    const kind = rowKind(ticket);
    const run = runOf.get(String(ticket.id));
    const worker = workerOf.get(String(ticket.id));
    const startedAt = num(run?.started_at) ?? num(worker?.started_at);
    const wall = num(worker?.budget?.wall_seconds);
    const elapsed = kind === "working" && startedAt ? Math.max(0, nowSec - startedAt) : null;
    const left = elapsed !== null && wall && wall > 0 ? Math.max(0, wall - elapsed) : null;
    return {
      id: String(ticket.id),
      space: ticket.space,
      bot: labels.get(ticket.space) || ticket.space,
      doing: plainSummary(ticket.title),
      kind,
      state: ticket.state,
      question: ticket.state === "needs_you" && ticket.question ? plainSummary(ticket.question) : null,
      elapsed,
      left,
      progress: elapsed !== null && wall && wall > 0 ? Math.min(1, elapsed / wall) : null,
    };
  };
  const by = (kind, order) => list.filter((t) => rowKind(t) === kind).sort(order).map(make);
  const working = by("working", (a, b) => (a.updated_at || 0) - (b.updated_at || 0));
  const waiting = by("waiting", (a, b) => (b.updated_at || 0) - (a.updated_at || 0));
  const todoAll = by("todo", (a, b) => (a.created_at || 0) - (b.created_at || 0));
  const doneAll = by("done", (a, b) => (b.updated_at || 0) - (a.updated_at || 0));
  const room = Math.max(0, limit - working.length - waiting.length);
  const todo = todoAll.slice(0, Math.min(todoLimit, room));
  const done = doneAll.slice(0, Math.min(doneLimit, Math.max(0, room - todo.length)));
  return {
    working, waiting, todo, done: done.reverse(),
    hidden: todoAll.length - todo.length,
    doneAll: doneAll.length,
  };
}

// ---- suggestions --------------------------------------------------------------------------------

/** The ids of every ticket under one of `rootIds` (the plan tickets of goals), the roots included. */
function below(tickets, rootIds) {
  const kids = new Map();
  for (const ticket of tickets) if (ticket.parent) kids.set(ticket.parent, [...(kids.get(ticket.parent) || []), ticket.id]);
  const seen = new Set();
  const walk = (id) => {
    if (seen.has(id)) return;
    seen.add(id);
    for (const child of kids.get(id) || []) walk(child);
  };
  for (const id of rootIds) walk(id);
  return seen;
}

/**
 * Tickets proposed by a plan bot and not taken yet: open, unclaimed, created by `bot:<folder>` where the folder is in plan
 * mode. The work a goal was split into (below a plan ticket) is planned work, not a suggestion.
 */
export function suggestions(tickets, { planSpaces, goals = [] }) {
  const list = counted(tickets);
  const planned = below(list, goals.map((goal) => goal.plan_ticket?.id).filter(Boolean));
  return list
    .filter((ticket) => ticket.state === "open" && !ticket.claimed_by && !planned.has(ticket.id))
    .filter((ticket) => {
      const author = typeof ticket.author === "string" ? ticket.author : "";
      return author.startsWith("bot:") && planSpaces.has(author.slice(4));
    })
    .sort((a, b) => (b.created_at || 0) - (a.created_at || 0))
    .map((ticket) => ({ id: ticket.id, space: ticket.space, title: plainSummary(ticket.title), version: ticket.version, by: ticket.author.slice(4) }));
}

// ---- plan ----------------------------------------------------------------------------------------

/**
 * The permanent plan of a folder: its native tickets as a tree. A step is a ticket without a parent in the list (the plan
 * ticket of a goal is replaced by its children when those have children of their own); its sub-tasks are its descendants,
 * nested. Done tickets stay in the tree; a step is finished when its own ticket is done. A step's percent is the share of its leaves that are done.
 * The suggestions of the plan bots (`skip`: ids) are not part of the plan until someone takes them.
 */
export function roadmap(tickets, goals = [], skip = new Set()) {
  const list = counted(tickets).filter((ticket) => !skip.has(ticket.id));
  const byId = new Map(list.map((ticket) => [ticket.id, ticket]));
  const kids = new Map();
  for (const ticket of list) if (ticket.parent && byId.has(ticket.parent)) kids.set(ticket.parent, [...(kids.get(ticket.parent) || []), ticket]);
  const planIds = new Set(goals.map((goal) => goal.plan_ticket?.id).filter(Boolean));
  // Same second: keep the order the server gave (creation order within a folder).
  const order = new Map(list.map((ticket, at) => [ticket.id, at]));
  const created = (a, b) => (a.created_at || 0) - (b.created_at || 0) || order.get(a.id) - order.get(b.id);
  const leaves = (ticket) => {
    const sub = kids.get(ticket.id) || [];
    return sub.length ? sub.flatMap(leaves) : [ticket];
  };
  // What a step or sub-task says about itself, on the Plan tab and in the status panel alike: its own state when it is at work
  // or waiting, else what its open leaves give; null when there is nothing to say.
  const shownState = (ticket) => {
    if (ticket.state === "done") return null;
    if (ticket.state === "in_progress" || WAITING.has(ticket.state)) return ticket.state;
    const pending = leaves(ticket).filter((leaf) => leaf.state !== "done");
    if (pending.some((leaf) => leaf.state === "in_progress")) return "in_progress";
    if (!pending.length || !pending.every((leaf) => WAITING.has(leaf.state))) return null;
    return ["needs_you", "needs_review", "waiting"].find((state) => pending.some((leaf) => leaf.state === state));
  };
  const node = (ticket) => ({
    id: ticket.id, space: ticket.space, title: plainSummary(ticket.title), state: ticket.state, shown: shownState(ticket), version: ticket.version,
    children: [...(kids.get(ticket.id) || [])].sort(created).map(node),
  });
  let tops = list.filter((ticket) => !ticket.parent || !byId.has(ticket.parent)).sort(created);
  tops = tops.flatMap((ticket) => {
    const sub = kids.get(ticket.id) || [];
    return planIds.has(ticket.id) && sub.some((child) => (kids.get(child.id) || []).length) ? [...sub].sort(created) : [ticket];
  });
  const steps = tops.map((ticket) => {
    const own = leaves(ticket);
    const done = own.filter((leaf) => leaf.state === "done").length;
    const pending = own.filter((leaf) => leaf.state !== "done");
    const blocked = (pending.length > 0 && pending.every((leaf) => WAITING.has(leaf.state))) || WAITING.has(ticket.state);
    return {
      ...node(ticket), total: own.length, done, percent: Math.round((done / own.length) * 100), finished: ticket.state === "done",
      blocked: pending.length > 0 && blocked, working: own.some((leaf) => leaf.state === "in_progress"),
      needsYou: pending.some((leaf) => leaf.state === "needs_you") || ticket.state === "needs_you",
    };
  });
  const current = steps.find((step) => !step.finished && step.working) || steps.find((step) => !step.finished && !step.blocked) || null;
  const allLeaves = steps.reduce((sum, step) => sum + step.total, 0);
  const allDone = steps.reduce((sum, step) => sum + step.done, 0);
  const byProject = new Map();
  for (const step of steps) {
    const key = step.space ?? "";
    const project = byProject.get(key) || { space: step.space ?? null, steps: 0, finished: 0, total: 0, done: 0 };
    project.steps += 1;
    if (step.finished) project.finished += 1;
    project.total += step.total;
    project.done += step.done;
    byProject.set(key, project);
  }
  const projects = [...byProject.values()].map((project) => ({
    ...project,
    percent: project.total ? Math.round((project.done / project.total) * 100) : null,
  }));
  return {
    phases: steps.map((step) => ({ ...step, current: step === current })),
    finished: steps.filter((step) => step.finished).length,
    percent: allLeaves ? Math.round((allDone / allLeaves) * 100) : null,
    projects,
  };
}

/**
 * The chip of a plan step, the same on the Plan tab and in the status panel: its state when there is one to say, "next" for
 * the current step, else how far its sub-tasks are (`total` and `done` are only set on top steps).
 */
export function stepTag(item) {
  if (item.shown) return { kind: "state", state: item.shown };
  if (item.current) return { kind: "next" };
  return item.total && item.children.length ? { kind: "count", done: item.done, total: item.total } : null;
}

/**
 * The single todo of a folder as a tree: every counted native ticket, whatever its priority, for the Todo hierarchy
 * view. `PLAN_PRIORITY` is the priority given to an item made from the hierarchy view, so it stays on the shared todo
 * of the domain that every bot reads in its instructions. The compact view of the status panel shows the same tree
 * filtered on those priority items, because unflagged suggestions and hand-made tasks are listed elsewhere.
 */
export const PLAN_PRIORITY = 1;
export const todoTree = (tickets) => roadmap(counted(tickets));
export const planOf = (tickets) => roadmap(counted(tickets).filter((ticket) => ticket.priority > 0));

/** The text of the open goal that this folder's tickets belong to (its plan ticket is among them, or it names a folder below), else null. */
export function finalGoal(goals, tickets, labels) {
  const ids = new Set(tickets.map((ticket) => ticket.id));
  const found = (Array.isArray(goals) ? goals : []).find((goal) => ["planning", "active"].includes(goal.status) && (ids.has(goal.plan_ticket?.id) || (goal.folders || []).some((folder) => labels.has(folder))));
  return found ? plainSummary(found.text) : null;
}

// ---- formatting helpers -------------------------------------------------------------------------

/** `m:ss`, or `1h02m05s` style (hours, minutes, seconds) from one hour. */
export function clock(seconds) {
  const s = Math.max(0, Math.round(seconds));
  const pad = (n) => String(n).padStart(2, "0");
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  return h ? `${h}h${pad(m)}m${pad(s % 60)}s` : `${m}:${pad(s % 60)}`;
}

/** `{ unit: "dh" | "hm" | "m" | "s", ... }` for a duration, to pick a phrase. */
export function durationParts(seconds) {
  const s = Math.max(0, Math.round(seconds));
  if (s >= 86400) return { unit: "dh", d: Math.floor(s / 86400), h: Math.floor((s % 86400) / 3600) };
  if (s >= 3600) return { unit: "hm", h: Math.floor(s / 3600), m: Math.floor((s % 3600) / 60) };
  if (s >= 90) return { unit: "m", m: Math.round(s / 60) };
  return { unit: "s", s };
}
