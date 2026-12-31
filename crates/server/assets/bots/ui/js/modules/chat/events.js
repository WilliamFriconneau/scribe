// SPDX-License-Identifier: AGPL-3.0-only
// Chat model: turns the normalised events of the chat socket (docs/bots-api-draft.md) and the
// stored messages into plain message objects. No DOM here, so it is unit tested.
//
// A message: { key, id, role, at, items, attachments, usage, stop, running, sending }
// Items: { kind: "text", text } | { kind: "tools", calls: [...] } | { kind: "agent", ... items }
//        | { kind: "widget", ... } | { kind: "error", code, message, retryable }

/** Settling widget actions, the ones the server refuses to take twice. */
const SETTLING = new Set(["choices:choose", "approval:allow", "approval:deny", "form:submit"]);

export const isSettling = (kind, action) => SETTLING.has(`${kind}:${action}`);

let counter = 0;
export const newKey = (prefix = "m") => `${prefix}${++counter}`;

export function newMessage(role, extra = {}) {
  return { key: newKey(), id: null, role, at: Math.floor(Date.now() / 1000), items: [], attachments: [], usage: null, stop: null, running: false, sending: false, ...extra };
}

/** The list that receives items for `agent` (a nested agent id) in a message. */
function listFor(message, agentId) {
  if (!agentId) return message.items;
  const found = findAgent(message.items, agentId);
  return found ? found.items : message.items;
}

export function findAgent(items, id) {
  for (const item of items) {
    if (item.kind !== "agent") continue;
    if (item.id === id) return item;
    const deeper = findAgent(item.items, id);
    if (deeper) return deeper;
  }
  return null;
}

/** Find a widget item by id in a message, at any depth. */
export function findWidget(items, id) {
  for (const item of items) {
    if (item.kind === "widget" && item.id === id) return item;
    if (item.kind === "agent") {
      const deeper = findWidget(item.items, id);
      if (deeper) return deeper;
    }
  }
  return null;
}

function appendText(list, text) {
  const last = list[list.length - 1];
  if (last && last.kind === "text") last.text += text;
  else list.push({ kind: "text", text });
}

function numberOf(value) {
  return typeof value === "number" && Number.isFinite(value) ? value : 0;
}

/** Add a usage increment (tokens, and a cost when the provider reports one). */
export function addUsage(message, event) {
  const usage = message.usage || { input: 0, output: 0, cached: 0, cost: 0 };
  usage.input += numberOf(event.input_tokens);
  usage.output += numberOf(event.output_tokens);
  usage.cached += numberOf(event.cached_input_tokens);
  usage.cost += numberOf(event.cost_usd ?? event.cost);
  message.usage = usage;
}

/**
 * Apply one event to an assistant message. Returns "done" when the turn is over, "widget" when
 * a widget changed state, "error" for an error event, otherwise null. Unknown types are ignored.
 */
export function applyEvent(message, event) {
  switch (event?.type) {
    case "delta":
      if (typeof event.text === "string") appendText(message.items, event.text);
      message.running = true;
      return null;
    case "agent_start":
    case "nested_agent_start": {
      const into = listFor(message, event.parent);
      into.push({ kind: "agent", id: String(event.id), label: String(event.label ?? ""), space: event.space ?? null, provider: event.provider ?? null, parent: event.parent ?? null, items: [], done: false });
      message.running = true;
      return null;
    }
    case "agent_delta":
    case "nested_agent_delta": {
      const agent = findAgent(message.items, String(event.id));
      if (agent && typeof event.text === "string") appendText(agent.items, event.text);
      return null;
    }
    case "agent_end":
    case "nested_agent_end": {
      const agent = findAgent(message.items, String(event.id));
      if (agent) agent.done = true;
      return null;
    }
    case "tool_call": {
      const list = listFor(message, event.agent);
      let group = list[list.length - 1];
      if (!group || group.kind !== "tools") {
        group = { kind: "tools", calls: [] };
        list.push(group);
      }
      group.calls.push({ id: String(event.id), name: String(event.name ?? ""), input: event.input ?? null, content: null, isError: false, done: false });
      message.running = true;
      return null;
    }
    case "tool_result": {
      const call = findCall(message.items, String(event.id));
      if (call) {
        call.content = event.content ?? null;
        call.isError = Boolean(event.is_error);
        call.done = true;
      }
      return null;
    }
    case "widget": {
      const list = listFor(message, event.agent);
      if (findWidget(message.items, event.id)) return null;
      list.push({ kind: "widget", id: String(event.id), widgetKind: String(event.kind ?? ""), props: event.props && typeof event.props === "object" ? event.props : {}, expires: numberOf(event.expires) || null, settled: null, result: null, error: null, field: null, pending: false, rev: 0 });
      return "widget";
    }
    case "widget_action":
      return applyAction(message, event) ? "widget" : null;
    case "usage":
      addUsage(message, event);
      return null;
    case "error": {
      const list = listFor(message, event.agent);
      list.push({ kind: "error", code: String(event.code ?? "provider"), message: String(event.message ?? ""), retryable: event.retryable !== false });
      return "error";
    }
    case "done":
      message.running = false;
      message.stop = event.stop ?? "end_turn";
      for (const agent of allAgents(message.items)) agent.done = true;
      return "done";
    default:
      return null;
  }
}

function findCall(items, id) {
  for (const item of items) {
    if (item.kind === "tools") {
      const call = item.calls.find((c) => c.id === id);
      if (call) return call;
    } else if (item.kind === "agent") {
      const call = findCall(item.items, id);
      if (call) return call;
    }
  }
  return null;
}

function allAgents(items, out = []) {
  for (const item of items) {
    if (item.kind === "agent") {
      out.push(item);
      allAgents(item.items, out);
    }
  }
  return out;
}

/** Merge the answer of the server to a widget action into the widget. Returns the widget or null. */
export function applyAction(message, event) {
  const widget = findWidget(message.items, String(event.widget));
  return widget ? applyActionTo(widget, event) : null;
}

/** Same, for a widget already found. */
export function applyActionTo(widget, event) {
  widget.pending = false;
  widget.rev += 1;
  if (event.ok === false) {
    widget.error = String(event.error ?? "");
    widget.field = event.field ?? null;
    return widget;
  }
  widget.error = null;
  widget.field = null;
  if (event.patch && typeof event.patch === "object") Object.assign(widget.props, event.patch);
  if (typeof event.result === "string") widget.result = event.result;
  const settles = event.final === undefined ? isSettling(widget.widgetKind, event.action) : Boolean(event.final);
  if (settles) {
    widget.settled = String(event.action);
    widget.values = event.values ?? null;
  }
  return widget;
}

/**
 * Messages as returned by `GET messages` (oldest first) to message objects. The echo of a widget
 * action is stored with the turn it started, which may be a later message than the widget's own:
 * an echo whose widget is not in this page waits in `echoes` (widget id to events) and is applied
 * when the page that holds the widget is loaded. Pass the same map for every page of a thread.
 */
export function fromStored(rows, echoes = new Map()) {
  const registry = new Map();
  return rows.map((row) => {
    const message = newMessage(row.role === "user" ? "user" : row.role === "assistant" ? "assistant" : row.role, { id: String(row.id), at: row.at ?? 0 });
    if (message.role === "user" && Array.isArray(row.events)) {
      message.attachments = row.events
        .filter((event) => event && typeof event === "object" && event.type === "attachment")
        .map((event) => ({
          id: String(event.id ?? ""),
          name: String(event.name ?? ""),
          mime: String(event.mime ?? ""),
          size: Number(event.size) || 0,
          space: String(event.space ?? ""),
        }));
    }
    if (message.role === "assistant" && Array.isArray(row.events) && row.events.length) {
      let echoed = false;
      for (const event of row.events) {
        if (!event || typeof event !== "object") continue;
        if (event.type === "widget_action") {
          echoed = true;
          const widget = registry.get(String(event.widget));
          if (widget) applyActionTo(widget, event);
          else {
            const key = String(event.widget);
            echoes.set(key, [...(echoes.get(key) || []), event]);
          }
          continue;
        }
        const outcome = applyEvent(message, event);
        if (outcome === "widget" && event.type === "widget") {
          const widget = findWidget(message.items, String(event.id));
          registry.set(widget.id, widget);
          for (const echo of echoes.get(widget.id) || []) applyActionTo(widget, echo);
          echoes.delete(widget.id);
        }
      }
      message.running = false;
      if (echoed) message.widgetEcho = true;
    } else if (typeof row.text === "string" && row.text) {
      message.items.push({ kind: "text", text: row.text });
    }
    return message;
  });
}

/** Plain text of a message: what the menu copies and what laws are taken from. */
export function plainText(message) {
  const out = [];
  const walk = (items) => {
    for (const item of items) {
      if (item.kind === "text") out.push(item.text);
      else if (item.kind === "agent") walk(item.items);
    }
  };
  walk(message.items);
  return out.join("\n\n").trim();
}

function hasItem(items, test) {
  for (const item of items) {
    if (test(item)) return true;
    if (item.kind === "agent" && hasItem(item.items, test)) return true;
  }
  return false;
}

/** Translation key for the note of an assistant message with no reply text and no error, or null. */
export function noReplyKey(message) {
  if (!message || message.role !== "assistant" || message.running || message.widgetEcho) return null;
  if (plainText(message)) return null;
  if (hasItem(message.items, (item) => item.kind === "error")) return null;
  if (message.stop === "cancelled") return "chat.noreply.cancelled";
  if (hasItem(message.items, (item) => item.kind === "tools" && item.calls.some((call) => call.isError))) return "chat.noreply.tool_failed";
  return "chat.noreply.finished";
}

/** The user text a retry of this assistant message should send again, or null. */
export function retryTextFor(messages, message) {
  const at = messages.indexOf(message);
  for (let i = at - 1; i >= 0; i -= 1) if (messages[i].role === "user") return plainText(messages[i]) || null;
  return null;
}

// ---- plain-language errors --------------------------------------------------------------

/**
 * Error code to `{ key, next, to }`: the sentence key, the key of the next step and where the next
 * step leads (`connections`, `config`, `retry`, `wait`).
 */
const ERRORS = {
  credential_missing: { key: "chat.err.credential", next: "chat.err.credential.next", to: "connections" },
  unauthenticated: { key: "chat.err.signedout", next: "chat.err.signedout.next", to: "connections" },
  over_budget: { key: "chat.err.quota", next: "chat.err.quota.next", to: "config" },
  quota: { key: "chat.err.quota", next: "chat.err.quota.next", to: "config" },
  rate_limited: { key: "chat.err.quota", next: "chat.err.quota.next", to: "config" },
  limit: { key: "chat.err.quota", next: "chat.err.quota.next", to: "config" },
  sandbox_unavailable: { key: "chat.err.sandbox", next: "chat.err.sandbox.next", to: "retry" },
  executable_unavailable: { key: "chat.err.program", next: "chat.err.program.next", to: "connections" },
  version_refused: { key: "chat.err.version", next: "chat.err.version.next", to: "connections" },
  model_unavailable: { key: "chat.err.model", next: "chat.err.model.next", to: "config" },
  timeout: { key: "chat.err.timeout", next: "chat.err.timeout.next", to: "retry" },
  busy: { key: "chat.err.busy", next: "chat.err.busy.next", to: "wait" },
  unavailable: { key: "chat.err.unavailable", next: "chat.err.unavailable.next", to: "retry" },
  invalid: { key: "chat.err.invalid", next: "chat.err.invalid.next", to: "wait" },
  not_found: { key: "chat.err.missing", next: "chat.err.missing.next", to: "wait" },
  refused: { key: "chat.err.refused", next: "chat.err.refused.next", to: "wait" },
};
const GENERIC_ERROR = { key: "chat.err.generic", next: "chat.err.generic.next", to: "retry" };

export function describeError(code) {
  return ERRORS[code] || GENERIC_ERROR;
}

export const ERROR_CODES = Object.keys(ERRORS);

/** Tokens and cost of a run, or null when the provider reported nothing. */
export function usageSummary(usage) {
  if (!usage || (!usage.input && !usage.output && !usage.cost)) return null;
  return { input: usage.input, output: usage.output, cached: usage.cached, cost: usage.cost };
}

/** Same-origin absolute path only: anything else (scheme, `//host`, `javascript:`) is text. */
export function safePath(value) {
  return typeof value === "string" && /^\/(?!\/)[^\s\\]*$/.test(value) ? value : null;
}
