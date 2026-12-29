// SPDX-License-Identifier: AGPL-3.0-only
// In-page mock of the bots API draft (docs/bots-api-draft.md). Dev only.
// It replaces window.fetch and window.WebSocket for the API paths so the
// front-end runs without the server. No service worker is involved.
//
// Query switches on the page URL:  ?auth=token  (needs the token "dev-token")
//                                  ?terminal=1  (offers an echo terminal)
//                                  ?slow=1      (adds latency)

import { FIXTURES, KIND_ORDER } from "./fixtures.js";

const params = new URLSearchParams(location.search);
const delay = (ms) => new Promise((r) => setTimeout(r, params.has("slow") ? ms * 20 : ms));
const json = (status, body) => new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
const fail = (status, code, message, extra = {}) => json(status, { error: { code, message, ...extra }, ...(status === 401 ? { auth: { mode: "token" } } : {}) });

const TREE = [
  { id: "root", label: "Workspace", has_bot: true, provider: "demo", model: "demo-1", template: "base", tickets_open: 1, children: [
    { id: "home", label: "Home", has_bot: true, provider: "demo", model: "demo-1", template: "base", tickets_open: 1, children: [
      { id: "garden", label: "Garden", has_bot: true, provider: "demo", model: "demo-1", template: "base", tickets_open: 1, children: [] },
      { id: "budget", label: "Budget", has_bot: true, provider: "demo", model: "demo-1", template: "sensitive", tickets_open: 0, children: [] }] },
    { id: "projects", label: "Projects", has_bot: true, provider: "demo", model: "demo-1", template: "base", tickets_open: 0, children: [
      { id: "alpha", label: "Alpha", has_bot: true, provider: "demo", model: "demo-1", template: "dev", tickets_open: 0, children: [] }] }] },
];
const find = (nodes, id, trail = []) => {
  for (const n of nodes) {
    const t = [...trail, n];
    if (n.id === id) return t;
    const r = find(n.children, id, t);
    if (r) return r;
  }
  return null;
};

// Tickets follow the contract of docs/bots-api-draft.md (#216): ids are text, every change of
// state carries the version it was made from, a claim is a lease, and a ticket cannot be closed
// while it has an open child or an unanswered question.
const db = { messages: {}, tickets: [], widgets: {}, done: new Set(), seq: 10 };
const messagesOf = (id) => (db.messages[id] ||= []);
const NOW = () => Math.floor(Date.now() / 1000);
const makeTicket = (space, title, parent = null) => {
  const t = { id: `t${++db.seq}`, space, title, body: "", state: "open", version: 1, claimed_by: null, lease_expires: null, parent,
    waiting_on: [], question: null, open_children: 0, comments_count: 0, comments: [], created_at: NOW(), updated_at: NOW() };
  db.tickets.push(t);
  return t;
};
makeTicket("garden", "Check the widget rendering");
/** The space and the spaces below it (the perimeter of the chat). */
const subtree = (id) => {
  const out = [];
  const walk = (n) => { out.push(n.id); n.children.forEach(walk); };
  const trail = find(TREE, id);
  if (trail) walk(trail.at(-1));
  return out;
};
const ticketsOf = (space, done = false) => db.tickets.filter((t) => subtree(space).includes(t.space) && (done || t.state !== "done"));
const view = (t) => ({ ...t, comments_count: t.comments.length, open_children: db.tickets.filter((c) => c.parent === t.id && c.state !== "done").length,
  waiting_on: t.waiting_on.map((id) => db.tickets.find((o) => o.id === id)).filter(Boolean).map((o) => ({ id: o.id, title: o.title, state: o.state })) });
const refusal = (status, code, message, extra = {}) => ({ refused: { status, code, message, extra } });
const STATES = ["open", "in_progress", "waiting", "needs_you", "needs_review", "done"];
const stale = (t, v) => (v !== undefined && v !== null && v !== t.version ? refusal(409, "stale_version", "The ticket changed since you read it. Reload it and try again.", { current_version: t.version }) : null);
const expire = (t) => { if (t.lease_expires && t.lease_expires <= NOW()) { t.claimed_by = null; t.lease_expires = null; if (t.state === "in_progress") { t.state = "open"; t.version++; } } };

/** The one place ticket rules live in the mock: routes and widget actions both call it. */
function ticketOp(t, op, body = {}) {
  expire(t);
  const touch = () => { t.updated_at = NOW(); return { ticket: t }; };
  if (op === "comment") {
    const text = String(body.text || "").trim();
    if (!text || text.length > 600) return refusal(400, "invalid", "A comment has 1 to 600 characters.", { field: "text" });
    t.comments.push({ author: "alice", text, at: NOW() });
    if (t.state === "needs_you") { t.state = "open"; t.question = null; t.version++; }
    return touch();
  }
  const bad = stale(t, body.expected_version);
  if (bad) return bad;
  if (op === "claim") {
    if (t.claimed_by && t.claimed_by !== "alice") return refusal(409, "held", `The ticket is held by ${t.claimed_by}.`, { holder: t.claimed_by });
    if (!["open", "in_progress"].includes(t.state)) return refusal(409, "invalid_transition", `A ticket cannot go from ${t.state} to in_progress.`, { field: "state" });
    const renewal = t.claimed_by === "alice";
    t.claimed_by = "alice"; t.lease_expires = NOW() + 1800;
    if (!renewal) { t.state = "in_progress"; t.version++; }
    return touch();
  }
  if (op === "release") {
    if (!t.claimed_by) return refusal(409, "not_holder", "The ticket is not claimed.");
    t.claimed_by = null; t.lease_expires = null;
    if (t.state === "in_progress") t.state = "open";
    t.version++;
    return touch();
  }
  if (op === "transition") {
    const to = body.state;
    if (!STATES.includes(to)) return refusal(400, "invalid", "Unknown ticket state.", { field: "state" });
    if (body.expected_version === undefined || body.expected_version === null) return refusal(400, "invalid", "expected_version is required.", { field: "expected_version" });
    if (to === t.state || (t.state === "done" && to !== "open")) return refusal(409, "invalid_transition", `A ticket cannot go from ${t.state} to ${to}.`, { field: "state" });
    if (to === "needs_you" && !String(body.question || "").trim()) return refusal(400, "invalid", "question is required.", { field: "question" });
    if (to === "waiting" && !(body.waiting_on || []).length) return refusal(400, "invalid", "name the ticket this one waits on", { field: "waiting_on" });
    if (to === "done") {
      const blockers = [...db.tickets.filter((c) => c.parent === t.id && c.state !== "done").map((c) => ({ kind: "open_child", id: c.id, title: c.title })),
        ...(t.state === "needs_you" ? [{ kind: "unanswered_question" }] : [])];
      if (blockers.length) return refusal(409, "close_guard", "The ticket has an open child ticket or an unanswered question.", { blockers });
    }
    if (t.state === "in_progress" || to !== "in_progress") { t.claimed_by = null; t.lease_expires = null; }
    if (to === "in_progress") { t.claimed_by = "alice"; t.lease_expires = NOW() + 1800; }
    t.state = to; t.version++;
    t.question = to === "needs_you" ? String(body.question).trim() : null;
    t.waiting_on = to === "waiting" ? body.waiting_on : [];
    return touch();
  }
  return refusal(400, "invalid", "Unknown operation.");
}
const ticketProps = (t) => ({ ticket_id: t.id, title: t.title, state: t.state, space: t.space, claimed: !!t.claimed_by, claimed_by: t.claimed_by, version: t.version, comments: t.comments.slice(-5).map((c) => ({ author: c.author, text: c.text })) });
const ticketPatch = (t) => { const { ticket_id, title, space, ...rest } = ticketProps(t); return rest; };
const reply = (r, status = 200) => (r.refused ? fail(r.refused.status, r.refused.code, r.refused.message, r.refused.extra) : json(status, { ticket: view(r.ticket) }));

function authorised(init) {
  if (params.get("auth") !== "token") return true;
  const h = init?.headers || {};
  return (h.Authorization || h.authorization) === "Bearer dev-token";
}

async function route(url, init) {
  const method = (init?.method || "GET").toUpperCase();
  const path = url.pathname.slice(url.pathname.indexOf("/api/bots/v1/") + 13);
  const body = init?.body ? JSON.parse(init.body) : null;
  await delay(15);
  if (!authorised(init)) return fail(401, "unauthenticated", "Sign in required.");
  if (path === "session") return json(200, { user: { id: "local", name: "Local user" }, mode: params.get("auth") === "token" ? "token" : "session", csrf: "dev-csrf", capabilities: { terminal: true } });
  if (path === "tree") return json(200, { tree: TREE });
  let m = path.match(/^spaces\/([^/]+)\/(.*)$/);
  if (!m) return fail(404, "not_found", "Unknown route.");
  const [, space, rest] = [null, decodeURIComponent(m[1]), m[2]];
  if (!find(TREE, space)) return fail(404, "not_found", "Unknown space.");
  if (rest === "messages" && method === "GET") return json(200, { messages: messagesOf(space), next_before: null });
  if (rest === "tickets" && method === "GET") return json(200, { tickets: ticketsOf(space, url.searchParams.get("include_done") === "1").map(view) });
  if (rest === "tickets" && method === "POST") {
    const title = (body?.title || "").trim();
    if (!title) return fail(400, "invalid", "Title is required.", { field: "title" });
    return json(201, { ticket: view(makeTicket(space, title)) });
  }
  m = rest.match(/^tickets\/([^/]+)(?:\/(comments|transition|claim|release))?$/);
  if (m) {
    const t = ticketsOf(space, true).find((x) => x.id === decodeURIComponent(m[1]));
    if (!t) return fail(404, "not_found", "Unknown ticket.");
    if (!m[2]) return method === "GET" ? json(200, { ticket: view(t), journal: [] }) : fail(405, "invalid", "Method not allowed.");
    return reply(ticketOp(t, m[2] === "comments" ? "comment" : m[2], body || {}), m[2] === "comments" ? 201 : 200);
  }
  if (rest === "config") {
    const trail = find(TREE, space);
    return json(200, { has_bot: true, inherits: true, context_tokens: null, budget_tokens: null, provider: "demo", model: "demo-1", effort: "medium", template: trail.at(-1).template, repo_url: trail.at(-1).template === "dev" ? "https://example.invalid/alpha.git" : null, key_ref: trail.at(-1).template === "dev" ? "alpha-deploy-key" : null,
      instructions: trail.map((n) => ({ space: n.id, label: n.label, text: n.id === "root" ? "Be concise. Answer in the language of the question." : n.id === space ? `Stay inside ${n.label}.` : "" })) });
  }
  if (rest === "terminal" && method === "POST") {
    return params.has("terminal")
      ? json(200, { available: true, url: `spaces/${encodeURIComponent(space)}/terminal/ws`, ticket: "dev-ticket" })
      : json(200, { available: false, reason: "Terminals are switched off on this server." });
  }
  return fail(404, "not_found", "Unknown route.");
}

// ---- chat ---------------------------------------------------------------------

class MockSocket extends EventTarget {
  constructor(url, protocols) {
    super();
    this.url = String(url);
    this.protocol = "scribe.v1";
    this.readyState = 0;
    this.protocols = [].concat(protocols || []);
    setTimeout(() => {
      if (params.get("auth") === "token" && !this.protocols.includes("bearer.dev-token")) return this.#close(4401);
      this.readyState = 1;
      this.dispatchEvent(new Event("open"));
    }, 20);
  }
  emit(ev) { if (this.readyState === 1) this.dispatchEvent(Object.assign(new Event("message"), { data: JSON.stringify(ev) })); }
  #close(code) { this.readyState = 3; this.dispatchEvent(Object.assign(new Event("close"), { code })); }
  close(code = 1000) { if (this.readyState < 3) this.#close(code); }
  /** Drop the connection as a network failure would (for reconnect tests). */
  drop() { this.#close(1006); }
}

const sockets = new Set();
window.__mockSockets = sockets;

class ChatSocket extends MockSocket {
  constructor(url, protocols) {
    super(url, protocols);
    this.space = decodeURIComponent(new URL(url, location.href).pathname.match(/spaces\/([^/]+)\/chat/)[1]);
    sockets.add(this);
  }
  async send(raw) {
    const msg = JSON.parse(raw);
    if (msg.type === "message") return this.#turn(msg.text);
    if (msg.type === "widget_action") return this.#action(msg);
  }
  async #play(events, { store = true } = {}) {
    const kept = [];
    for (const ev of events) {
      await delay(8);
      this.emit(ev);
      kept.push(ev);
    }
    this.emit({ type: "done" });
    return kept;
  }
  async #turn(text) {
    const msgs = messagesOf(this.space);
    msgs.push({ id: `m${msgs.length + 1}`, role: "user", text });
    const kinds = pick(text);
    const events = [];
    const words = (s) => s.split(/(?<= )/).map((t) => ({ type: "delta", text: t }));
    if (/delegate|agent/i.test(text)) {
      events.push(...words("I will ask the sub-agent. "),
        { type: "agent_start", id: "a1", space: "alpha", label: "Alpha bot", provider: "demo" },
        ...words("Reading the notes of Alpha… ").map((e) => ({ type: "agent_delta", id: "a1", text: e.text })),
        { type: "agent_start", id: "a2", parent: "a1", space: "alpha", label: "Researcher", provider: "demo" },
        { type: "agent_delta", id: "a2", text: "Found 3 notes." },
        { type: "agent_end", id: "a2" },
        { type: "agent_end", id: "a1" },
        ...words("The sub-agent is done."));
    } else if (/fail|error/i.test(text)) {
      events.push({ type: "error", code: "provider_error", message: "The demo provider failed on purpose." });
    } else if (kinds.length) {
      events.push(...words(kinds.length > 1 ? "Here is the whole catalogue. " : `Here is a ${kinds[0]} widget. `));
      for (const k of kinds) events.push(this.#widget(k));
    } else events.push(...words(`You said: ${text}. Try "demo", "table", "chart", "form" or "delegate".`));
    const sent = await this.#play(events);
    msgs.push({ id: `m${msgs.length + 1}`, role: "assistant", text: sent.filter((e) => e.type === "delta").map((e) => e.text).join(""), events: sent.concat([{ type: "done" }]) });
  }
  #widget(kind) {
    const props = structuredClone(FIXTURES[kind]);
    if (kind === "ticket") { const t = makeTicket(this.space, props.title); t.comments.push({ author: "bot", text: "Created from chat.", at: NOW() }); Object.assign(props, ticketProps(t)); }
    const ev = { type: "widget", id: `w-${kind}-${++db.seq}`, kind, props };
    db.widgets[ev.id] = ev;
    return ev;
  }
  async #action({ widget, action, values }) {
    const w = db.widgets[widget];
    const echo = (extra) => ({ type: "widget_action", widget, action, values, ...extra });
    const refuse = (error, field) => this.emit(echo({ ok: false, error, ...(field ? { field } : {}) })) || this.emit({ type: "done" });
    if (!w) return refuse("Unknown component in this scope.");
    const terminal = ["choices:choose", "approval:allow", "approval:deny", "form:submit"].includes(`${w.kind}:${action}`);
    if (terminal && db.done.has(widget)) return refuse("Action already taken.");
    const msgs = messagesOf(this.space);
    const store = (events, text) => msgs.push({ id: `m${msgs.length + 1}`, role: "assistant", text, events });
    const finish = async (ev, follow) => {
      if (terminal) db.done.add(widget);
      const events = [echo({ ok: true, ...ev }), ...(follow ? [{ type: "delta", text: follow }] : []), { type: "done" }];
      for (const e of events) { await delay(8); this.emit(e); }
      store(events, follow || "");
    };
    switch (`${w.kind}:${action}`) {
      case "choices:choose": {
        const o = w.props.options.find((x) => x.value === values?.value);
        if (!o) return refuse("Unknown option.");
        return finish({ result: o.label }, `You chose "${o.label}".`);
      }
      case "approval:allow": return finish({ result: "Tool ran after your approval. 3 notes read, nothing outside the space." }, "Done, the tool ran.");
      case "approval:deny": return finish({ result: "Denied. The tool did not run." }, "Understood, I will not run it.");
      case "ticket:claim": case "ticket:comment": case "ticket:state": {
        const t = db.tickets.find((x) => x.id === w.props.ticket_id);
        if (!t) return refuse("Unknown ticket.");
        const op = action === "state" ? "transition" : action;
        const r = ticketOp(t, op, { text: values?.text, state: values?.state, question: values?.question, waiting_on: values?.waiting_on, expected_version: values?.version ?? t.version });
        if (r.refused) return refuse(r.refused.message, r.refused.extra.field);
        const result = action === "comment" ? "Comment added." : action === "claim" ? `Claimed: the ticket is now ${t.state}.` : `State: ${t.state}.`;
        return finish({ patch: ticketPatch(t), result });
      }
      case "form:submit": {
        if (/bad/i.test(values?.title || "")) return refuse("This title is not allowed.", "title");
        if (!values?.title || values.title.length < 3) return refuse("Title is too short.", "title");
        const t = makeTicket(this.space, values.title);
        return finish({ result: `Ticket ${t.id} created.` }, `Created ticket ${t.id}.`);
      }
      case "note:open": return finish({ result: `Opened a note from ${w.props.space}.` });
      default: return refuse("Unknown action for this component.");
    }
  }
}

function pick(text) {
  const t = text.toLowerCase();
  if (/\b(demo|everything|all|catalogue)\b/.test(t)) return KIND_ORDER;
  return KIND_ORDER.filter((k) => t.includes(k.split("_")[0]) || (k === "tasks" && /todo|task/.test(t)) || (k === "bar_chart" && /chart|graph/.test(t)));
}

class TermSocket extends MockSocket {
  constructor(url, protocols) {
    super(url, protocols);
    sockets.add(this);
    window.__termOpened = (window.__termOpened || 0) + 1;
    setTimeout(() => this.emit({ t: "o", d: "mock terminal (echo)\r\n$ " }), 40);
  }
  send(raw) {
    const m = JSON.parse(raw);
    if (m.t === "i") this.emit({ t: "o", d: m.d === "\r" ? "\r\n$ " : m.d });
  }
}

export function installMock() {
  const realFetch = window.fetch.bind(window);
  window.fetch = (input, init) => {
    const url = new URL(typeof input === "string" || input instanceof URL ? input : input.url, location.href);
    return url.pathname.includes("/api/bots/v1/") ? route(url, init) : realFetch(input, init);
  };
  const RealWebSocket = window.WebSocket;
  window.WebSocket = function (url, protocols) {
    const u = new URL(url, location.href);
    if (/\/chat$/.test(u.pathname)) return new ChatSocket(u, protocols);
    if (/\/terminal\/ws$/.test(u.pathname)) return new TermSocket(u, protocols);
    return new RealWebSocket(url, protocols);
  };
  window.WebSocket.OPEN = 1;
  window.__mockDb = db;
}
