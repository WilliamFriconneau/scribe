// SPDX-License-Identifier: AGPL-3.0-only
import { h, uid } from "../core/dom.js";
import { icon } from "../icons.js";

/**
 * Folder tree (WAI-ARIA tree with a roving tabindex).
 *
 *   const tree = createTree({ label, onSelect(id), onExpandedChange(Set), renderMeta(node), renderSub(node) });
 *   tree.el                     // the role=tree element
 *   tree.setNodes(nodes)        // [{ id, label, iconName?, children: [] }]
 *   tree.setSelected(id)        // marks the row, expands its ancestors, keeps focus where it is
 *   tree.setExpanded(setOrArray)
 *
 * Keys: Up, Down, Home, End; Right expands or enters; Left collapses or goes to the parent;
 * Enter and Space open; typing a letter jumps to the next row starting with it.
 * A row shows the whole name, on as many lines as it needs. Dragging, renaming and
 * menus are added by the caller through `onContextMenu(id, anchor, point)`.
 */
export function createTree({ label, onSelect, onExpandedChange, onContextMenu, renderMeta, renderSub, defaultIcon = "folder" } = {}) {
  const labelId = uid("tree");
  const el = h("div", { class: "tree", role: "tree", "aria-label": label, id: labelId });
  let nodes = [];
  let byId = new Map();
  let parentOf = new Map();
  let expanded = new Set();
  let selected = null;
  let focusId = null;

  function index(list, parent) {
    for (const node of list) {
      byId.set(node.id, node);
      parentOf.set(node.id, parent);
      index(node.children || [], node.id);
    }
  }

  function visible() {
    const rows = [];
    (function walk(list, level) {
      list.forEach((node, at) => {
        rows.push({ node, level, setSize: list.length, pos: at + 1 });
        if (node.children?.length && expanded.has(node.id)) walk(node.children, level + 1);
      });
    })(nodes, 1);
    return rows;
  }

  function render() {
    const rows = visible();
    if (!rows.some((row) => row.node.id === focusId)) focusId = rows.find((row) => row.node.id === selected)?.node.id ?? rows[0]?.node.id ?? null;
    const hadFocus = el.contains(document.activeElement);
    el.replaceChildren(...rows.map(({ node, level, setSize, pos }) => {
      const has = Boolean(node.children?.length);
      const open = has && expanded.has(node.id);
      const toggle = h("span", { class: `tw${has ? "" : " leaf"}`, "aria-hidden": "true", "data-toggle": node.id }, icon("chevR"));
      if (has) toggle.setAttribute("aria-expanded", String(open));
      const sub = renderSub?.(node);
      const main = renderSub
        ? h("div", { class: "tbody" }, h("span", { class: "tname" }, node.label), sub)
        : h("span", { class: "tname" }, node.label);
      const row = h("div", {
        class: `trow${level === 1 ? " root" : ""}`,
        role: "treeitem",
        id: `${labelId}-${node.id}`,
        "aria-level": String(level),
        "aria-setsize": String(setSize),
        "aria-posinset": String(pos),
        "aria-selected": String(node.id === selected),
        "aria-expanded": has ? String(open) : undefined,
        tabindex: node.id === focusId ? "0" : "-1",
        "data-id": node.id,
        "data-tip": node.label,
        style: { paddingLeft: `${(level - 1) * 14 + 4}px` },
      }, toggle, icon(node.iconName || defaultIcon, "ficon"), main, h("span", { class: "tmeta" }, renderMeta?.(node)));
      return row;
    }));
    if (hadFocus) rowEl(focusId)?.focus({ preventScroll: true });
  }

  const rowEl = (id) => el.querySelector(`[data-id="${CSS.escape(id)}"]`);

  function moveFocus(id) {
    if (!id) return;
    focusId = id;
    for (const row of el.querySelectorAll(".trow")) row.tabIndex = row.dataset.id === id ? 0 : -1;
    rowEl(id)?.focus();
  }

  function setExpandedState(next) {
    expanded = next;
    onExpandedChange?.(new Set(expanded));
    render();
  }

  function toggle(id, force) {
    const next = new Set(expanded);
    const open = force ?? !next.has(id);
    if (open) next.add(id);
    else next.delete(id);
    setExpandedState(next);
  }

  el.addEventListener("click", (event) => {
    const row = event.target.closest(".trow");
    if (!row) return;
    focusId = row.dataset.id;
    if (event.target.closest("[data-toggle]") && byId.get(row.dataset.id)?.children?.length) {
      toggle(row.dataset.id);
      rowEl(row.dataset.id)?.focus();
      return;
    }
    onSelect?.(row.dataset.id);
  });
  el.addEventListener("contextmenu", (event) => {
    const row = event.target.closest(".trow");
    if (!row || !onContextMenu) return;
    event.preventDefault();
    onContextMenu(row.dataset.id, row, { x: event.clientX, y: event.clientY });
  });
  el.addEventListener("keydown", (event) => {
    const row = event.target.closest(".trow");
    if (!row || event.altKey || event.ctrlKey || event.metaKey) return;
    const ids = visible().map((entry) => entry.node.id);
    const at = ids.indexOf(row.dataset.id);
    const node = byId.get(row.dataset.id);
    const open = node.children?.length && expanded.has(node.id);
    let handled = true;
    switch (event.key) {
      case "ArrowDown": moveFocus(ids[at + 1]); break;
      case "ArrowUp": moveFocus(ids[at - 1]); break;
      case "Home": moveFocus(ids[0]); break;
      case "End": moveFocus(ids[ids.length - 1]); break;
      case "ArrowRight":
        if (node.children?.length && !open) toggle(node.id, true);
        else if (open) moveFocus(ids[at + 1]);
        break;
      case "ArrowLeft":
        if (open) toggle(node.id, false);
        else if (parentOf.get(node.id)) moveFocus(parentOf.get(node.id));
        break;
      case "Enter":
      case " ":
        onSelect?.(node.id);
        break;
      case "ContextMenu":
        onContextMenu?.(node.id, row, null);
        break;
      default:
        handled = false;
        if (event.key.length === 1 && /\S/.test(event.key)) {
          const letter = event.key.toLowerCase();
          const order = [...ids.slice(at + 1), ...ids.slice(0, at + 1)];
          const hit = order.find((id) => byId.get(id).label.toLowerCase().startsWith(letter));
          if (hit) {
            moveFocus(hit);
            handled = true;
          }
        }
    }
    if (handled) event.preventDefault();
  });
  el.addEventListener("focusin", (event) => {
    const row = event.target.closest(".trow");
    if (row) focusId = row.dataset.id;
  });

  return {
    el,
    setNodes(next) {
      nodes = next;
      byId = new Map();
      parentOf = new Map();
      index(nodes, null);
      render();
    },
    setExpanded(next) {
      expanded = new Set(next);
      render();
    },
    get expanded() {
      return new Set(expanded);
    },
    setSelected(id, { reveal = true } = {}) {
      selected = id;
      if (reveal) {
        const next = new Set(expanded);
        for (let parent = parentOf.get(id); parent; parent = parentOf.get(parent)) next.add(parent);
        if (next.size !== expanded.size) {
          expanded = next;
          onExpandedChange?.(new Set(expanded));
        }
      }
      if (!el.contains(document.activeElement)) focusId = id;
      render();
      rowEl(id)?.scrollIntoView({ block: "nearest" });
    },
    focusSelected: () => moveFocus(selected ?? focusId),
    node: (id) => byId.get(id),
    parent: (id) => parentOf.get(id),
    ancestors(id) {
      const out = [];
      for (let parent = parentOf.get(id); parent; parent = parentOf.get(parent)) out.unshift(byId.get(parent));
      return out;
    },
    all: () => [...byId.values()],
  };
}
