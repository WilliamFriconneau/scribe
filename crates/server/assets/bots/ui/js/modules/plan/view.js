// SPDX-License-Identifier: AGPL-3.0-only
// The Plan tab: the permanent plan of a folder. Items are native tickets that carry a priority (so they are on the shared todo of
// the domain that every bot reads in its instructions); a sub-task is a ticket with a parent. Nothing is removed when it is done.
// Add a step, add a sub-task at any level, check and uncheck. Reordering is not offered: the server has no ordering of siblings.

import { whyFailed } from "../../core/errors.js";
import strings from "./strings.js";
import { icon } from "../../icons.js";
import { planOf, stepTag, PLAN_PRIORITY } from "../status/model.js";
import { plainSummary } from "../../core/text.js";

const POLL_MS = 8000;

export async function mountPlan(container, ctx) {
  ctx.i18n.add(strings);
  ctx.useStyle(new URL("../status/status.css", import.meta.url));
  ctx.useStyle(new URL("./plan.css", import.meta.url));
  const { ui } = ctx;
  const { h } = ui;
  const L = (key, params) => ctx.t(key, params);
  const folder = ctx.folder;
  const root = h("div", { class: "module-root plan" });
  container.append(root);
  root.append(ui.skeleton({ rows: 4, label: L("plan.loading") }));

  let tickets = null;
  let failedLoad = null; // the error of the last load, if it failed
  let timer = 0;
  let loading = false;
  const openFor = new Set(); // ids whose add-sub-task form is open
  const drafts = new Map(); // form key to its text
  const errors = new Map(); // item id (or "step") to an error text
  const busy = new Set();
  let refocus = null;

  async function load() {
    if (loading) return;
    loading = true;
    try {
      const answer = await ctx.api.tickets(folder.id, true, { signal: ctx.signal });
      tickets = Array.isArray(answer?.tickets) ? answer.tickets : [];
      failedLoad = null;
    } catch (error) {
      if (error?.name === "AbortError") return;
      failedLoad = error;
    } finally {
      loading = false;
    }
    if (ctx.signal.aborted) return;
    // A person typing is never interrupted by a refresh: the new data waits for the next draw.
    if (root.contains(document.activeElement) && document.activeElement.matches("input")) return;
    draw();
  }

  async function create(title, { parent = null, space = null, key }) {
    const text = title.trim();
    if (!text) return;
    busy.add(key);
    errors.delete(key);
    draw();
    try {
      await ctx.api.post(`spaces/${encodeURIComponent(folder.id)}/tickets`, { title: text, priority: PLAN_PRIORITY, ...(parent ? { parent, space } : {}) }, { signal: ctx.signal });
      drafts.delete(key);
      if (parent) openFor.delete(parent);
      refocus = key === "step" ? "step" : null;
    } catch (error) {
      if (error?.name === "AbortError") return;
      errors.set(key, L("plan.add.failed"));
    }
    busy.delete(key);
    await load();
    draw();
  }

  async function toggle(item) {
    const key = `check:${item.id}`;
    busy.add(key);
    errors.delete(item.id);
    draw();
    const to = item.state === "done" ? "open" : "done";
    try {
      await ctx.api.post(`spaces/${encodeURIComponent(item.space)}/tickets/${encodeURIComponent(item.id)}/transition`, { state: to, expected_version: item.version }, { signal: ctx.signal });
    } catch (error) {
      if (error?.name === "AbortError") return;
      errors.set(item.id, error?.code === "close_guard" ? L("plan.check.blocked") : L("plan.check.failed"));
    }
    busy.delete(key);
    await load();
    draw();
  }

  function form({ key, label, onSubmit, onCancel, submitLabel }) {
    const input = h("input", { type: "text", class: "entry", "aria-label": label, placeholder: label, maxlength: "240", autocomplete: "off", "data-key": key, value: drafts.get(key) || "" });
    input.value = drafts.get(key) || "";
    input.addEventListener("input", () => drafts.set(key, input.value));
    const submit = () => onSubmit(input.value);
    input.addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        submit();
      } else if (event.key === "Escape" && onCancel) {
        event.preventDefault();
        onCancel();
      }
    });
    return h("form", { class: "plan-form", onsubmit: (event) => { event.preventDefault(); submit(); } },
      input,
      ui.button({ label: submitLabel, variant: "suggested", size: "sm", type: "submit", pending: busy.has(key), disabled: busy.has(key) }),
      onCancel ? ui.button({ label: L("plan.add.cancel"), variant: "flat", size: "sm", onClick: onCancel }) : null,
      errors.get(key) ? h("span", { class: "live-err", role: "alert" }, errors.get(key)) : null);
  }

  function mark(item) {
    const done = item.state === "done";
    const pending = busy.has(`check:${item.id}`);
    const box = h("button", { type: "button", class: `plan-check${done ? " done" : ""}`, role: "checkbox", "aria-checked": String(done), "aria-label": L("plan.check.aria", { title: item.title }), disabled: pending, onclick: () => toggle(item) }, done ? icon("check") : "");
    return box;
  }

  // The same chip as the status panel.
  function stepChip(item) {
    const chip = stepTag(item);
    if (!chip) return null;
    if (chip.kind === "state") return h("span", { class: `live-tag ${chip.state === "in_progress" ? "cur" : "wait"}` }, L(`plan.state.${chip.state}`));
    if (chip.kind === "next") return h("span", { class: "live-tag cur" }, L("plan.next"));
    return h("span", { class: "live-tag num" }, L("plan.sub.count", chip));
  }

  function node(item, depth) {
    const adding = openFor.has(item.id);
    const kids = item.children.length
      ? h("ul", { class: "plan-list nested", "aria-label": L("plan.subs", { title: item.title }) }, ...item.children.map((child) => node(child, depth + 1)))
      : null;
    const addKey = `sub:${item.id}`;
    return h("li", { class: `plan-item${item.state === "done" ? " done" : ""}`, "data-id": item.id },
      h("div", { class: "plan-row" },
        mark(item),
        h("span", { class: "plan-title", "data-tip": plainSummary(item.title) }, plainSummary(item.title)),
        stepChip(item),
        ui.iconButton({ icon: "plus", label: L("plan.add.sub.aria", { title: item.title }), ariaExpanded: String(adding), onClick: () => { adding ? openFor.delete(item.id) : openFor.add(item.id); refocus = adding ? null : addKey; draw(); } })),
      errors.get(item.id) ? h("div", { class: "live-err plan-note", role: "alert" }, errors.get(item.id)) : null,
      kids,
      adding ? form({ key: addKey, label: L("plan.add.sub.label", { title: item.title }), submitLabel: L("plan.add.submit"), onSubmit: (text) => create(text, { parent: item.id, space: item.space, key: addKey }), onCancel: () => { openFor.delete(item.id); draw(); } }) : null);
  }

  function draw() {
    if (tickets === null) {
      if (failedLoad) root.replaceChildren(ui.statusPage({ icon: failedLoad.offline ? "offline" : "warn", title: L("plan.error.title"), text: whyFailed(failedLoad, L("plan.error.text"), L("err.failed")), action: { label: L("a.retry"), onClick: () => { load(); } } }));
      return;
    }
    const plan = planOf(tickets);
    const open = plan.phases.filter((step) => !step.finished);
    const finished = plan.phases.filter((step) => step.finished);
    const head = h("header", { class: "plan-head" },
      h("h3", { class: "live-h" }, L("plan.title")),
      h("p", { class: "live-dim live-small" }, L("plan.sub")),
      plan.phases.length ? h("p", { class: "live-summary num" }, L("plan.summary", { done: plan.finished, n: plan.phases.length, percent: plan.percent })) : null,
      plan.percent !== null ? h("div", { class: "live-bar ok", role: "meter", "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": String(plan.percent), "aria-label": L("plan.summary", { done: plan.finished, n: plan.phases.length, percent: plan.percent }) }, h("i", { style: { width: `${plan.percent}%` } })) : null);
    const body = plan.phases.length
      ? [
        open.length ? h("ul", { class: "plan-list", "aria-label": L("plan.list") }, ...open.map((step) => node(step, 0))) : null,
        finished.length ? h("details", { class: "live-finished" }, h("summary", null, L("plan.finished.show", { n: finished.length })), h("ul", { class: "plan-list", "aria-label": L("plan.finished", { n: finished.length }) }, ...finished.map((step) => node(step, 0)))) : null,
      ].filter(Boolean) // replaceChildren would write a null as the text "null"
      : [ui.statusPage({ icon: "list", title: L("plan.empty.title"), text: L("plan.empty.text"), compact: true })];
    root.replaceChildren(head, ...body, h("div", { class: "plan-add" }, h("h4", { class: "sr-only" }, L("plan.add.step")), form({ key: "step", label: L("plan.add.step.label"), submitLabel: L("plan.add.step"), onSubmit: (text) => create(text, { key: "step" }) })));
    if (refocus) {
      root.querySelector(`input[data-key="${refocus}"]`)?.focus({ preventScroll: true });
      refocus = null;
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
  draw();
  tick();
  return () => clearTimeout(timer);
}
