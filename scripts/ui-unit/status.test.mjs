// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import {
  DISCARD_RESULT, findBudget, periodView, budgetView, windowOf, level, approvalsIn, stats, segments, workRows,
  suggestions, roadmap, planOf, stepTag, PLAN_PRIORITY, finalGoal, layoutOf, subtreeLabels, hasChildren, clock, durationParts,
  stateNoteOf, notePage,
} from "../../crates/server/assets/bots/ui/js/modules/status/model.js";
import { plainSummary, modelName } from "../../crates/server/assets/bots/ui/js/core/text.js";
import statusStrings from "../../crates/server/assets/bots/ui/js/modules/status/strings.js";
import planStrings from "../../crates/server/assets/bots/ui/js/modules/plan/strings.js";
import { strings as todoStrings } from "../../crates/server/assets/bots/ui/js/modules/todo/strings.js";
import { STRINGS as chatStrings } from "../../crates/server/assets/bots/ui/locales/chat.js";

const T = (id, over = {}) => ({ id, space: "a", title: `t${id}`, state: "open", version: 1, parent: null, claimed_by: null, author: null, result: null, created_at: Number(id), updated_at: Number(id), ...over });

test("windows are the UTC day and the week from Monday", () => {
  const monday = Date.UTC(2026, 11, 28) / 1000; // 2026-12-28 is a Monday
  assert.deepEqual(windowOf("week", monday + 3 * 86400 + 5), { start: monday, end: monday + 7 * 86400 });
  assert.deepEqual(windowOf("day", monday + 100), { start: monday, end: monday + 86400 });
});

test("a period with no limit and no spend is hidden; a limit gives a percent and a pace", () => {
  const monday = Date.UTC(2026, 11, 28) / 1000;
  assert.equal(periodView({ spent_tokens: 0, spent_cost: 0 }, "day", monday + 10), null);
  const half = periodView({ max_tokens: 1000, spent_tokens: 100, spent_cost: 0 }, "day", monday + 43200);
  assert.equal(half.percent, 10);
  assert.deepEqual(half.pace, { holds: true });
  const fast = periodView({ max_tokens: 1000, spent_tokens: 800, spent_cost: 0 }, "day", monday + 43200);
  assert.equal(fast.pace.holds, false);
  assert.equal(fast.pace.in, 10800); // 200 left at 800 per 12 h
  assert.equal(periodView({ max_tokens: 1000, spent_tokens: 1000 }, "day", monday + 43200).pace.in, 0);
  assert.equal(periodView({ max_tokens: 1000, spent_tokens: 5 }, "day", monday + 60).pace, null, "too early for a projection");
  const costOnly = periodView({ max_cost: 4, spent_cost: 1, spent_tokens: 10 }, "week", monday + 86400);
  assert.equal(costOnly.percent, 25);
  assert.equal(level(85, 80), "high");
  assert.equal(level(100, 80), "over");
});

test("the budget of a folder is found in the tree and null when the server says nothing", () => {
  const answer = { budgets: [{ space: "root", pools: {}, children: [{ space: "kid", pools: { day: { max_tokens: 10, spent_tokens: 1 } }, children: [] }] }] };
  assert.equal(findBudget(answer, "kid").space, "kid");
  assert.equal(findBudget(answer, "x"), null);
  assert.equal(budgetView(null, 0), null);
  assert.equal(budgetView({ pools: {}, paused: false }, 0), null);
  assert.equal(budgetView({ pools: {}, paused: true }, 0).paused, true);
});

test("approvals are limited to the subtree and the oldest comes first", () => {
  const list = { approvals: [{ space: "a", at: 5 }, { space: "z", at: 1 }, { space: "b", at: 2 }] };
  assert.deepEqual(approvalsIn(list, new Set(["a", "b"])).map((x) => x.at), [2, 5]);
  assert.deepEqual(approvalsIn(null, new Set(["a"])), []);
});

test("stats and segments ignore discarded suggestions and never invent cells", () => {
  const tickets = [T("1", { state: "done" }), T("2", { state: "in_progress" }), T("3"), T("4", { state: "waiting" }), T("5", { state: "done", result: DISCARD_RESULT })];
  assert.deepEqual(stats(tickets), { working: 1, done: 1, open: 1, waiting: 1, needs_you: 0, needs_review: 0, total: 4 });
  assert.deepEqual(segments({ done: 1, working: 1, open: 1, waiting: 1 }), ["done", "working", "open", "open"]);
  assert.equal(segments({ done: 100, working: 0, open: 100 }).length, 20);
  assert.deepEqual(segments({ done: 0, working: 0, open: 0 }), []);
});

test("work rows: groups, elapsed time from the run, time left only with a wall-clock budget", () => {
  const labels = new Map([["a", "Garden bot"]]);
  const tickets = [T("1", { state: "in_progress", title: "Water" }), T("2", { state: "in_progress", title: "Prune" }), T("3", { state: "needs_you", question: "Which tree?" }), T("4", { state: "done" }), T("5")];
  const out = workRows(tickets, { labels, nowSec: 1000, runs: [{ ticket: "1", started_at: 700 }], workers: [{ ticket: "1", state: "running", started_at: 700, budget: { wall_seconds: 600 } }] });
  const water = out.working.find((r) => r.id === "1");
  assert.equal(water.elapsed, 300);
  assert.equal(water.left, 300);
  assert.equal(water.progress, 0.5);
  const prune = out.working.find((r) => r.id === "2");
  assert.equal(prune.elapsed, null);
  assert.equal(prune.left, null);
  assert.equal(out.waiting[0].question, "Which tree?");
  assert.equal(out.working[0].bot, "Garden bot");
  assert.deepEqual([out.working.length, out.waiting.length, out.todo.length, out.done.length, out.doneAll, out.hidden], [2, 1, 1, 1, 1, 0]);
  const many = workRows(Array.from({ length: 12 }, (_, i) => T(String(i), { state: "in_progress" })), { labels, nowSec: 0 });
  assert.equal(many.working.length, 12, "work in progress is never cut");
  assert.equal(workRows(Array.from({ length: 12 }, (_, i) => T(String(i))), { labels, nowSec: 0 }).hidden, 8);
});

test("the layout follows the role: plan is a team, the others one agent, sub-folders the default", () => {
  const modes = { modes: [{ space: "a", mode: "plan" }, { space: "b", mode: "exec" }, { space: "c", mode: "hybrid" }] };
  assert.equal(layoutOf(modes, "a", { children: [] }), "team", "a plan bot is a manager even without children");
  assert.equal(layoutOf(modes, "b", { children: [{ id: "x" }] }), "agent", "an exec bot with children is still one agent");
  assert.equal(layoutOf(modes, "c", null), "agent");
  assert.equal(layoutOf(null, "z", { children: [{ id: "x" }] }), "team");
  assert.equal(layoutOf({ modes: [] }, "z", { children: [] }), "agent");
});

test("suggestions: open, unclaimed, written by a plan bot, not planned under a goal", () => {
  const tickets = [
    T("1", { author: "bot:boss" }),
    T("2", { author: "bot:worker" }),
    T("3", { author: "person:me" }),
    T("4", { author: "bot:boss", claimed_by: "bot:x" }),
    T("5", { author: "bot:boss", parent: "9" }),
    T("9", { author: "bot:boss", state: "in_progress" }),
    T("6", { author: "bot:boss", state: "done", result: DISCARD_RESULT }),
  ];
  const out = suggestions(tickets, { planSpaces: new Set(["boss"]), goals: [{ plan_ticket: { id: "9" } }] });
  assert.deepEqual(out.map((x) => x.id), ["1"]);
  assert.equal(out[0].by, "boss");
});

test("roadmap: phases are tickets with children, percent from leaves, plan ticket expanded", () => {
  const flat = roadmap([T("1"), T("2")]);
  assert.deepEqual([flat.phases.length, flat.percent], [2, 0], "a step without sub-tasks is a step");
  assert.deepEqual(roadmap([]), { phases: [], finished: 0, percent: null, projects: [] });
  const tickets = [
    T("1", { title: "P1", state: "done" }), T("11", { parent: "1", state: "done" }), T("12", { parent: "1", state: "done" }),
    T("2", { title: "P2" }), T("21", { parent: "2", state: "in_progress" }), T("22", { parent: "2" }),
    T("3", { title: "P3" }), T("31", { parent: "3", state: "needs_you" }),
  ];
  const map = roadmap(tickets);
  assert.deepEqual(map.phases.map((p) => [p.id, p.percent, p.finished, p.current, p.blocked]), [["1", 100, true, false, false], ["2", 0, false, true, false], ["3", 0, false, false, true]]);
  assert.equal(map.finished, 1);
  assert.equal(map.percent, Math.round((2 / 5) * 100));
  const planned = [T("0", { title: "plan" }), T("1", { parent: "0" }), T("11", { parent: "1" }), T("2", { parent: "0" }), T("21", { parent: "2" })];
  assert.deepEqual(roadmap(planned, [{ plan_ticket: { id: "0" } }]).phases.map((p) => p.id), ["1", "2"]);
});

test("roadmap: progress is also counted per project", () => {
  const tickets = [
    T("1", { space: "design" }), T("11", { space: "design", parent: "1", state: "done" }), T("12", { space: "design", parent: "1" }),
    T("2", { space: "build", state: "done" }), T("21", { space: "build", parent: "2", state: "done" }),
  ];
  const map = roadmap(tickets);
  assert.deepEqual(map.projects, [
    { space: "design", steps: 1, finished: 0, total: 2, done: 1, percent: 50 },
    { space: "build", steps: 1, finished: 1, total: 1, done: 1, percent: 100 },
  ]);
  assert.equal(map.percent, 67);
});

test("roadmap: a step shows the same state as the Plan tab", () => {
  const tickets = [
    T("1"), T("11", { parent: "1" }),
    T("2"), T("21", { parent: "2", state: "needs_review" }),
    T("3"), T("31", { parent: "3", state: "in_progress" }), T("32", { parent: "3" }),
    T("4", { state: "needs_you" }), T("41", { parent: "4" }),
    T("5", { state: "done" }), T("51", { parent: "5", state: "done" }),
  ];
  const map = roadmap(tickets);
  assert.deepEqual(map.phases.map((p) => p.shown), [null, "needs_review", "in_progress", "needs_you", null]);
});

test("a ticket state has one word on every screen", () => {
  for (const lang of ["fr", "en"]) {
    for (const state of ["open", "in_progress", "waiting", "needs_you", "needs_review", "done"]) {
      const word = todoStrings[lang][`todo.state.${state}`];
      assert.ok(word, `${lang} ${state}`);
      assert.equal(statusStrings[lang][`live.state.${state}`], word, `status panel ${lang} ${state}`);
      assert.equal(chatStrings[lang][`chat.w.state.${state}`], word, `chat card ${lang} ${state}`);
      if (planStrings[lang][`plan.state.${state}`]) assert.equal(planStrings[lang][`plan.state.${state}`], word, `plan ${lang} ${state}`);
    }
  }
});

test("a step has one chip, for the Plan tab and the status panel: its state, else next, else its count", () => {
  const map = roadmap([
    T("1"), T("11", { parent: "1", state: "done" }), T("12", { parent: "1" }),
    T("2"), T("21", { parent: "2" }),
    T("3", { state: "needs_review" }), T("4"),
  ]);
  assert.deepEqual(map.phases.map(stepTag), [{ kind: "next" }, { kind: "count", done: 0, total: 1 }, { kind: "state", state: "needs_review" }, null]);
  assert.equal(stepTag(map.phases[0].children[1]), null, "a sub-task with nothing to say has no chip");
});

test("summaries lose their Markdown markers and keep their identifiers and patterns", () => {
  assert.equal(plainSummary("**Result**: the `build_all` step is ~~not~~ done, see [the note](https://example.org/a_(b))"), "Result: the build_all step is not done, see the note");
  assert.equal(plainSummary("## Fix *every* page (**urgent**)."), "Fix every page (urgent).");
  assert.equal(plainSummary("Check the **remaining"), "Check the remaining", "a bold marker left open by a shortened text goes too");
  assert.equal(plainSummary("Rename **/*.js and *.css, 2 * 3 * 4, a_b_c"), "Rename **/*.js and *.css, 2 * 3 * 4, a_b_c");
  assert.equal(plainSummary(null), "");
  assert.equal(plainSummary("- [ ] water the plants\n- [x] feed the cat\n> later"), "water the plants feed the cat later");
  assert.equal(plainSummary("- first step - second step"), "first step · second step", "a list flattened to one line");
  assert.equal(plainSummary("Route Lyon - Grenoble ## Stops ```sh"), "Route Lyon - Grenoble Stops sh", "a dash in prose stays");
  assert.equal(plainSummary("| Plant | Water |\n|---|---|\n| Fern | **daily** |"), "Plant · Water · Fern · daily");
  assert.equal(plainSummary("Sizes | Plant | Water | |:--|--:| | Fern | dai…"), "Sizes · Plant · Water · Fern · dai…", "a flattened, shortened table");
  assert.equal(plainSummary("Run `ls | wc -l` first"), "Run ls | wc -l first", "a pipe outside a table stays");
  assert.equal(plainSummary("Garden — - water the plants"), "Garden — water the plants", "a list right after a title");
  assert.equal(plainSummary("Garden — - [ ] water - feed"), "Garden — water · feed");
  assert.equal(plainSummary("Garden — · water · feed"), "Garden — water · feed");
  assert.equal(plainSummary("Garden — water · feed"), "Garden — water · feed");
});

test("the state note of a folder is the newest live note tagged state in that folder itself", () => {
  const answer = { items: [
    { id: "child", space: "a-kid", tags: ["state"], updated_at: 99, status: "active" },
    { id: "other-tag", space: "a", tags: ["todo"], updated_at: 98, status: "active" },
    { id: "old", space: "a", tags: ["state"], updated_at: 10, status: "active" },
    { id: "new", space: "a", tags: ["state", "followed"], updated_at: 20, status: "active" },
    { id: "retired", space: "a", tags: ["state"], updated_at: 30, status: "retired" },
  ] };
  assert.equal(stateNoteOf(answer, "a").id, "new");
  assert.equal(stateNoteOf(answer, "a-kid").id, "child");
  assert.equal(stateNoteOf(answer, "elsewhere"), null);
  assert.equal(stateNoteOf(null, "a"), null);
});

test("a state note page takes its title from the first line and keeps the Markdown body", () => {
  const page = notePage({ title: "Studio state", body: "# Studio state\n\n## Current\n\n- Build\n" });
  assert.equal(page.title, "Studio state");
  assert.equal(page.text, "## Current\n\n- Build\n");
  const cut = notePage({ title: "A very long…", body: "# A very long first line of the state note\nBody" });
  assert.equal(cut.title, "A very long first line of the state note");
  assert.equal(cut.text, "Body");
  const other = notePage({ title: "Server title", body: "# Another title\nBody" });
  assert.equal(other.title, "Server title");
  assert.equal(other.text, "# Another title\nBody");
  assert.deepEqual(notePage({ title: "Empty", body: "" }), { title: "Empty", text: "" });
});

test("model identifiers are shown as names", () => {
  assert.equal(modelName("vendor/sample-4-5-20250101"), "Sample 4.5");
  assert.equal(modelName("sample-v4.1-flash"), "Sample V4.1 Flash");
  assert.equal(modelName("deepseek-chat"), "DeepSeek Chat");
  assert.equal(modelName("local/tiny:8b"), "Tiny:8b");
  assert.equal(modelName(""), "");
  assert.equal(modelName(null), "");
});

test("the final goal is the open goal whose plan ticket is among the tickets", () => {
  const goals = [{ status: "done", text: "old", plan_ticket: { id: "1" } }, { status: "active", text: "Ship it", plan_ticket: { id: "1" } }, { status: "active", text: "other", plan_ticket: { id: "77" }, folders: [] }];
  assert.equal(finalGoal(goals, [T("1")], new Map()), "Ship it");
  assert.equal(finalGoal(goals, [T("5")], new Map()), null);
  assert.equal(finalGoal(null, [], new Map()), null);
});

test("folders and formatting", () => {
  const node = { id: "r", label: "Root", children: [{ id: "k", label: "Kid", children: [] }] };
  assert.deepEqual([...subtreeLabels(node).keys()], ["r", "k"]);
  assert.equal(hasChildren(node), true);
  assert.equal(hasChildren({ id: "k", children: [] }), false);
  assert.equal(clock(437), "7:17");
  assert.equal(clock(3725), "1h02m05s");
  assert.deepEqual(durationParts(7500), { unit: "hm", h: 2, m: 5 });
  assert.equal(durationParts(30).unit, "s");
});

test("the plan is the flagged tickets as a nested tree; done items stay, suggestions and discarded ones do not count", () => {
  const tickets = [
    T("1", { priority: PLAN_PRIORITY, title: "Step" }), T("11", { priority: 1, parent: "1", state: "done" }), T("12", { priority: 1, parent: "1" }), T("121", { priority: 1, parent: "12" }),
    T("2", { priority: 1, state: "done" }), T("9"), T("8", { priority: 1, state: "done", result: DISCARD_RESULT }),
  ];
  const plan = planOf(tickets);
  assert.deepEqual(plan.phases.map((p) => p.id), ["1", "2"], "unflagged and discarded tickets are not in the plan");
  assert.deepEqual(plan.phases[0].children.map((c) => c.id), ["11", "12"]);
  assert.deepEqual(plan.phases[0].children[1].children.map((c) => c.id), ["121"], "nesting goes deeper than two levels");
  assert.equal(plan.phases[1].finished, true, "a done step stays in the plan");
  assert.equal(plan.finished, 1);
  assert.equal(planOf([]).phases.length, 0);
});
