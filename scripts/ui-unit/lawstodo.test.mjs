// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { countWords, looksDated, arrange, budgetOf, legacyNotes, moved, placed, shortTitle } from "../../crates/server/assets/bots/ui/js/modules/laws/text.js";
import { nativeCard, parseProxy, columnsOf, filterCards, openCount, refusalOf, neighbour } from "../../crates/server/assets/bots/ui/js/modules/todo/model.js";
import { strings as lawStrings } from "../../crates/server/assets/bots/ui/js/modules/laws/strings.js";
import { strings as todoStrings } from "../../crates/server/assets/bots/ui/js/modules/todo/strings.js";
import { proxyFixture } from "../../crates/server/assets/bots/ui/js/modules/todo/fixtures.js";

test("module strings have the same keys and placeholders in both languages", () => {
  for (const table of [lawStrings, todoStrings]) {
    assert.deepEqual(Object.keys(table.fr).sort(), Object.keys(table.en).sort());
    const names = (text) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join();
    for (const key of Object.keys(table.fr)) assert.equal(names(table.fr[key]), names(table.en[key]), key);
  }
});

test("words and the date heuristic", () => {
  assert.equal(countWords("  a  b\nc "), 3);
  assert.equal(countWords(""), 0);
  assert.ok(looksDated("Appeler avant le 15 mars"));
  assert.ok(looksDated("Order seeds by the 3rd"));
  assert.ok(looksDated("Une fois suffit"));
  assert.ok(!looksDated("Réponds toujours en français"));
  assert.equal(shortTitle("x".repeat(300), 50).length, 50);
});

test("arrange puts the general folder first and splits own, linked and inherited", () => {
  const e = (id, owner, via, order = 0, included = true) => ({ id, owner, via, order, included });
  const chain = [{ space: "gen" }, { space: "root" }, { space: "leaf" }];
  const list = [e("1", "root", "inherited"), e("2", "gen", "inherited"), e("3", "leaf", "own", 2), e("4", "leaf", "own", 1), e("5", "other", "linked"), e("6", "root", "inherited", 0, false), e("7", "child", "child", 2), e("8", "child", "child", 1)];
  const out = arrange(list, { chain, general: "gen", space: "leaf" });
  assert.deepEqual(out.own.map((x) => x.id), ["4", "3"]);
  assert.deepEqual(out.linked.map((x) => x.id), ["5"]);
  assert.equal(out.general.owner, "gen");
  assert.deepEqual(out.groups.map((g) => g.owner), ["root"]);
  assert.deepEqual(out.children.map((g) => g.owner), ["child"]);
  assert.deepEqual(out.children[0].items.map((x) => x.id), ["8", "7"]);
  assert.deepEqual(out.omitted.map((x) => x.id), ["6"]);
});

test("budget, legacy dedupe, ordering", () => {
  const b = budgetOf({ laws: { budget: 6000, tokens: 300, full_tokens: 400, entries: 10, omitted: 2 } });
  assert.deepEqual([b.lines, b.tokens, b.budget, b.over], [8, 300, 6000, true]);
  assert.equal(legacyNotes({ legacy: [{ note_id: "a" }], todo: [{ note_id: "a" }, { note_id: "b" }] }).length, 2);
  assert.deepEqual(moved(["a", "b", "c"], "c", -1), ["a", "c", "b"]);
  assert.deepEqual(moved(["a", "b"], "a", -1), ["a", "b"]);
  assert.deepEqual(placed(["a", "b", "c"], "a", 2), ["b", "c", "a"]);
});

test("native cards: blocked reason from the question or the waited tickets", () => {
  const waiting = nativeCard({ id: "1", title: "t", state: "waiting", version: 2, waiting_on: [{ title: "A" }, { title: "B" }] });
  assert.equal(waiting.blocked, "A · B");
  const asked = nativeCard({ id: "2", title: "t", state: "needs_you", question: "Which?", version: 1 });
  assert.equal(asked.blocked, "Which?");
  assert.equal(nativeCard({ id: "3", title: "t", state: "open", version: 0 }).blocked, null);
});

test("columns and filters", () => {
  const cards = [{ column: "open", state: "open", title: "Alpha" }, { column: "done", state: "done", title: "Beta" }];
  assert.equal(columnsOf(cards, "native").length, 5);
  assert.equal(columnsOf(cards, "native", { includeDone: true }).length, 6);
  assert.equal(filterCards(cards, {}).length, 1);
  assert.equal(filterCards(cards, { includeDone: true, text: "bet" }).length, 1);
  assert.equal(openCount(cards), 1);
  assert.equal(neighbour([{ key: "a" }, { key: "b" }], "a", 1), "b");
  assert.equal(neighbour([{ key: "a" }, { key: "b" }], "b", 1), null);
});

test("proxy contract: fixtures parse, unknown connection states degrade, hostile data is kept", () => {
  const rw = parseProxy(proxyFixture("rw"));
  assert.ok(rw.writable && rw.tickets.length === 24);
  assert.ok(rw.tickets.some((t) => t.title.length === 300));
  assert.equal(parseProxy(proxyFixture("ro")).writable, false);
  assert.equal(parseProxy(proxyFixture("failing")).writable, false);
  assert.equal(parseProxy({ connection: { state: "weird" } }).connection.state, "missing");
  assert.throws(() => parseProxy(null));
  const milestone = columnsOf(rw.tickets, "milestone", { milestones: rw.milestones });
  assert.equal(milestone[milestone.length - 1].key, "");
  assert.equal(columnsOf(rw.tickets, "priority").length, 4);
  assert.equal(parseProxy({ source: {}, connection: { state: "ok" }, tickets: [{ number: 1, title: "x", labels: ["priority:P2"], url: "javascript:alert(1)" }] }).tickets[0].priority, "P2");
  assert.equal(parseProxy({ source: {}, connection: { state: "ok" }, tickets: [{ number: 1, title: "x", url: "javascript:alert(1)" }] }).tickets[0].url, null);
});

test("refusals map to messages", () => {
  assert.equal(refusalOf({ code: "stale_version" }).key, "todo.err.stale");
  assert.equal(refusalOf({ code: "held", detail: { holder: "bot:home" } }).params.name, "home");
  assert.equal(refusalOf({ offline: true }).key, "todo.err.offline");
});
