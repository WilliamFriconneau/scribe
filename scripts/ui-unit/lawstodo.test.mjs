// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { countWords, looksDated, arrange, budgetOf, legacyNotes, moved, placed, shortTitle } from "../../crates/server/assets/bots/ui/js/modules/laws/text.js";
import { nativeCard, parseProxy, columnsOf, filterCards, openCount, refusalOf, neighbour, isDate, mondayOf, addDays, planSpan, periodOf } from "../../crates/server/assets/bots/ui/js/modules/todo/model.js";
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

test("ticket periods: dates, cards and timeline spans", () => {
  assert.ok(isDate("2027-01-04") && isDate("2028-02-29"));
  assert.ok(!isDate("2027-02-29") && !isDate("2027-13-01") && !isDate("2027-1-4") && !isDate(null));
  assert.equal(mondayOf("2027-01-02"), "2026-12-28");
  assert.equal(mondayOf("2027-01-04"), "2027-01-04");
  assert.equal(addDays("2027-01-04", 40), "2027-02-13");
  const card = nativeCard({ id: "1", title: "t", state: "open", version: 1, start_date: "2027-01-04", due_date: "2027-01-24" });
  assert.deepEqual(card.startDate, "2027-01-04");
  assert.deepEqual(card.dueDate, "2027-01-24");
  assert.deepEqual(periodOf(card), { start: "2027-01-04", due: "2027-01-24" });
  const bad = nativeCard({ id: "2", title: "t", state: "open", version: 1, start_date: "2027-02-30" });
  assert.equal(bad.startDate, null);
  const span = planSpan(card, "2026-12-28", 42);
  assert.ok(span && Math.abs(span.left - (7 / 42) * 100) < 0.001 && Math.abs(span.width - (21 / 42) * 100) < 0.001 && !span.milestone);
  const milestone = planSpan({ dueDate: "2027-01-07" }, "2026-12-28", 42);
  assert.ok(milestone.milestone && Math.abs(milestone.left - (10 / 42) * 100) < 0.001);
  assert.equal(planSpan({ dueDate: "2027-03-01" }, "2026-12-28", 42), null);
  assert.equal(planSpan({}, "2026-12-28", 42), null);
  // A span crossing the edge is clipped to the window; one outside on the left is null.
  assert.equal(planSpan({ startDate: "2026-12-20", dueDate: "2026-12-27" }, "2026-12-28", 42), null);
  const clipped = planSpan({ startDate: "2026-12-20", dueDate: "2027-01-02" }, "2026-12-28", 42);
  assert.ok(clipped && clipped.left === 0 && Math.abs(clipped.width - (6 / 42) * 100) < 0.001);
});

test("proxy milestones with deadlines place their issues on the timeline", () => {
  const payload = {
    source: { repo: "example-org/example-repo", access: "read" },
    connection: { state: "ok" },
    milestones: [{ title: "v2.1", due_on: "2027-01-15" }, { title: "v2.2" }, "Later"],
    tickets: [
      { number: 1, title: "one", milestone: "v2.1" },
      { number: 2, title: "two", milestone: "v2.2" },
      { number: 3, title: "three", milestone: "v2.1", start_date: "2027-01-04", due_date: "2027-01-10" },
    ],
  };
  const parsed = parseProxy(payload);
  assert.deepEqual(parsed.milestones, ["v2.1", "v2.2", "Later"]);
  assert.equal(parsed.milestoneDue["v2.1"], "2027-01-15");
  assert.equal(parsed.tickets[0].dueDate, "2027-01-15");
  assert.equal(parsed.tickets[0].startDate, null);
  assert.equal(parsed.tickets[1].dueDate, null);
  assert.deepEqual([parsed.tickets[2].startDate, parsed.tickets[2].dueDate], ["2027-01-04", "2027-01-10"]);
  const rw = parseProxy(proxyFixture("rw"));
  assert.ok(Object.keys(rw.milestoneDue).length >= 2);
  assert.ok(rw.tickets.filter((t) => t.source === "git" && t.milestone === "v2.1").every((t) => isDate(t.dueDate)));
});
