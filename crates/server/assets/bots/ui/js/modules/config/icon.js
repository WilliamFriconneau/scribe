// SPDX-License-Identifier: AGPL-3.0-only
// Folder icon picker: 28 outline icons and six colours, each with a name for screen readers.
// Contract `icon` (not served yet, #279): own value `{ icon: <name>, color: <name> }`, per folder.

import { contract } from "./contract.js";

export const ICON_CHOICES = ["folder", "notes", "chat", "todo", "law", "truth", "home", "database", "key", "mail", "calendar", "terminal", "branch", "globe", "bot", "tree", "plug", "files", "clock", "book", "briefcase", "heart", "star", "leaf", "camera", "bolt", "wallet", "pin"];
export const COLOR_CHOICES = ["accent", "ink", "muted", "ok", "warn", "danger"];
const COLOR_VAR = { accent: "var(--accent)", ink: "var(--ink)", muted: "var(--ink-2)", ok: "var(--ok)", warn: "var(--warn)", danger: "var(--danger)" };

export function iconStore(ctx) {
  return contract(ctx, { name: "icon", path: "icon", served: false });
}

/** Opens the dialog; resolves with the chosen `{ icon, color }` or undefined. */
export function pickIcon(ctx, current, { onSoon } = {}) {
  const { ui } = ctx;
  const { h, icon, button, openDialog } = ui;
  const tr = ctx.t;
  let icon_ = current?.icon || "folder";
  let color = current?.color || "accent";
  const grid = h("div", { class: "cfg-icons", role: "radiogroup", "aria-label": tr("config.folder.icon") });
  const colors = h("div", { class: "cfg-colors", role: "radiogroup", "aria-label": tr("config.icon.color") });
  const paint = () => {
    for (const b of grid.children) {
      b.setAttribute("aria-checked", String(b.dataset.value === icon_));
      b.style.color = b.dataset.value === icon_ ? COLOR_VAR[color] : "";
      b.tabIndex = b.dataset.value === icon_ ? 0 : -1;
    }
    for (const b of colors.children) {
      b.setAttribute("aria-checked", String(b.dataset.value === color));
      b.tabIndex = b.dataset.value === color ? 0 : -1;
    }
  };
  const arrows = (list, setter, values) => (event) => {
    const at = values.indexOf(document.activeElement?.dataset?.value);
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
    if (at < 0 || !step) return;
    event.preventDefault();
    const next = values[(at + step + values.length) % values.length];
    setter(next);
    paint();
    [...list.children].find((b) => b.dataset.value === next)?.focus();
  };
  for (const name of ICON_CHOICES) {
    const label = tr(`config.icon.name.${name}`);
    const b = h("button", { type: "button", role: "radio", class: "cfg-icon", "data-value": name, "aria-label": label, "data-tip": label }, icon(name));
    b.addEventListener("click", () => { icon_ = name; paint(); });
    grid.append(b);
  }
  grid.addEventListener("keydown", arrows(grid, (v) => { icon_ = v; }, ICON_CHOICES));
  for (const name of COLOR_CHOICES) {
    const label = tr(`config.color.${name}`);
    const b = h("button", { type: "button", role: "radio", class: "cfg-color", "data-value": name, "aria-label": label, "data-tip": label, style: { "--swatch": COLOR_VAR[name] } });
    b.addEventListener("click", () => { color = name; paint(); });
    colors.append(b);
  }
  colors.addEventListener("keydown", arrows(colors, (v) => { color = v; }, COLOR_CHOICES));
  paint();
  return new Promise((resolve) => {
    const save = button({ label: tr("config.icon.save"), variant: "suggested", onClick: () => dialog.close({ icon: icon_, color }) });
    const dialog = openDialog({ title: tr("config.icon.title"), body: [grid, h("p", { class: "cfg-label" }, tr("config.icon.color")), colors], footer: [button({ label: ctx.t("a.cancel"), onClick: () => dialog.close() }), save] });
    dialog.closed.then(resolve);
    void onSoon;
  });
}
