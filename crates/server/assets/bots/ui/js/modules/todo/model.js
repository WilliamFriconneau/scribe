// SPDX-License-Identifier: AGPL-3.0-only
// Pure model of the Todo tab (no DOM): card normalisation for the two sources, columns, filters,
// error mapping. Contract of the git proxy: docs/ui/todo-proxy.md. Unit tested in scripts/ui-unit.

import { plainSummary } from "../../core/text.js";

export const NATIVE_STATES = ["open", "in_progress", "waiting", "needs_you", "needs_review", "done"];
export const PRIORITIES = ["P1", "P2", "P3"];
export const NO_VALUE = "";
export const DAY_MS = 86400000;

const clean = (value, max) => String(value ?? "").slice(0, max);

/** Whether `value` is a real calendar date written YYYY-MM-DD. */
export function isDate(value) {
  if (typeof value !== "string" || !/^\d{4}-\d{2}-\d{2}$/.test(value)) return false;
  const [year, month, day] = value.split("-").map(Number);
  const date = new Date(Date.UTC(year, month - 1, day));
  return date.getUTCFullYear() === year && date.getUTCMonth() === month - 1 && date.getUTCDate() === day;
}

/** Day number of a YYYY-MM-DD date, counted from 1970-01-01. */
export function dayOf(value) {
  return Math.round(Date.parse(`${value}T00:00:00Z`) / DAY_MS);
}

/** YYYY-MM-DD of a day number. */
export function isoOf(dayNumber) {
  return new Date(dayNumber * DAY_MS).toISOString().slice(0, 10);
}

export function addDays(value, count) {
  return isoOf(dayOf(value) + count);
}

/** The Monday of the week a date belongs to. */
export function mondayOf(value) {
  const date = new Date(`${value}T00:00:00Z`);
  const offset = (date.getUTCDay() + 6) % 7;
  return addDays(value, -offset);
}

/** Today in the browser's timezone, as YYYY-MM-DD. */
export function todayIso(now = new Date()) {
  const pad = (n) => String(n).padStart(2, "0");
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
}

/** A card's optional period: { start, due } as YYYY-MM-DD strings or null. */
export function periodOf(card) {
  return { start: isDate(card.startDate) ? card.startDate : null, due: isDate(card.dueDate) ? card.dueDate : null };
}

/**
 * Where a card sits on a timeline of `days` days starting at `startIso`: percentages `left` and
 * `width` clipped to the window, and `milestone` when only a due date places it. Null when the
 * card has no date or lies wholly outside the window.
 */
export function planSpan(card, startIso, days = 42) {
  const { start, due } = periodOf(card);
  if (!start && !due) return null;
  const first = dayOf(start || due);
  const last = dayOf(due || start);
  const origin = dayOf(startIso);
  if (last < origin || first >= origin + days) return null;
  const from = Math.max(0, first - origin);
  const to = Math.min(days - 1, last - origin);
  const left = (from / days) * 100;
  const width = ((to - from + 1) / days) * 100;
  return { left, width, milestone: !start && Boolean(due) };
}

/** A native ticket (tickets service, ticket_json) as a card. */
export function nativeCard(ticket) {
  let blocked = null;
  if (ticket.state === "needs_you" && ticket.question) blocked = clean(ticket.question, 2000);
  else if (ticket.state === "waiting") blocked = (ticket.waiting_on || []).map((item) => item.title).filter(Boolean).join(" · ") || null;
  return {
    source: "native",
    key: String(ticket.id),
    id: String(ticket.id),
    title: clean(ticket.title, 2000),
    body: clean(ticket.body, 20000),
    state: ticket.state,
    column: ticket.state,
    version: ticket.version,
    blocked,
    claimedBy: ticket.claimed_by || null,
    leaseExpires: ticket.lease_expires || null,
    comments: ticket.comments_count ?? (ticket.comments || []).length,
    openChildren: ticket.open_children || 0,
    space: ticket.space || null,
    parent: ticket.parent || null,
    priority: ticket.priority ?? 0,
    startDate: isDate(ticket.start_date) ? ticket.start_date : null,
    dueDate: isDate(ticket.due_date) ? ticket.due_date : null,
    result: ticket.result || null,
    updatedAt: ticket.updated_at || 0,
    raw: ticket,
  };
}

/** The contract of GET todo-proxy, made safe: unknown fields dropped, missing ones defaulted. */
export function parseProxy(payload) {
  if (!payload || typeof payload !== "object") throw new Error("todo proxy: not an object");
  const source = payload.source || {};
  const connection = payload.connection || {};
  const state = ["ok", "failing", "missing"].includes(connection.state) ? connection.state : "missing";
  const tickets = (Array.isArray(payload.tickets) ? payload.tickets : []).map((issue) => {
    const priority = issue.priority || (issue.labels || []).map((label) => /^priority[:/ ]+(P\d)$/i.exec(label)?.[1]?.toUpperCase()).find(Boolean) || null;
    return {
      source: "git",
      key: String(issue.number ?? issue.id),
      id: String(issue.number ?? issue.id),
      number: issue.number ?? Number(issue.id),
      title: clean(issue.title, 2000),
      body: clean(issue.body, 20000),
      state: issue.state === "closed" ? "closed" : "open",
      column: issue.state === "closed" ? "closed" : "open",
      milestone: issue.milestone ? clean(issue.milestone, 200) : null,
      priority,
      labels: (issue.labels || []).map((label) => clean(label, 80)),
      assignee: issue.assignee ? clean(issue.assignee, 80) : null,
      blocked: issue.blocked_reason ? clean(issue.blocked_reason, 2000) : null,
      comments: issue.comments || 0,
      url: /^https:\/\//.test(issue.url || "") ? issue.url : null,
      startDate: isDate(issue.start_date) ? issue.start_date : null,
      dueDate: isDate(issue.due_date) ? issue.due_date : null,
      updatedAt: issue.updated_at || 0,
      raw: issue,
    };
  });
  // Milestones are strings, or objects with a due date (`due_on`, `due_date` or `due`).
  const milestoneDue = {};
  const milestones = (payload.milestones || []).map((item) => {
    const title = clean(item && typeof item === "object" ? item.title ?? item.name : item, 200);
    const due = item && typeof item === "object" ? item.due_on ?? item.due_date ?? item.due : null;
    if (title && isDate(due)) milestoneDue[title] = due;
    return title;
  }).filter(Boolean);
  for (const ticket of tickets) {
    const due = ticket.milestone && milestoneDue[ticket.milestone];
    if (due && !ticket.startDate && !ticket.dueDate) ticket.dueDate = due;
  }
  return {
    repo: clean(source.repo, 200),
    repoUrl: /^https:\/\//.test(source.url || "") ? source.url : null,
    writable: source.access === "read_write" && state === "ok",
    connection: { state, lastReadAt: connection.last_read_at || null, message: connection.message ? clean(connection.message, 400) : null },
    milestones,
    milestoneDue,
    tickets,
  };
}

/** Columns for a mode. Native: states. Git: `milestone`, `priority` or `state`. Each is `{ key, label?, labelKey?, cards }`. */
export function columnsOf(cards, mode, { includeDone = false, milestones = [] } = {}) {
  if (mode === "native") {
    const keys = includeDone ? NATIVE_STATES : NATIVE_STATES.filter((key) => key !== "done");
    return keys.map((key) => ({ key, labelKey: `todo.state.${key}`, cards: cards.filter((card) => card.column === key) }));
  }
  if (mode === "state") return ["open", "closed"].filter((key) => includeDone || key === "open").map((key) => ({ key, labelKey: `todo.git.${key}`, cards: cards.filter((card) => card.column === key) }));
  if (mode === "priority") {
    const keys = [...PRIORITIES, NO_VALUE];
    return keys.map((key) => ({ key, label: key || null, labelKey: key ? null : "todo.col.nopriority", cards: cards.filter((card) => (card.priority || NO_VALUE) === key) }));
  }
  const titles = [...new Set([...milestones, ...cards.map((card) => card.milestone).filter(Boolean)])];
  const columns = titles.map((title) => ({ key: title, label: title, cards: cards.filter((card) => card.milestone === title) }));
  columns.push({ key: NO_VALUE, labelKey: "todo.col.nomilestone", cards: cards.filter((card) => !card.milestone) });
  return columns;
}

/** Filter by text and kind. `kind`: all | claimed | blocked. */
export function filterCards(cards, { text = "", kind = "all", includeDone = false } = {}) {
  const needle = text.trim().toLowerCase();
  return cards.filter((card) => {
    if (!includeDone && (card.state === "done" || card.state === "closed")) return false;
    if (kind === "claimed" && !(card.claimedBy || card.assignee)) return false;
    if (kind === "blocked" && !card.blocked) return false;
    return !needle || plainSummary(card.title).toLowerCase().includes(needle);
  });
}

/** Open items: everything that is not done or closed. */
export const openCount = (cards) => cards.filter((card) => card.state !== "done" && card.state !== "closed").length;

/** The person shown for a lease holder such as `person:essai` or `bot:home`. */
export const holderName = (actor) => String(actor || "").replace(/^(person|bot):/, "");

/** A ticket refusal as a message key and params. */
export function refusalOf(error) {
  if (error?.offline) return { key: "todo.err.offline" };
  const code = error?.code;
  if (code === "stale_version") return { key: "todo.err.stale" };
  if (code === "held") return { key: "todo.err.held", params: { name: holderName(error.detail?.holder) } };
  if (code === "not_holder") return { key: "todo.err.notholder" };
  if (code === "invalid_transition") return { key: "todo.err.transition" };
  if (code === "close_guard") return { key: "todo.err.closeguard", params: { n: (error.detail?.blockers || []).length } };
  if (code === "not_found") return { key: "todo.err.notfound" };
  if (error?.status === 403 || code === "read_only") return { key: "todo.err.readonly" };
  if (error?.status === 401) return { key: "todo.err.auth" };
  return { key: "todo.err.other", params: { message: error?.message || "" } };
}

/** Which columns of a native move need more information before the server accepts it. */
export const needsExtra = (state) => (state === "waiting" ? "waiting_on" : state === "needs_you" ? "question" : null);

/** The next column key after `step` columns, or null at the ends. */
export function neighbour(columns, key, step) {
  const at = columns.findIndex((column) => column.key === key);
  const to = at + step;
  return at < 0 || to < 0 || to >= columns.length ? null : columns[to].key;
}
