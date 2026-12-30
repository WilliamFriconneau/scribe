// SPDX-License-Identifier: AGPL-3.0-only
// "Move to…" folder picker: a tree, or a flat list while searching (accents ignored).
// The caller says which folders may be chosen (`allowed`, a Set; null for all) so the
// perimeter shows in the interface as well as being enforced by the server.
import { fold } from "../../core/text.js";

/**
 * Resolves with the chosen folder id, or null when cancelled.
 *   pickFolder({ ctx, tx, nodes, current, allowed, title, hint, confirmLabel })
 * `nodes` are API tree nodes `{ id, label, children }`.
 */
export function pickFolder({ ctx, tx, nodes, current, allowed = null, title, hint, confirmLabel }) {
  const { ui } = ctx;
  const { h } = ui;
  const byId = new Map();
  const walk = (list, path) => list.map((node) => {
    const here = [...path, node.label];
    const children = walk(node.children || [], here);
    byId.set(node.id, { id: node.id, label: node.label, path: here });
    return { id: node.id, label: node.label, children };
  });
  const treeNodes = walk(nodes, []);
  // Keep only branches that hold an allowed folder.
  const prune = (list) => list.map((node) => ({ ...node, children: prune(node.children) })).filter((node) => !allowed || allowed.has(node.id) || node.children.length);
  const shown = prune(treeNodes);
  let chosen = null;
  const confirm = ui.button({ label: confirmLabel || tx("pick.confirm"), variant: "suggested", disabled: true });
  const cancel = ui.button({ label: ctx.t("a.cancel") });
  const choose = (id) => {
    if (id === current || (allowed && !allowed.has(id))) return;
    chosen = id;
    confirm.disabled = false;
    tree.setSelected(id, { reveal: false });
    for (const row of flat.querySelectorAll("[data-id]")) row.setAttribute("aria-selected", String(row.dataset.id === id));
  };
  const tree = ui.createTree({
    label: title,
    onSelect: choose,
    renderMeta: (node) => (node.id === current ? h("span", { class: "caption" }, tx("pick.current")) : null),
  });
  tree.el.classList.add("pick-tree");
  const open = new Set();
  const mark = (list, depth) => list.forEach((node) => {
    if (depth < 2 || byId.size <= 80) open.add(node.id);
    mark(node.children, depth + 1);
  });
  mark(shown, 0);
  tree.setNodes(shown);
  tree.setExpanded(open);
  const flat = h("div", { class: "pick-flat", role: "listbox", "aria-label": title, hidden: true });
  const search = ui.input("search", { placeholder: tx("pick.search"), autocomplete: "off" });
  const status = h("p", { class: "caption", role: "status" });
  function refresh() {
    const query = fold(search.value.trim());
    flat.hidden = !query;
    tree.el.hidden = Boolean(query);
    if (!query) {
      status.textContent = "";
      return;
    }
    const hits = [...byId.values()].filter((entry) => (!allowed || allowed.has(entry.id)) && fold(entry.path.join(" ")).includes(query)).slice(0, 60);
    status.textContent = hits.length ? "" : tx("pick.none");
    flat.replaceChildren(...hits.map((entry) => h("div", {
      class: "pick-hit",
      role: "option",
      tabindex: "0",
      "data-id": entry.id,
      "aria-selected": String(entry.id === chosen),
      "aria-disabled": entry.id === current ? "true" : undefined,
      onclick: () => choose(entry.id),
      onkeydown: (event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          choose(entry.id);
        }
      },
    }, ui.icon("folder"), h("span", { class: "clamp-1", "data-tip": entry.path.join(" / ") }, entry.label), h("span", { class: "caption clamp-1" }, entry.path.slice(0, -1).join(" / ")))));
  }
  search.addEventListener("input", refresh);
  const body = [
    hint ? h("p", { class: "caption" }, hint) : null,
    ui.field({ label: tx("pick.search"), control: search, hideLabel: true }),
    h("div", { class: "pick-box" }, tree.el, flat, status),
  ];
  const dialog = ui.openDialog({ title, body, footer: [cancel, confirm], initialFocus: ".dbody input" });
  cancel.addEventListener("click", () => dialog.close(null));
  confirm.addEventListener("click", () => dialog.close(chosen));
  return dialog.closed.then((value) => value ?? null);
}
