// SPDX-License-Identifier: AGPL-3.0-only
// Budgets of the tree: each folder has a pool (spent and allocated, today and this week) inside the
// pool of its parent, up to the account caps at the root. Contract (proposed, see docs/ui/tree.md):
//   GET  autonomy/budgets                  { root, pools: { <folder>: Pool } }
//   POST autonomy/budgets/allocate         { parent, shares: { <child>: percent } }
//   POST autonomy/budgets/{folder}/pace    { pace: "go" | "slow" | "stop" }
// Pool: { allocated: { day, week }, spent: { day: { amount, complete }, week: {...} }, pace }.

import { h } from "../../core/dom.js";
import { shorten } from "./model.js";

export const PACES = ["go", "slow", "stop"];

/** One period of a pool: spent, allocated, percent (null without an allocation) and the level. */
function period(pool, key) {
  const allocated = typeof pool?.allocated?.[key] === "number" ? pool.allocated[key] : null;
  const spent = typeof pool?.spent?.[key]?.amount === "number" ? pool.spent[key].amount : null;
  const complete = pool?.spent?.[key]?.complete !== false;
  const percent = allocated && spent !== null ? Math.round((spent / allocated) * 100) : null;
  return { allocated, spent, complete, percent, level: usageLevel(percent) };
}

export function usageLevel(percent) {
  if (percent === null || percent === undefined) return "none";
  if (percent > 100) return "over";
  if (percent >= 80) return "high";
  if (percent >= 50) return "mid";
  return "low";
}

/** `{ day, week, pace }` for display, or null when the folder has no pool. */
export function poolInfo(pool) {
  if (!pool) return null;
  return { day: period(pool, "day"), week: period(pool, "week"), pace: PACES.includes(pool.pace) ? pool.pace : "go" };
}

/** The share of each child in the pool of its parent, in whole percent (sums to 100 when any is allocated). */
export function currentShares(budgets, childIds) {
  const amounts = childIds.map((id) => budgets.pools[id]?.allocated?.day ?? 0);
  const total = amounts.reduce((a, b) => a + b, 0);
  if (!total) return Object.fromEntries(childIds.map((id) => [id, Math.round(100 / (childIds.length || 1))]));
  const raw = amounts.map((amount) => (amount / total) * 100);
  const shares = raw.map(Math.floor);
  let rest = 100 - shares.reduce((a, b) => a + b, 0);
  raw.map((value, at) => [value - Math.floor(value), at]).sort((a, b) => b[0] - a[0]).forEach(([, at]) => {
    if (rest > 0) {
      shares[at] += 1;
      rest -= 1;
    }
  });
  return Object.fromEntries(childIds.map((id, at) => [id, shares[at]]));
}

/** The changes between two share maps, as `[{ id, delta }]` for the folders that moved. */
export function shareChanges(before, after) {
  return Object.keys(after).map((id) => ({ id, delta: (after[id] ?? 0) - (before[id] ?? 0) })).filter((change) => change.delta !== 0);
}

const sum = (shares) => Object.values(shares).reduce((a, b) => a + b, 0);

/** The budget line of a node: two thin bars with text, for today and this week. */
export function budgetElement(info, L, money) {
  const part = (key, label) => {
    const p = info[key];
    const text = p.allocated === null ? (p.spent === null ? "–" : `${p.complete ? "" : "≥ "}${money(p.spent)}`) : `${p.complete ? "" : "≥ "}${money(p.spent ?? 0)} / ${money(p.allocated)}`;
    return h("span", { class: `bud ${p.level}`, role: "group", "aria-label": L(`tree.budget.${key}.aria`, { text: p.allocated === null ? text : L("tree.budget.aria.of", { spent: money(p.spent ?? 0), allocated: money(p.allocated), percent: p.percent ?? 0 }) }) },
      p.percent === null ? h("span", { class: "bar none" }) : h("span", { class: "bar" }, h("i", { style: { width: `${Math.min(100, p.percent)}%` } })),
      h("span", { class: "bt num", "aria-hidden": "true" }, `${label} ${text}`));
  };
  return h("div", { class: "tn-budget", "data-tip": budgetTip(info, L, money) }, part("day", L("tree.budget.day.short")), part("week", L("tree.budget.week.short")));
}

export function budgetTip(info, L, money) {
  const line = (key) => {
    const p = info[key];
    return L(`tree.budget.${key}`, { text: p.allocated === null ? L("tree.budget.unallocated") : L("tree.budget.aria.of", { spent: money(p.spent ?? 0), allocated: money(p.allocated), percent: p.percent ?? 0 }) });
  };
  return `${line("day")} · ${line("week")}${info.pace !== "go" ? ` · ${L(`tree.budget.pace.${info.pace}`)}` : ""}`;
}

/** The dialog of a manager node: shares between its children, with a preview, and the pace of each. */
export function openBudgetDialog({ ctx, L, money, model, id, getBudgets, allocate, setPace }) {
  const { ui } = ctx;
  const folder = model.byId.get(id);
  const kids = folder.children;
  const body = h("div", { class: "tv-budget" });
  let shares = currentShares(getBudgets(), kids);
  const initial = { ...shares };
  const preview = h("p", { class: "tv-bpreview", role: "status" });
  const error = h("p", { class: "err", role: "alert", hidden: true });
  const apply = ui.button({ label: L("tree.budget.apply"), variant: "suggested", disabled: true, onClick: async () => {
    error.hidden = true;
    apply.disabled = true;
    try {
      await allocate(id, shares);
      dialog.close(true);
    } catch (failure) {
      error.textContent = failure?.message || L("tree.error.apply");
      error.hidden = false;
      apply.disabled = false;
    }
  } });
  const inputs = new Map();
  const total = h("span", { class: "num" });
  function paint() {
    const changes = shareChanges(initial, shares);
    const ok = sum(shares) === 100;
    total.textContent = L("tree.budget.total", { n: sum(shares) });
    total.className = `num${ok ? "" : " bad"}`;
    preview.textContent = !changes.length ? L("tree.budget.nochange") : changes.map((c) => L(c.delta > 0 ? "tree.budget.more" : "tree.budget.less", { n: Math.abs(c.delta), name: model.byId.get(c.id).label })).join(", ");
    apply.disabled = !ok || !changes.length;
  }
  const budgets = getBudgets();
  const rows = kids.map((kid) => {
    const info = poolInfo(budgets.pools[kid]);
    const input = ui.input("number", { min: "0", max: "100", step: "1", value: String(shares[kid]), "aria-label": L("tree.budget.share", { name: model.byId.get(kid).label }) });
    input.addEventListener("input", () => {
      shares = { ...shares, [kid]: Math.max(0, Math.min(100, Math.round(Number(input.value) || 0))) };
      paint();
    });
    inputs.set(kid, input);
    const paceButtons = (info?.pace === "go" || !info ? ["slow", "stop"] : ["go"]).map((pace) => ui.button({ label: L(`tree.budget.set.${pace}`), size: "sm", variant: "flat", onClick: async () => {
      try {
        await setPace(kid, pace);
        ctx.toast({ message: L("tree.budget.pace.done", { name: model.byId.get(kid).label }) });
        dialog.close(true);
      } catch (failure) {
        ctx.toast({ message: failure?.message || L("tree.error.apply") });
      }
    } }));
    const sub = info ? `${L("tree.budget.day", { text: info.day.allocated === null ? L("tree.budget.unallocated") : `${money(info.day.spent ?? 0)} / ${money(info.day.allocated)}` })}${info.pace !== "go" ? ` · ${L(`tree.budget.pace.${info.pace}`)}` : ""}` : L("tree.budget.unallocated");
    return ui.row({ icon: "folder", title: model.byId.get(kid).label, subtitle: sub, suffix: [...paceButtons, h("span", { class: "vl-edit" }, input, h("span", { class: "caption" }, "%"))], clamp: 2 });
  });
  const mine = poolInfo(budgets.pools[id]);
  body.append(
    h("p", { class: "caption" }, mine ? budgetTip(mine, L, money) : L("tree.budget.nopool")),
    kids.length ? ui.boxedList(rows) : h("p", null, L("tree.budget.nochildren")),
    h("div", { class: "tv-btotal" }, total), preview, error);
  paint();
  const dialog = ui.openDialog({ title: L("tree.budget.title", { name: shorten(folder.label) }), body, footer: kids.length ? [ui.button({ label: L("a.cancel"), onClick: () => dialog.close() }), apply] : undefined, wide: true });
  return dialog;
}

// ---- fixture ---------------------------------------------------------------------------------

/** Deterministic pools for a model: equal shares down the tree, spending that follows the folder. */
export function makeBudgets(model, day = 12, week = 70) {
  const pools = {};
  let at = 0;
  const walk = (ids, allocDay, allocWeek) => {
    for (const id of ids) {
      const share = 1 / ids.length;
      const d = Math.round(allocDay * share * 100) / 100;
      const w = Math.round(allocWeek * share * 100) / 100;
      const ratio = ((at * 37) % 130) / 100;
      at += 1;
      pools[id] = { allocated: { day: d, week: w }, spent: { day: { amount: Math.round(d * ratio * 100) / 100, complete: at % 9 !== 0 }, week: { amount: Math.round(w * ratio * 0.8 * 100) / 100, complete: true } }, pace: at % 23 === 0 ? "slow" : at % 31 === 0 ? "stop" : "go" };
      walk(model.byId.get(id).children, d, w);
    }
  };
  walk(model.roots, day, week);
  return { root: { allocated: { day, week }, spent: { day: { amount: day * 0.35, complete: true }, week: { amount: week * 0.45, complete: true } } }, pools };
}

export function applyShares(budgets, model, parent, shares) {
  const parentPool = budgets.pools[parent];
  const total = parentPool?.allocated?.day ?? 0;
  const totalWeek = parentPool?.allocated?.week ?? 0;
  for (const [id, percent] of Object.entries(shares)) {
    const pool = budgets.pools[id];
    if (pool) pool.allocated = { day: Math.round(total * percent) / 100, week: Math.round(totalWeek * percent) / 100 };
  }
}
