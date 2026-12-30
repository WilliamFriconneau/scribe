// SPDX-License-Identifier: AGPL-3.0-only
// The Plan: the same folders as a vertical outline (a real tree), with the same actions.
// It is the default on a phone and the equivalent of the diagram for assistive technology.

import { h } from "../../core/dom.js";
import { icon } from "../../icons.js";
import { workerSummary } from "./workers.js";
import { budgetTip } from "./budgets.js";

export function createOutline({ L, getLayout, info, on, money }) {
  const list = h("ul", { class: "boxed tv-plan", role: "tree", "aria-label": L("tree.label") });
  const el = h("div", { class: "tv-outline", tabindex: "-1" }, list);
  let selected = null;

  function workerRow(data) {
    const text = workerSummary(data, L, money);
    const item = h("li", { class: `row prow worker${data.selected ? " sel" : ""}`, role: "treeitem", id: `pl-${data.domId}`, "data-id": data.id, tabindex: data.selected ? "0" : "-1", "aria-level": String(data.level), "aria-posinset": String(data.posinset), "aria-setsize": String(data.setsize), "aria-label": `${L("tree.worker.label")}. ${data.task}. ${text.stateLabel}. ${text.ageText}. ${text.spend}.`, style: { paddingLeft: `calc(var(--g2) + ${(data.level - 1) * 16}px)` } });
    item.append(h("span", { class: "pfold leaf", "aria-hidden": "true" }), icon("bot", "ficon"),
      h("div", { class: "body" }, h("span", { class: "rt" }, h("span", { class: "pname clamp-1", "data-tip": data.task }, data.task)),
        h("span", { class: "rs pmeta" }, h("span", { class: "status" }, h("span", { class: `dot ${text.dot}`, "aria-hidden": "true" }), text.stateLabel), h("span", null, text.ageText), h("span", { class: "num" }, text.spend), text.leftText ? h("span", { class: "num" }, text.leftText) : null),
        h("a", { class: "wlink", href: data.href, tabindex: "-1" }, L("tree.worker.transcript"))),
      h("span", { class: "suffix" }, h("button", { type: "button", class: "btn icon flat", disabled: !data.live || data.state === "reported", "aria-label": L("tree.worker.stop.named", { task: data.task }), onclick: (event) => {
        event.stopPropagation();
        on.stopWorker(data.workerId);
      } }, icon("x"))));
    item.addEventListener("click", (event) => {
      if (!event.target.closest("button, a")) on.select(data.id, { focus: true });
    });
    item.addEventListener("keydown", (event) => {
      if (event.target === item) on.key(event, data.id);
    });
    return item;
  }

  function rowFor(id) {
    const data = info(id);
    if (data.kind === "worker") return workerRow(data);
    const item = h("li", {
      class: `row prow${data.selected ? " sel" : ""}${data.hit || data.modeHit || data.roleHit ? " hit" : ""}`,
      role: "treeitem",
      id: `pl-${data.domId}`,
      "data-id": id,
      tabindex: data.selected ? "0" : "-1",
      "aria-level": String(data.level),
      "aria-posinset": String(data.posinset),
      "aria-setsize": String(data.setsize),
      "aria-expanded": data.hasKids ? String(!data.collapsed) : undefined,
      "aria-label": data.summary,
      style: { paddingLeft: `calc(var(--g2) + ${(data.level - 1) * 16}px)` },
    });
    const fold = data.hasKids
      ? h("button", { type: "button", class: "pfold", "aria-label": L(data.collapsed ? "tree.expand" : "tree.collapse", { name: data.label }), onclick: (event) => {
        event.stopPropagation();
        on.toggle(id);
      } }, icon(data.collapsed ? "chevR" : "chevD"))
      : h("span", { class: "pfold leaf", "aria-hidden": "true" });
    const meta = [
      h("span", { class: "status" }, h("span", { class: `dot ${{ idle: "", running: "busy", waiting: "warn", stuck: "danger", paused: "info" }[data.state] || ""}`, "aria-hidden": "true" }), data.stateLabel),
      h("span", { class: `mode ${data.mode.explicit ? "solid" : "faded"}`, "data-tip": data.modeTip }, h("span", null, data.modeLabel)),
      data.roles ? h("span", { class: `rolebadge ${data.roles.explicit ? "solid" : "faded"}`, "data-tip": data.rolesTip }, h("span", null, data.rolesLabel)) : null,
      h("span", { class: `eng ${data.engine ? (data.engine.explicit ? "solid" : "faded") : "none"}`, "data-tip": data.engineTip }, h("span", null, data.engineLabel)),
    ];
    const budget = data.budget ? h("span", { class: `rs pbudget ${data.overlay ? `use-${data.budget.day.level}` : ""}` }, budgetTip(data.budget, L, money)) : null;
    const counts = h("span", { class: "rs pcounts" },
      h("span", null, icon("todo"), h("span", { class: "num" }, data.todo === null ? "–" : String(data.todo)), h("span", null, L("tree.todo.word", { n: data.todo ?? 0 }))),
      h("span", null, icon("law"), h("span", { class: "num" }, data.laws === null ? "–" : String(data.laws)), h("span", null, L("tree.laws.word", { n: data.laws ?? 0 }))),
      data.cost ? h("span", { class: "num", "data-tip": L("tree.cost") }, data.cost) : null);
    const open = h("a", { class: "pname clamp-2", href: data.href, "data-tip": data.label, tabindex: "-1" }, data.label);
    const menu = h("button", { type: "button", class: "btn icon flat", "aria-haspopup": "menu", "aria-label": L("tree.node.menu", { name: data.label }), onclick: (event) => {
      event.stopPropagation();
      on.menu(id, event.currentTarget);
    } }, icon("more"));
    item.append(fold, icon("folder", "ficon"), h("div", { class: "body" }, h("span", { class: "rt" }, open, data.dispatcher ? h("a", { class: "chip", href: "#/veilleur", tabindex: "-1" }, icon("eye"), h("span", null, L("tree.veilleur"))) : null), h("span", { class: "rs pmeta" }, meta), budget, counts), h("span", { class: "suffix" }, menu));
    item.addEventListener("click", (event) => {
      if (!event.target.closest("button, a")) on.select(id, { focus: true });
    });
    item.addEventListener("dblclick", (event) => {
      if (!event.target.closest("button, a")) on.open(id);
    });
    item.addEventListener("keydown", (event) => {
      if (event.target === item) on.key(event, id);
    });
    item.addEventListener("dragover", (event) => {
      if (event.dataTransfer?.types?.includes("application/x-scribe-assistant")) {
        event.preventDefault();
        item.classList.add("over");
      }
    });
    item.addEventListener("dragleave", () => item.classList.remove("over"));
    item.addEventListener("drop", (event) => {
      item.classList.remove("over");
      const assistant = event.dataTransfer?.getData("application/x-scribe-assistant");
      if (assistant) {
        event.preventDefault();
        on.drop(id, assistant);
      }
    });
    return item;
  }

  function draw() {
    const focusId = list.contains(document.activeElement) ? document.activeElement.closest("[data-id]")?.dataset.id : null;
    list.replaceChildren(...getLayout().order.map(rowFor));
    if (focusId) list.querySelector(`[data-id="${CSS.escape(focusId)}"]`)?.focus({ preventScroll: true });
  }

  return {
    el,
    render: draw,
    refresh: draw,
    setLayout: draw,
    setSelected(id) {
      selected = id;
      for (const item of list.children) {
        const on = item.dataset.id === id;
        item.classList.toggle("sel", on);
        item.tabIndex = on ? 0 : -1;
      }
    },
    focusNode(id) {
      selected = id;
      this.setSelected(id);
      const item = list.querySelector(`[data-id="${CSS.escape(id)}"]`);
      item?.focus({ preventScroll: false });
      item?.scrollIntoView({ block: "nearest" });
    },
    get selected() {
      return selected;
    },
  };
}
