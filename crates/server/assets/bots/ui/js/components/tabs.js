// SPDX-License-Identifier: AGPL-3.0-only
import { h, uid } from "../core/dom.js";
import { icon } from "../icons.js";
import { badge } from "./button.js";

/**
 * Tab strip (WAI-ARIA tabs, automatic activation). Never wraps: labels shrink with an ellipsis and
 * the stylesheet hides them step by step when the container is narrow.
 *
 *   const strip = tabs({ label, items: [{ id, label, icon, badge }], selected, onSelect, panelId });
 *   strip.el; strip.select(id, { silent }); strip.setBadge(id, n); strip.focusSelected();
 *
 * Keys: Left and Right move and activate, Home and End jump.
 */
export function tabs({ label, items, selected, onSelect, panelId }) {
  const prefix = uid("tab");
  const buttons = new Map();
  const list = h("div", { class: "tabs", role: "tablist", "aria-label": label });
  let current = selected ?? items[0]?.id;

  for (const item of items) {
    const count = h("span", { class: "tab-badge" });
    const el = h("button", {
      type: "button",
      role: "tab",
      id: `${prefix}-${item.id}`,
      class: "tab",
      "aria-controls": panelId,
      "data-tab": item.id,
      "data-tip": item.label,
      onclick: () => activate(item.id),
    }, icon(item.icon), h("span", { class: "tl" }, item.label), count);
    buttons.set(item.id, { el, count });
    list.append(el);
    if (item.badge) setBadge(item.id, item.badge);
  }

  /** Show a count on a tab; `description` is the sentence screen readers get ("3 open tasks"). */
  function setBadge(id, value, description) {
    const slot = buttons.get(id)?.count;
    if (!slot) return;
    slot.replaceChildren();
    if (!value) return;
    const visual = badge(value);
    visual.setAttribute("aria-hidden", "true");
    slot.append(visual);
    if (description) slot.append(h("span", { class: "sr-only" }, description));
  }

  function paint() {
    for (const [id, { el }] of buttons) {
      const on = id === current;
      el.setAttribute("aria-selected", String(on));
      el.tabIndex = on ? 0 : -1;
    }
  }

  function select(id, { silent = true } = {}) {
    if (!buttons.has(id)) return;
    current = id;
    paint();
    if (!silent) onSelect?.(id);
  }

  function activate(id) {
    select(id, { silent: false });
  }

  list.addEventListener("keydown", (event) => {
    const ids = [...buttons.keys()];
    const at = ids.indexOf(document.activeElement?.dataset?.tab);
    if (at < 0) return;
    let next = null;
    if (event.key === "ArrowRight") next = ids[(at + 1) % ids.length];
    else if (event.key === "ArrowLeft") next = ids[(at - 1 + ids.length) % ids.length];
    else if (event.key === "Home") next = ids[0];
    else if (event.key === "End") next = ids[ids.length - 1];
    if (!next) return;
    event.preventDefault();
    activate(next);
    buttons.get(next).el.focus();
  });

  paint();
  return {
    el: list,
    select,
    setBadge,
    tabId: (id) => `${prefix}-${id}`,
    focusSelected: () => buttons.get(current)?.el.focus(),
  };
}
