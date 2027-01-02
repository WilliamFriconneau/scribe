// SPDX-License-Identifier: AGPL-3.0-only
// The live status panel. Each section is drawn only when the server gave the data for it.
// Sources: tickets (`spaces/{id}/tickets`, the whole subtree), `autonomy/budgets`, `autonomy/workers`,
// `autonomy/status` (live runs), `autonomy/modes`, `autonomy/goals`, `approvals`, `spaces/{id}/roles`.
// The approval banner answers nothing: its summary is cut to two lines, so it leads to the approvals
// page, which shows the whole request.

import { whyFailed } from "../../core/errors.js";
import strings from "./strings.js";
import { icon } from "../../icons.js";
import { plainSummary, longDate } from "../../core/text.js";
import { renderText } from "../chat/message.js";
import {
  DISCARD_RESULT, subtreeLabels, findBudget, budgetView, level, approvalsIn, stats, segments, workRows,
  suggestions, planOf, stepTag, finalGoal, clock, durationParts, counted, layoutOf, stateNoteOf, notePage,
} from "./model.js";

const POLL_MS = 8000;

export async function mountStatus(container, ctx) {
  ctx.i18n.add(strings);
  ctx.useStyle(new URL("./status.css", import.meta.url));
  const { ui } = ctx;
  const { h } = ui;
  const L = (key, params) => ctx.t(key, params);
  const root = h("div", { class: "module-root live" });
  container.append(root);
  root.append(ui.skeleton({ rows: 4, label: L("live.loading") }));

  const folder = ctx.folder;
  const labels = subtreeLabels(folder.node);
  const ids = new Set(labels.keys());
  const roleCache = new Map();
  const busy = new Set(); // suggestion ids being answered
  const failed = new Map(); // same keys to an error text
  let data = null;
  let timer = 0;
  let loading = false;

  const soft = (promise) => promise.catch((error) => {
    if (error?.name === "AbortError") throw error;
    return null;
  });
  const get = (path) => soft(ctx.api.get(path, { signal: ctx.signal }));

  const money = (value) => ctx.i18n.number(value, { style: "currency", currency: "EUR", maximumFractionDigits: value < 10 ? 2 : 0 });
  const compact = (value) => ctx.i18n.number(value, { notation: "compact", maximumFractionDigits: 1 });
  const duration = (seconds) => {
    const p = durationParts(seconds);
    return L(`live.dur.${p.unit}`, p);
  };

  async function rolesOf(spaces) {
    await Promise.all(spaces.filter((space) => !roleCache.has(space)).map(async (space) => {
      const answer = await get(`spaces/${encodeURIComponent(space)}/roles`);
      roleCache.set(space, answer?.roles?.[0]?.label || null);
    }));
  }

  async function load() {
    if (loading) return;
    loading = true;
    try {
      const [tickets, budgets, workers, auto, modes, goals, approvals, notes] = await Promise.all([
        ctx.api.tickets(folder.id, true, { signal: ctx.signal }),
        get("autonomy/budgets"),
        get("autonomy/workers"),
        get("autonomy/status"),
        get("autonomy/modes"),
        get("autonomy/goals"),
        get("approvals"),
        get(`spaces/${encodeURIComponent(folder.id)}/notes?tags=state&limit=200`),
      ]);
      const stateSummary = stateNoteOf(notes, folder.id);
      const stateAnswer = stateSummary
        ? await get(`spaces/${encodeURIComponent(folder.id)}/notes/${encodeURIComponent(stateSummary.id)}`)
        : null;
      const stateNote = stateAnswer?.note ?? null;
      const list = Array.isArray(tickets?.tickets) ? tickets.tickets : [];
      data = {
        tickets: list,
        budget: budgetView(findBudget(budgets, folder.id), Math.floor(Date.now() / 1000)),
        workers: workers?.workers || [],
        runs: auto?.running || [],
        planSpaces: new Set((modes?.modes || []).filter((row) => row.mode === "plan").map((row) => row.space)),
        goals: goals?.goals || [],
        layout: layoutOf(modes, folder.id, folder.node),
        approvals: approvalsIn(approvals, ids),
        state: stateNote?.body !== undefined ? stateNote : null,
        failed: false,
      };
      const groups = workRows(list, { labels, runs: data.runs, workers: data.workers, nowSec: Math.floor(Date.now() / 1000), doneLimit: 50 });
      const rows = [...groups.working, ...groups.waiting];
      await rolesOf([...new Set(rows.map((row) => row.space))].slice(0, 8));
    } catch (error) {
      if (error?.name === "AbortError") return;
      data = data ? { ...data, failed: true, error } : { failed: true, error };
    } finally {
      loading = false;
    }
    if (!ctx.signal.aborted) draw();
  }

  // ---- sections --------------------------------------------------------------------------------

  const section = (id, title, ...body) => h("section", { class: "live-sec", "aria-labelledby": `live-${id}` }, h("h3", { id: `live-${id}`, class: "live-h" }, title), ...body);

  function bar(percent, kind, label) {
    return h("div", { class: `live-bar ${kind}`, role: "meter", "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": String(Math.min(100, percent)), "aria-label": label }, h("i", { style: { width: `${Math.min(100, percent)}%` } }));
  }

  function budgetPeriod(view) {
    const label = L(`live.budget.${view.period}`);
    const parts = [];
    const spentText = view.maxTokens ? L("live.budget.of.tokens", { spent: compact(view.spentTokens), max: compact(view.maxTokens) })
      : view.maxCost ? L("live.budget.of.cost", { spent: money(view.spentCost), max: money(view.maxCost) })
        : view.spentTokens ? L("live.budget.spent.tokens", { spent: compact(view.spentTokens) }) : L("live.budget.spent.cost", { spent: money(view.spentCost) });
    const kind = level(view.percent, view.soft);
    parts.push(h("div", { class: "live-line" }, h("strong", null, label), h("span", { class: "live-dim" }, L("live.budget.reset", { time: duration(view.resetIn) })), view.percent !== null ? h("span", { class: `live-pct ${kind}` }, `${view.percent} %`) : null));
    if (view.percent !== null) parts.push(bar(view.percent, kind, L("live.budget.aria", { label, percent: view.percent })));
    parts.push(h("div", { class: "live-dim live-small" }, spentText, view.maxTokens && view.maxCost ? ` · ${L("live.budget.of.cost", { spent: money(view.spentCost), max: money(view.maxCost) })}` : null));
    if (view.pace) {
      const text = view.pace.holds ? L("live.budget.holds") : view.pace.in === 0 ? L("live.budget.over") : L("live.budget.runs.out", { time: duration(view.pace.in) });
      parts.push(h("div", { class: `live-pace ${view.pace.holds ? "ok" : "warn"}` }, h("span", { class: `dot ${view.pace.holds ? "ok" : "warn"}`, "aria-hidden": "true" }), text));
    }
    if (!view.costComplete && view.maxCost !== null || (!view.costComplete && !view.maxTokens && view.spentCost)) parts.push(h("div", { class: "live-dim live-small" }, L("live.budget.estimate")));
    return h("div", { class: "live-period" }, ...parts);
  }

  function budgets() {
    const view = data.budget;
    if (!view) return null;
    const flags = [view.paused ? ui.status({ kind: "warn", label: L("live.budget.paused") }) : null, view.slow ? ui.status({ kind: "info", label: L("live.budget.slow") }) : null];
    return section("budget", L("live.budget.title"), h("p", { class: "live-dim live-small live-scope" }, L("live.budget.scope")), ...flags, view.day ? budgetPeriod(view.day) : null, view.week ? budgetPeriod(view.week) : null);
  }

  /** The state note kept by the folder bot (tag `state`): headings, lists and tables as a chat reply. */
  function stateSection() {
    const note = data.state;
    if (!note) return null;
    const page = notePage(note);
    const updated = new Date(note.updated_at * 1000);
    return h("section", { class: "live-sec live-state", "aria-labelledby": "live-state" },
      h("header", { class: "live-state-head" },
        h("h2", { id: "live-state", class: "live-state-title wrap" }, page.title || L("live.state.untitled")),
        h("time", { class: "live-dim live-small", datetime: updated.toISOString() }, L("live.state.updated", { date: longDate(note.updated_at, ctx.i18n.lang) }))),
      page.text.trim() ? h("div", { class: "live-page" }, renderText(page.text, { headingOffset: 1 })) : null);
  }

  function approvalBanner() {
    const [first, ...others] = data.approvals;
    if (!first) return null;
    const summary = first.widget?.props?.summary;
    return h("section", { class: "live-approval", "aria-label": L("live.approval.title", { bot: first.label }) },
      h("div", { class: "live-approval-text" },
        h("strong", null, L("live.approval.title", { bot: first.label })),
        summary ? h("span", { class: "live-dim clamp-2" }, plainSummary(summary)) : null,
        others.length ? h("a", { class: "live-link", href: "#/approvals" }, L("live.approval.more", { n: others.length })) : null),
      h("div", { class: "live-approval-actions" },
        ui.button({ label: L("live.approval.review"), variant: "suggested", href: "#/approvals" })));
  }

  function work() {
    const counts = stats(data.tickets);
    if (!counts.total) return null;
    const team = data.layout === "team";
    const cells = segments(counts);
    const groups = workRows(data.tickets, { labels, runs: data.runs, workers: data.workers, nowSec: Math.floor(Date.now() / 1000), doneLimit: team ? 3 : 50, todoLimit: team ? 3 : 5 });
    const progress = h("div", { class: "live-segs", role: "img", "aria-label": L("live.work.progress", { done: counts.done, total: counts.total }) }, ...cells.map((kind) => h("i", { class: kind })));
    const done = team
      ? groups.done.map((row) => line(row, true))
      : groups.doneAll ? [h("li", null, h("details", { class: "live-finished" }, h("summary", null, L("live.work.steps.done.show", { n: groups.doneAll })), h("ul", { class: "live-rows", "aria-label": L("live.work.steps.done", { n: groups.doneAll }) }, ...groups.done.map((row) => line(row, false)))))] : [];
    const items = [...done, ...groups.working.map((row) => card(row, team)), ...groups.waiting.map((row) => card(row, team)), ...groups.todo.map((row) => line(row, team))];
    return h("section", { class: `live-sec live-work ${team ? "team" : "agent"}`, "aria-labelledby": "live-work" },
      h("h3", { id: "live-work", class: "live-h" }, L(team ? "live.work.title" : "live.work.title.agent")),
      h("p", { class: "live-summary num" }, [["in_progress", counts.working], ["done", counts.done], ["open", counts.open], ["waiting", counts.waiting], ["needs_you", counts.needs_you], ["needs_review", counts.needs_review]]
        .filter(([, n]) => n).map(([state, n]) => L(`live.work.n.${state}`, { n })).join(" · ")),
      progress,
      h("ul", { class: "live-rows", "aria-label": L("live.work.list") }, ...items),
      groups.hidden ? h("a", { class: "live-link", href: ctx.router.href({ view: "folder", folder: folder.id, tab: "todo" }) }, L("live.work.more", { n: groups.hidden })) : null);
  }

  /** A compact line: a done step (check) or a step to come (hollow circle). */
  function line(row, withBot) {
    const done = row.kind === "done";
    return h("li", { class: `live-line-row ${row.kind}` },
      h("span", { class: `live-step ${done ? "done" : ""}`, "aria-hidden": "true" }, done ? icon("check") : ""),
      h("span", { class: "live-step-title wrap" }, row.doing),
      withBot ? h("span", { class: "live-dim live-small live-step-bot" }, row.bot) : null,
      h("span", { class: "sr-only" }, L(`live.state.${row.state}`)));
  }

  /** A step at work or waiting: the bot (team layout), its role, what it does, the time, the state. */
  function card(row, withBot) {
    const role = roleCache.get(row.space);
    const dot = row.kind === "working" ? "busy" : "warn";
    return h("li", { class: `live-row ${row.kind}` },
      h("div", { class: "live-row-head" },
        withBot ? h("span", { class: "live-bot" }, row.bot) : null,
        withBot && role ? h("span", { class: "live-role", "data-tip": L("live.work.role", { role }) }, role) : null,
        !withBot && role ? h("span", { class: "live-role" }, role) : null,
        row.elapsed !== null ? h("span", { class: "live-clock num" }, clock(row.elapsed)) : null),
      h("div", { class: "live-doing wrap" }, row.doing),
      row.question ? h("div", { class: "live-dim live-small wrap" }, row.question) : null,
      h("div", { class: "live-row-foot" },
        ui.status({ kind: dot, label: L(`live.state.${row.state}`) }),
        row.left !== null ? h("span", { class: "live-dim live-small" }, L("live.work.left", { time: duration(row.left) })) : null),
      row.progress !== null ? bar(Math.round(row.progress * 100), "ok", `${row.bot}: ${Math.round(row.progress * 100)} %`) : null);
  }

  async function discard(item) {
    busy.add(item.id);
    failed.delete(item.id);
    draw();
    try {
      await ctx.api.post(`spaces/${encodeURIComponent(item.space)}/tickets/${encodeURIComponent(item.id)}/transition`, { state: "done", expected_version: item.version, result: DISCARD_RESULT }, { signal: ctx.signal });
    } catch (error) {
      if (error?.name === "AbortError") return;
      failed.set(item.id, L("live.sug.failed"));
    }
    busy.delete(item.id);
    await load();
  }

  function suggestionsSection() {
    const list = suggestions(data.tickets, { planSpaces: data.planSpaces, goals: data.goals });
    if (!list.length) return null;
    return section("sug", L("live.sug.title"), h("ul", { class: "live-sugs" }, ...list.map((item) => h("li", { class: "live-sug" },
      h("div", { class: "live-sug-text" },
        h("span", { class: "wrap" }, item.title),
        h("span", { class: "live-dim live-small wrap" }, `${L("live.sug.by", { bot: labels.get(item.by) || item.by })} · ${labels.get(item.space) || item.space}`),
        failed.get(item.id) ? h("span", { class: "live-err", role: "alert" }, failed.get(item.id)) : null),
      ui.button({ label: L("live.sug.discard"), size: "sm", ariaLabel: L("live.sug.discard.aria", { title: item.title }), pending: busy.has(item.id), disabled: busy.has(item.id), onClick: () => discard(item) })))));
  }

  /** The compact plan: current and waiting phase, percent, final goal. Reads the same object as the Todo hierarchy view. */
  function roadmapSection() {
    const map = planOf(data.tickets);
    const team = data.layout === "team";
    if (!map.phases.length && !team) return null;
    const open = ctx.router.href({ view: "folder", folder: folder.id, tab: "todo", query: { view: "hierarchy" } });
    if (!map.phases.length) return section("road", L("live.road.title"), h("p", { class: "live-dim" }, L("live.road.empty")), h("a", { class: "live-link", href: open }, L("live.road.open")));
    const goal = finalGoal(data.goals, counted(data.tickets), labels);
    const finished = map.phases.filter((phase) => phase.finished);
    const rest = map.phases.filter((phase) => !phase.finished);
    const projects = map.projects || [];
    const multiProject = projects.length > 1;
    const projectName = (space) => labels.get(space) || space;
    const projectLink = (space) => h("a", { class: "live-phase-project", href: ctx.router.href({ view: "folder", folder: space, tab: "chat" }) }, projectName(space));
    const item = (phase) => {
      const chip = stepTag(phase);
      const tag = chip?.kind === "state" ? h("span", { class: `live-tag ${chip.state === "in_progress" ? "cur" : "wait"}` }, L(`live.state.${chip.state}`))
        : chip?.kind === "next" ? h("span", { class: "live-tag cur" }, L("live.road.next"))
          : chip ? h("span", { class: "live-tag num" }, L("live.road.of", chip)) : null;
      return h("li", { class: `live-phase${phase.current ? " current" : ""}${phase.finished ? " done" : ""}`, ...(phase.current ? { "aria-current": "step" } : {}) },
        h("span", { class: "live-mark", "aria-hidden": "true" }, ""),
        h("div", { class: "live-phase-body" },
          h("span", { class: "live-phase-title wrap" }, phase.title),
          multiProject ? projectLink(phase.space) : null),
        tag);
    };
    const perProject = multiProject ? h("div", { class: "live-road-projects" },
      h("span", { class: "live-dim live-small" }, L("live.road.projects")),
      h("ul", { class: "live-road-project-list", "aria-label": L("live.road.projects") }, ...projects.map((project) => {
        const name = projectName(project.space);
        const percent = project.percent ?? 0;
        return h("li", { class: "live-road-project" },
          h("div", { class: "live-line" },
            projectLink(project.space),
            h("span", { class: "live-dim num" }, L("live.road.summary", { done: project.finished, n: project.steps })),
            h("span", { class: "live-pct ok num" }, L("live.road.percent", { percent }))),
          bar(percent, "ok", L("live.road.project", { project: name, percent })));
      }))) : null;
    return section("road", L("live.road.title"),
      h("div", { class: "live-line" }, h("span", { class: "live-dim num" }, L("live.road.summary", { done: map.finished, n: map.phases.length })), h("span", { class: "live-pct ok num" }, L("live.road.percent", { percent: map.percent }))),
      bar(map.percent, "ok", L("live.road.percent", { percent: map.percent })),
      perProject,
      finished.length ? h("details", { class: "live-finished" }, h("summary", null, L("live.road.finished.show", { n: finished.length })), h("ol", { class: "live-phases" }, ...finished.map(item))) : null,
      h("ol", { class: "live-phases" }, ...rest.map(item)),
      goal ? h("div", { class: "live-goal" }, h("span", { class: "live-dim live-small" }, L("live.road.goal")), h("span", null, goal)) : null,
      h("a", { class: "live-link", href: open }, L("live.road.open")));
  }

  function draw() {
    if (!data) return;
    const focus = document.activeElement;
    const keep = focus && root.contains(focus) ? focus.getAttribute("aria-label") || focus.textContent : null;
    if (data.failed && !data.tickets) {
      root.replaceChildren(ui.statusPage({ icon: data.error.offline ? "offline" : "warn", title: L("live.error.title"), text: whyFailed(data.error, L("live.error.text"), L("err.failed")), action: { label: L("a.retry"), onClick: () => { load(); } } }));
      return;
    }
    const parts = [stateSection(), approvalBanner(), budgets(), work(), suggestionsSection()].filter(Boolean);
    const road = roadmapSection();
    // A folder with nothing but an empty roadmap says what this panel is for.
    if (!parts.length && road && !planOf(data.tickets).phases.length) parts.push(ui.statusPage({ icon: "chart", title: L("live.empty.title"), text: L("live.empty.text"), compact: true }));
    if (road) parts.push(road);
    ctx.setBadge(data.approvals.length);
    if (!parts.length) {
      root.replaceChildren(ui.statusPage({ icon: "chart", title: L("live.empty.title"), text: L("live.empty.text") }));
      return;
    }
    root.replaceChildren(...parts);
    if (keep) {
      const again = [...root.querySelectorAll("button,a")].find((el) => (el.getAttribute("aria-label") || el.textContent) === keep);
      again?.focus({ preventScroll: true });
    }
  }

  const tick = () => {
    timer = setTimeout(async () => {
      if (document.visibilityState === "visible") await load();
      if (!ctx.signal.aborted) tick();
    }, POLL_MS);
  };
  ctx.signal.addEventListener("abort", () => clearTimeout(timer));
  await load();
  tick();
  return () => clearTimeout(timer);
}
