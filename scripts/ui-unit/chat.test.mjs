// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { applyEvent, applyAction, findWidget, fromStored, newMessage, plainText, noReplyKey, describeError, ERROR_CODES, safePath, retryTextFor, isSettling, usageSummary } from "../../crates/server/assets/bots/ui/js/modules/chat/events.js";
import { createChatSocket, createTreeSocket, socketUrl, treeSocketUrl, backoff, oneShot } from "../../crates/server/assets/bots/ui/js/modules/chat/socket.js";
import { STRINGS } from "../../crates/server/assets/bots/ui/locales/chat.js";
import { groupByFolder } from "../../crates/server/assets/bots/ui/js/modules/page-approvals.js";

const MODULES = new URL("../../crates/server/assets/bots/ui/js/modules/", import.meta.url).pathname;

test("deltas merge into one text, tools group, a widget is added once", () => {
  const m = newMessage("assistant");
  applyEvent(m, { type: "delta", text: "Hel" });
  applyEvent(m, { type: "delta", text: "lo" });
  applyEvent(m, { type: "tool_call", id: "t1", name: "notes.read", input: { q: 1 } });
  applyEvent(m, { type: "tool_call", id: "t2", name: "notes.list", input: {} });
  applyEvent(m, { type: "tool_result", id: "t1", content: "ok", is_error: false });
  assert.equal(applyEvent(m, { type: "widget", id: "w1", kind: "choices", props: { prompt: "p", options: [] } }), "widget");
  assert.equal(applyEvent(m, { type: "widget", id: "w1", kind: "choices", props: {} }), null);
  assert.deepEqual(m.items.map((i) => i.kind), ["text", "tools", "widget"]);
  assert.equal(m.items[0].text, "Hello");
  assert.equal(m.items[1].calls.length, 2);
  assert.equal(m.items[1].calls[0].done, true);
  assert.equal(m.items[1].calls[1].done, false);
  assert.equal(applyEvent(m, { type: "done", stop: "end_turn" }), "done");
  assert.equal(m.running, false);
});

test("unknown event types are ignored", () => {
  const m = newMessage("assistant");
  assert.equal(applyEvent(m, { type: "something_new", x: 1 }), null);
  assert.equal(applyEvent(m, null), null);
  assert.equal(m.items.length, 0);
});

test("nested agents keep their own text, tools and widgets, and end before done", () => {
  const m = newMessage("assistant");
  applyEvent(m, { type: "agent_start", id: "a1", label: "Garden", space: "garden", provider: "demo" });
  applyEvent(m, { type: "agent_start", id: "a2", label: "Deeper", parent: "a1" });
  applyEvent(m, { type: "agent_delta", id: "a2", text: "deep" });
  applyEvent(m, { type: "widget", id: "w", kind: "note", props: {}, agent: "a2" });
  applyEvent(m, { type: "tool_call", id: "t", name: "x", input: null, agent: "a1" });
  const a1 = m.items[0];
  assert.equal(a1.items[0].kind, "agent");
  assert.equal(a1.items[1].kind, "tools");
  assert.equal(a1.items[0].items[0].text, "deep");
  assert.ok(findWidget(m.items, "w"));
  applyEvent(m, { type: "done", stop: "cancelled" });
  assert.equal(a1.done, true);
  assert.equal(a1.items[0].done, true);
  assert.equal(m.stop, "cancelled");
  assert.equal(plainText(m), "deep");
});

test("a widget action settles choices, approvals and forms; a refused one leaves the widget usable", () => {
  const m = newMessage("assistant");
  applyEvent(m, { type: "widget", id: "c", kind: "choices", props: { options: [{ label: "A", value: "a" }] } });
  applyEvent(m, { type: "widget", id: "t", kind: "ticket", props: { state: "open", version: 1 } });
  applyEvent(m, { type: "widget_action", widget: "c", action: "choose", values: { value: "a" }, ok: true });
  assert.equal(findWidget(m.items, "c").settled, "choose");
  assert.deepEqual(findWidget(m.items, "c").values, { value: "a" });
  applyEvent(m, { type: "widget_action", widget: "t", action: "claim", ok: true, patch: { claimed: true, version: 2 }, result: "Claimed" });
  const ticket = findWidget(m.items, "t");
  assert.equal(ticket.settled, null, "claim is not a settling action");
  assert.equal(ticket.props.version, 2);
  assert.equal(ticket.result, "Claimed");
  applyEvent(m, { type: "widget_action", widget: "t", action: "comment", ok: false, error: "no", field: "text" });
  assert.equal(ticket.error, "no");
  assert.equal(ticket.field, "text");
  applyEvent(m, { type: "widget_action", widget: "t", action: "state", ok: true, final: true });
  assert.equal(ticket.settled, "state");
  assert.equal(ticket.error, null);
  assert.equal(applyAction(m, { widget: "nope", ok: true }), null);
  assert.ok(isSettling("approval", "allow") && !isSettling("ticket", "claim"));
});

test("an error inside a nested agent stays inside that agent", () => {
  const m = newMessage("assistant");
  applyEvent(m, { type: "agent_start", id: "a1", label: "Garden", space: "garden" });
  applyEvent(m, { type: "error", agent: "a1", code: "refused", message: "outside the perimeter", retryable: false });
  const agent = m.items.find((item) => item.kind === "agent");
  assert.equal(agent.items.length, 1);
  assert.deepEqual(agent.items[0], { kind: "error", code: "refused", message: "outside the perimeter", retryable: false });
  assert.equal(m.items.filter((item) => item.kind === "error").length, 0);
});

test("usage increments add up and an error event is kept as an item", () => {
  const m = newMessage("assistant");
  applyEvent(m, { type: "usage", input_tokens: 10, output_tokens: 5 });
  applyEvent(m, { type: "usage", input_tokens: 2, output_tokens: 1, cached_input_tokens: 4, cost_usd: 0.01 });
  assert.deepEqual(usageSummary(m.usage), { input: 12, output: 6, cached: 4, cost: 0.01 });
  assert.equal(usageSummary(null), null);
  assert.equal(applyEvent(m, { type: "error", code: "credential_missing", message: "no credential" }), "error");
  assert.equal(m.items[0].kind, "error");
});

test("a run with no reply text says why it ended, unless an error or widget echo covers it", () => {
  const make = (events) => fromStored([{ id: "1", role: "assistant", text: "", at: 1, events }])[0];
  assert.equal(noReplyKey(make([{ type: "done", stop: "end_turn" }])), "chat.noreply.finished");
  assert.equal(noReplyKey(make([{ type: "done", stop: "cancelled" }])), "chat.noreply.cancelled");
  assert.equal(noReplyKey(make([{ type: "tool_call", id: "t", name: "write_note", input: {} }, { type: "tool_result", id: "t", content: "refused", is_error: true }, { type: "done", stop: "end_turn" }])), "chat.noreply.tool_failed");
  assert.equal(noReplyKey(make([{ type: "delta", text: "answer" }, { type: "done", stop: "end_turn" }])), null);
  assert.equal(noReplyKey(make([{ type: "error", code: "provider", message: "failed", retryable: false }, { type: "done", stop: "error" }])), null);
  assert.equal(noReplyKey(make([{ type: "widget_action", widget: "w", action: "choose", ok: true }, { type: "done", stop: "end_turn" }])), null);
  const live = newMessage("assistant", { running: true });
  assert.equal(noReplyKey(live), null);
  live.running = false;
  assert.equal(noReplyKey(live), "chat.noreply.finished");
});

test("stored messages replay their events and fall back to text", () => {
  const list = fromStored([
    { id: "1", role: "user", text: "hello", at: 5 },
    { id: "2", role: "assistant", text: "Hi there", at: 6, events: [{ type: "delta", text: "Hi there" }, { type: "widget", id: "w", kind: "approval", props: { tool: "t", summary: "s", args: {} } }, { type: "widget_action", widget: "w", action: "allow", ok: true }] },
    { id: "3", role: "assistant", text: "plain only", at: 7 },
  ]);
  assert.equal(plainText(list[0]), "hello");
  assert.equal(findWidget(list[1].items, "w").settled, "allow");
  assert.equal(list[1].running, false);
  assert.equal(plainText(list[2]), "plain only");
  assert.equal(retryTextFor(list, list[1]), "hello");
  assert.equal(retryTextFor(list, list[0]), null);
});

test("every error code has a plain-language entry with a next step, unknown codes get a generic one", () => {
  for (const code of ERROR_CODES) {
    const info = describeError(code);
    assert.ok(STRINGS.fr[info.key] && STRINGS.fr[info.next], code);
    assert.ok(["connections", "config", "retry", "wait"].includes(info.to));
  }
  for (const code of ["credential_missing", "unauthenticated", "over_budget", "sandbox_unavailable", "refused"]) assert.ok(ERROR_CODES.includes(code));
  assert.equal(describeError("zzz").key, "chat.err.generic");
});

test("only same-origin absolute paths are links", () => {
  assert.equal(safePath("/mem/note/1"), "/mem/note/1");
  for (const bad of ["javascript:alert(1)", "//evil.example/x", "data:text/html,x", "https://x.test/", "/a b", "/a\\b", "", null, 5]) assert.equal(safePath(bad), null, String(bad));
});

// ---- socket ---------------------------------------------------------------------------------

class FakeSocket extends EventTarget {
  static all = [];
  constructor(url, protocols) {
    super();
    this.url = String(url);
    this.protocols = protocols;
    this.readyState = 0;
    this.sent = [];
    FakeSocket.all.push(this);
  }
  send(data) { this.sent.push(JSON.parse(data)); }
  close() { this.readyState = 3; this.dispatchEvent(Object.assign(new Event("close"), { code: 1000 })); }
  open() { this.readyState = 1; this.dispatchEvent(new Event("open")); }
  frame(obj) { this.dispatchEvent(Object.assign(new Event("message"), { data: JSON.stringify(obj) })); }
  drop(code = 1006) { this.readyState = 3; this.dispatchEvent(Object.assign(new Event("close"), { code })); }
}

const fakeTimers = () => {
  const queue = [];
  return { queue, setTimeout: (fn, ms) => (queue.push({ fn, ms }), queue.length), clearTimeout: () => {}, run() { const next = queue.shift(); next?.fn(); return next?.ms; } };
};

test("socket url and back-off", () => {
  assert.equal(String(socketUrl(new URL("https://h.test/x"), "a b")), "wss://h.test/api/bots/v1/spaces/a%20b/chat");
  assert.equal(String(socketUrl(new URL("https://h.test/x"), "g", 0)), "wss://h.test/api/bots/v1/spaces/g/chat?after=0");
  assert.equal(String(socketUrl(new URL("http://h.test/"), "g", 12)), "ws://h.test/api/bots/v1/spaces/g/chat?after=12");
  assert.deepEqual([0, 1, 2, 3, 4, 5, 6].map(backoff), [1000, 2000, 4000, 8000, 15000, 15000, 15000]);
});

test("socket resumes after the last seq, ignores replays, asks for a reload on resync, sends the secret as a subprotocol", () => {
  FakeSocket.all = [];
  const timers = fakeTimers();
  const events = [];
  const states = [];
  let resyncs = 0;
  const socket = createChatSocket("g", { event: (f) => events.push(f.type), status: (s) => states.push(s), resync: () => { resyncs += 1; } }, { bearer: "tok", WebSocketImpl: FakeSocket, location: new URL("http://h.test/"), timers });
  socket.open();
  const first = FakeSocket.all[0];
  assert.deepEqual(first.protocols, ["scribe.v1", "bearer.tok"]);
  first.open();
  first.frame({ type: "delta", seq: 1, text: "a" });
  first.frame({ type: "delta", seq: 2, text: "b" });
  first.frame({ type: "delta", seq: 2, text: "again" });
  assert.deepEqual(events, ["delta", "delta"]);
  assert.equal(socket.seq, 2);
  first.drop();
  assert.equal(timers.run(), 1000);
  const second = FakeSocket.all[1];
  assert.ok(second.url.endsWith("?after=2"));
  second.drop();
  assert.equal(timers.run(), 2000);
  const third = FakeSocket.all[2];
  third.open();
  third.frame({ type: "resync", seq: 40 });
  assert.equal(resyncs, 1);
  assert.equal(socket.seq, 40);
  assert.ok(states.includes("reconnecting") && states.includes("open"));
  assert.equal(socket.send({ type: "cancel" }), true);
  assert.deepEqual(third.sent, [{ type: "cancel" }]);
  third.drop(4401);
  assert.equal(states.at(-1), "unauthorized");
  assert.equal(timers.queue.length, 0);
  socket.close();
});

test("tree socket listens to the account channel, resumes after its last seq and reports resync", () => {
  FakeSocket.all = [];
  const timers = fakeTimers();
  const events = [];
  let resyncs = 0;
  assert.equal(String(treeSocketUrl(new URL("https://h.test/"), 0)), "wss://h.test/api/bots/v1/tree/events");
  assert.equal(String(treeSocketUrl(new URL("http://h.test/"), 7)), "ws://h.test/api/bots/v1/tree/events?after=7");
  const socket = createTreeSocket({ event: (f) => events.push(f.change), resync: () => { resyncs += 1; } }, { WebSocketImpl: FakeSocket, location: new URL("http://h.test/"), timers });
  socket.open();
  const first = FakeSocket.all[0];
  assert.deepEqual(first.protocols, ["scribe.v1"]);
  first.open();
  first.frame({ type: "folders", change: "space_created", seq: 1 });
  first.frame({ type: "folders", change: "space_created", seq: 1 });
  assert.deepEqual(events, ["space_created"]);
  first.drop();
  assert.equal(timers.run(), 1000);
  const second = FakeSocket.all[1];
  assert.ok(second.url.endsWith("?after=1"));
  second.open();
  second.frame({ type: "resync", seq: 9 });
  assert.equal(resyncs, 1);
  socket.close();
});

test("socket resumes from where it attached when the line drops before the first numbered frame", () => {
  FakeSocket.all = [];
  const timers = fakeTimers();
  const socket = createChatSocket("g", {}, { WebSocketImpl: FakeSocket, location: new URL("http://h.test/"), timers });
  socket.open();
  FakeSocket.all[0].open();
  FakeSocket.all[0].frame({ type: "state", resume_from: 0, running: false, queue: [] });
  FakeSocket.all[0].drop();
  timers.run();
  const second = FakeSocket.all[1];
  assert.ok(second.url.endsWith("?after=0"));
  second.open();
  second.frame({ type: "delta", seq: 1, text: "a" });
  second.frame({ type: "state", resume_from: 0, running: true, queue: [] });
  assert.equal(socket.seq, 1, "a later answer does not move the position back");
  socket.close();
});

test("oneShot sends once connected and resolves with the matching frame", async () => {
  FakeSocket.all = [];
  const timers = fakeTimers();
  const promise = oneShot("g", { type: "widget_action", widget: "w", action: "allow" }, (f) => (f.type === "widget_action" ? f : undefined), { WebSocketImpl: FakeSocket, location: new URL("http://h.test/"), timers });
  const socket = FakeSocket.all[0];
  socket.open();
  assert.deepEqual(socket.sent, [{ type: "widget_action", widget: "w", action: "allow" }]);
  socket.frame({ type: "delta", seq: 1, text: "x" });
  socket.frame({ type: "widget_action", seq: 2, widget: "w", ok: true });
  assert.equal((await promise).ok, true);
  assert.equal(socket.readyState, 3);
});

// ---- strings and page ----------------------------------------------------------------------------

test("chat strings: same keys in both languages, same placeholders", () => {
  assert.deepEqual(Object.keys(STRINGS.fr).sort(), Object.keys(STRINGS.en).sort());
  const names = (text) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join();
  for (const key of Object.keys(STRINGS.fr)) assert.equal(names(STRINGS.fr[key]), names(STRINGS.en[key]), key);
});

test("every chat string key used in the chat code exists", () => {
  const files = [`${MODULES}chat.js`, `${MODULES}page-approvals.js`, ...readdirSync(`${MODULES}chat`).filter((f) => f.endsWith(".js")).map((f) => `${MODULES}chat/${f}`)];
  const have = new Set(Object.keys(STRINGS.fr).map((k) => k.replace(/\.(one|other)$/, "")));
  const frame = readFileSync(new URL("../../crates/server/assets/bots/ui/locales/fr.js", import.meta.url), "utf8");
  const missing = [];
  for (const file of files) {
    for (const match of readFileSync(file, "utf8").matchAll(/["'`]((?:chat|approvals)\.[a-z0-9_.]+(?:\$\{\w+\})?[a-z0-9_.]*)["'`]/g)) {
      const key = match[1];
      if (key.includes("${")) {
        for (const state of ["open", "in_progress", "waiting", "needs_you", "needs_review", "done"]) if (!have.has(key.replace("${state}", state))) missing.push(key);
      } else if (!have.has(key) && !frame.includes(`"${key}"`)) missing.push(`${file.split("/").pop()}: ${key}`);
    }
  }
  assert.deepEqual(missing, []);
});

test("approvals are grouped by folder in order of first appearance", () => {
  const groups = groupByFolder([{ space: "b", label: "B" }, { space: "a", label: "A" }, { space: "b", label: "B" }]);
  assert.deepEqual(groups.map((g) => [g.space, g.items.length]), [["b", 2], ["a", 1]]);
});

test("the echo of an action stored in a later message settles a widget of an earlier one, even across pages", () => {
  const newer = [{ id: "5", role: "assistant", text: "", at: 5, events: [{ type: "widget_action", widget: "w", action: "choose", ok: true, values: { value: "a" } }, { type: "delta", text: "continued" }] }];
  const older = [{ id: "3", role: "assistant", text: "", at: 3, events: [{ type: "widget", id: "w", kind: "choices", props: { options: [] } }] }];
  const echoes = new Map();
  fromStored(newer, echoes);
  assert.equal(echoes.get("w").length, 1);
  const [message] = fromStored(older, echoes);
  assert.equal(findWidget(message.items, "w").settled, "choose");
  assert.equal(echoes.has("w"), false);
  const [one, two] = fromStored([...older, ...newer]);
  assert.equal(findWidget(one.items, "w").settled, "choose");
  assert.equal(plainText(two), "continued");
});
