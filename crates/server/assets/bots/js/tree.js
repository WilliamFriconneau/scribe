// SPDX-License-Identifier: AGPL-3.0-only
// Space tree: WAI-ARIA tree pattern (arrow keys, roving tabindex).

import { h } from "./dom.js";
import { icon } from "./icons.js";
import { t, tn } from "./i18n.js";

const COLLAPSED_KEY = "scribe.tree.collapsed";
const readCollapsed = () => {
  try { return new Set(JSON.parse(localStorage.getItem(COLLAPSED_KEY) || "[]")); } catch { return new Set(); }
};
const writeCollapsed = (set) => {
  try { localStorage.setItem(COLLAPSED_KEY, JSON.stringify([...set])); } catch { /* kept for this page only */ }
};

const botTitle = (n) => (n.provider ? t("tree.bot.with", { provider: n.provider, model: n.model || "" }).replace(/ · $/, "") : t("tree.bot"));

export class Tree {
  constructor(el, onSelect) {
    this.el = el;
    this.onSelect = onSelect;
    this.collapsed = readCollapsed();
    this.selected = null;
    this.index = new Map();
    el.addEventListener("keydown", (e) => this.#key(e));
  }

  setData(nodes, general = null) {
    this.general = general;
    this.index.clear();
    const walk = (list, parent) => list.forEach((n) => { this.index.set(n.id, { ...n, parent }); walk(n.children || [], n.id); });
    walk(nodes, null);
    this.nodes = nodes;
    this.render();
  }

  get(id) {
    return this.index.get(id);
  }

  path(id) {
    const out = [];
    for (let n = this.index.get(id); n; n = n.parent && this.index.get(n.parent)) out.unshift(n);
    return out;
  }

  select(id, notify = true) {
    if (!this.index.has(id)) return false;
    this.selected = id;
    // make sure the node is visible
    for (let p = this.index.get(id).parent; p; p = this.index.get(p).parent) this.collapsed.delete(p);
    this.render();
    if (notify) this.onSelect(id);
    return true;
  }

  render() {
    const focusId = this.el.contains(document.activeElement) ? document.activeElement.dataset.id : null;
    const build = (nodes, level) => h("ul", { role: level === 1 ? "tree" : "group", "aria-label": level === 1 ? t("tree.label") : null, class: level === 1 ? "tree-root" : "tree-group", hidden: false },
      nodes.map((n) => {
        const kids = n.children || [];
        const open = !this.collapsed.has(n.id);
        const open_n = n.tickets_open || 0;
        const item = h("div", {
          class: "tree-item", role: "treeitem", tabindex: -1, "data-id": n.id,
          "aria-level": level, "aria-selected": this.selected === n.id ? "true" : "false",
          "aria-expanded": kids.length ? String(open) : null,
          style: `--depth:${level - 1}`,
        },
          h("span", { class: "twisty", "data-open": kids.length ? String(open) : null, "aria-hidden": "true" }, kids.length ? icon("chevron", { size: 14 }) : null),
          // The icon slot: a folder for now; a per-folder icon (#279) will set data-icon.
          h("span", { class: "tree-icon", "data-icon": n.icon || "folder", "aria-hidden": "true" }, icon(n.icon || "folder", { size: 16 })),
          h("span", { class: "tree-name", text: n.label, title: n.label }),
          n.id === this.general ? h("span", { class: "tag", "data-role": "general", text: t("tree.general") }) : null,
          n.template && n.template !== "base" ? h("span", { class: "tag", text: n.template }) : null,
          n.has_bot ? h("span", { class: "bot-badge", "data-provider": n.provider || "", title: botTitle(n), role: "img", "aria-label": botTitle(n) }, icon("bot", { size: 14 })) : null,
          open_n ? h("span", { class: "count", "aria-label": tn("tree.open", open_n), title: tn("tree.open", open_n), text: open_n }) : null);
        item.addEventListener("click", (e) => {
          if (e.target.closest(".twisty") && kids.length) this.#toggle(n.id);
          else this.select(n.id);
        });
        const li = h("li", { role: "none" }, item);
        if (kids.length) {
          const g = build(kids, level + 1);
          g.hidden = !open;
          li.append(g);
        }
        return li;
      }));
    this.el.replaceChildren(build(this.nodes || [], 1));
    const items = this.#visible();
    const stop = items.find((i) => i.dataset.id === (focusId || this.selected)) || items.find((i) => i.dataset.id === this.selected) || items[0];
    if (stop) stop.tabIndex = 0;
    if (focusId && stop) stop.focus();
  }

  #toggle(id) {
    if (this.collapsed.has(id)) this.collapsed.delete(id); else this.collapsed.add(id);
    writeCollapsed(this.collapsed);
    this.render();
  }

  #visible() {
    return [...this.el.querySelectorAll('[role="treeitem"]')].filter((i) => !i.closest("[hidden]"));
  }

  focusCurrent() {
    const items = this.#visible();
    (items.find((i) => i.tabIndex === 0) || items[0])?.focus();
  }

  #key(e) {
    const cur = e.target.closest('[role="treeitem"]');
    if (!cur) return;
    const items = this.#visible();
    const i = items.indexOf(cur);
    const id = cur.dataset.id;
    const node = this.index.get(id);
    const kids = (node.children || []).length;
    const move = (to) => {
      if (!to) return;
      cur.tabIndex = -1;
      to.tabIndex = 0;
      to.focus();
    };
    switch (e.key) {
      case "ArrowDown": move(items[i + 1]); break;
      case "ArrowUp": move(items[i - 1]); break;
      case "Home": move(items[0]); break;
      case "End": move(items[items.length - 1]); break;
      case "ArrowRight":
        if (kids && this.collapsed.has(id)) this.#toggle(id);
        else if (kids) move(items[i + 1]);
        break;
      case "ArrowLeft":
        if (kids && !this.collapsed.has(id)) this.#toggle(id);
        else if (node.parent) move(items.find((x) => x.dataset.id === node.parent));
        break;
      case "Enter":
      case " ":
        this.select(id);
        break;
      default: return;
    }
    e.preventDefault();
  }
}
