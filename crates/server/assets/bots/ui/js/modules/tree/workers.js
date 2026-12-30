// SPDX-License-Identifier: AGPL-3.0-only
// Disposable bots: temporary workers that a manager bot creates for one task. They show as dotted
// children of their creator while they live (created, running, reported) and vanish once disposed.
// Contract (proposed, see docs/ui/tree.md): `GET autonomy/workers[?creator=<folder>&include=disposed]`
// answers `{ workers: [Worker] }`; `POST autonomy/workers/{id}/stop` asks one to stop.

import { h } from "../../core/dom.js";
import { icon } from "../../icons.js";
import { plainSummary } from "../../core/text.js";
import { WORKER_PREFIX, shorten } from "./model.js";

export const WORKER_STATES = ["created", "running", "reported", "disposed"];
const DOT = { created: "info", running: "busy", reported: "ok", disposed: "" };

export const isLive = (worker) => worker.state !== "disposed";

/** Live workers grouped by creator folder. */
export function groupByCreator(workers) {
  const map = new Map();
  for (const worker of workers.filter(isLive)) {
    if (!map.has(worker.creator)) map.set(worker.creator, []);
    map.get(worker.creator).push(worker);
  }
  return map;
}

/** Seconds as `{ unit, n }` for the phrases `tree.dur.*`. */
export function durationParts(seconds) {
  const s = Math.max(0, Math.round(seconds));
  if (s < 90) return { unit: "s", n: s };
  if (s < 5400) return { unit: "m", n: Math.round(s / 60) };
  return { unit: "h", n: Math.round(s / 3600) };
}

/** Display fields of a worker at time `now` (seconds). Pure, so it is unit tested. */
export function workerInfo(worker, now, fetchedAt = now) {
  const elapsed = Math.max(0, now - fetchedAt);
  const remaining = typeof worker.remaining_seconds === "number" ? Math.max(0, worker.remaining_seconds - elapsed) : null;
  return {
    id: WORKER_PREFIX + worker.id,
    workerId: worker.id,
    kind: "worker",
    creator: worker.creator,
    task: plainSummary(worker.task),
    state: worker.state,
    age: Math.max(0, now - (worker.created_at ?? now)),
    spent: worker.spent ? worker.spent.amount : null,
    spentComplete: worker.spent ? worker.spent.complete !== false : true,
    budget: worker.budget ? worker.budget.amount : null,
    remaining,
    live: isLive(worker),
  };
}

function lines(info, L, money) {
  const age = durationParts(info.age);
  const spend = info.spent === null ? L("tree.worker.spend.none") : info.budget !== null
    ? L(info.spentComplete ? "tree.worker.spend.of" : "tree.worker.spend.of.min", { spent: money(info.spent), budget: money(info.budget) })
    : L(info.spentComplete ? "tree.worker.spend" : "tree.worker.spend.min", { spent: money(info.spent) });
  const left = info.remaining === null ? null : durationParts(info.remaining);
  return {
    stateLabel: L(`tree.worker.state.${info.state}`),
    ageText: L(`tree.dur.age.${age.unit}`, { n: age.n }),
    spend,
    leftText: left ? L(`tree.dur.left.${left.unit}`, { n: left.n }) : null,
  };
}

/** The dotted node of the diagram. */
export function workerElement(info, L, money, on) {
  const text = lines(info, L, money);
  const el = h("div", {
    class: `tnode worker${info.selected ? " sel" : ""}`,
    role: "treeitem",
    id: `tn-${info.domId}`,
    "data-id": info.id,
    tabindex: info.selected ? "0" : "-1",
    "aria-level": String(info.level),
    "aria-posinset": String(info.posinset),
    "aria-setsize": String(info.setsize),
    "aria-label": `${L("tree.worker.label")}. ${info.task}. ${text.stateLabel}. ${text.ageText}. ${text.spend}.${text.leftText ? ` ${text.leftText}.` : ""}`,
  });
  const stop = h("button", { type: "button", class: "tnm", "aria-label": L("tree.worker.stop.named", { task: info.task }), "data-tip": L("tree.worker.stop"), disabled: !info.live || info.state === "reported", onclick: (event) => {
    event.stopPropagation();
    on.stopWorker(info.workerId);
  } }, icon("x"));
  el.append(
    h("div", { class: "tn1" }, icon("bot", "ficon"), h("span", { class: "tname", "data-tip": info.task }, info.task), stop),
    h("div", { class: "tn2" }, h("span", { class: "status" }, h("span", { class: `dot ${DOT[info.state] || ""}`, "aria-hidden": "true" }), text.stateLabel), h("span", { class: "caption" }, text.ageText)),
    h("div", { class: "tn2b" }, h("span", { class: "caption num wrap" }, text.spend)),
    h("div", { class: "tn3" }, h("span", { class: "num" }, text.leftText || ""), h("a", { class: "wlink", href: info.href, tabindex: "-1" }, L("tree.worker.transcript"))),
  );
  return el;
}

/** The row of the Plan. */
export function workerSummary(info, L, money) {
  const text = lines(info, L, money);
  return { ...text, dot: DOT[info.state] || "" };
}

/** The list of the disposable bots of one folder. */
export function openWorkersDialog({ ctx, L, money, folder, getWorkers, stop }) {
  const { ui } = ctx;
  const list = h("div", { class: "tv-workers" });
  const draw = () => {
    const now = Date.now() / 1000;
    const mine = getWorkers().filter((worker) => worker.creator === folder.id);
    if (!mine.length) {
      list.replaceChildren(h("p", { class: "caption" }, L("tree.workers.empty")));
      return;
    }
    list.replaceChildren(ui.boxedList(mine.map((worker) => {
      const info = workerInfo(worker, now);
      const text = lines(info, L, money);
      const href = ctx.router.href({ view: "folder", folder: folder.id, tab: "chat", query: { worker: worker.id } });
      const suffix = [];
      if (info.live && info.state !== "reported") suffix.push(ui.button({ label: L("tree.worker.stop"), size: "sm", onClick: async () => {
        await stop(worker.id);
        draw();
      } }));
      suffix.push(ui.button({ label: L("tree.worker.transcript"), size: "sm", variant: "flat", href }));
      return ui.row({ icon: "bot", title: info.task, subtitle: [text.stateLabel, text.ageText, text.spend, text.leftText].filter(Boolean).join(" · "), suffix, clamp: 3 });
    })));
  };
  draw();
  return ui.openDialog({ title: L("tree.workers.title", { name: shorten(folder.label) }), body: h("div", null, h("p", { class: "caption" }, L("tree.workers.text")), list), wide: true });
}
