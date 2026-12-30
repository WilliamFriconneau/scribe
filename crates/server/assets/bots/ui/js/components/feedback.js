// SPDX-License-Identifier: AGPL-3.0-only
import { h, uid } from "../core/dom.js";
import { icon } from "../icons.js";
import { button, iconButton } from "./button.js";
import { tr } from "./context.js";

/** Persistent banner. `kind`: info | warn | danger. `action`: { label, onClick }. */
export function banner({ kind = "info", text, action, inline = false } = {}) {
  const el = h("div", { class: `banner ${kind}${inline ? " inline" : ""}`, role: kind === "danger" ? "alert" : "status" }, icon(kind === "danger" || kind === "warn" ? "warn" : "info"), h("span", { class: "msg" }, text));
  if (action) {
    const control = button({ label: action.label, href: action.href, variant: "flat", size: "sm", onClick: action.onClick });
    // A page outside the app opens beside it.
    if (/^https:/.test(action.href || "")) { control.target = "_blank"; control.rel = "noopener noreferrer"; }
    el.append(control);
  }
  return el;
}

/**
 * Status page for empty, error and unavailable states: icon, short title, one sentence, one action.
 * `action`: { label, onClick, href }.
 */
export function statusPage({ icon: iconName = "info", title, text, action, compact = false } = {}) {
  const el = h("div", { class: `status-page${compact ? " compact" : ""}` }, icon(iconName, "xl"), h("h2", { class: "title-3" }, title));
  if (text) el.append(h("p", null, text));
  if (action) el.append(button({ label: action.label, href: action.href, onClick: action.onClick, variant: action.variant ?? "suggested" }));
  return el;
}

/** Placeholder lines with the geometry of the content, for loading states (no spinner). */
export function skeleton({ rows = 4, label } = {}) {
  const wrap = h("div", { class: "skeleton-list", "aria-busy": "true", role: "status", "aria-label": label ?? tr("a.loading"), style: { display: "grid", gap: "12px", padding: "12px" } });
  for (let index = 0; index < rows; index += 1) {
    wrap.append(h("div", { style: { display: "flex", gap: "12px", alignItems: "center" } }, h("div", { class: "skeleton", style: { width: "32px", height: "32px", flex: "none" } }), h("div", { style: { flex: "1", display: "grid", gap: "6px" } }, h("div", { class: "skeleton", style: { width: `${60 + ((index * 13) % 35)}%` } }), h("div", { class: "skeleton", style: { width: `${35 + ((index * 17) % 30)}%`, height: "10px" } }))));
  }
  return wrap;
}

// ---- toasts ----------------------------------------------------------------------------

let region = null;
function toastRegion() {
  if (!region || !region.isConnected) {
    region = h("div", { class: "toasts", role: "status", "aria-live": "polite", id: uid("toasts") });
    document.body.append(region);
  }
  return region;
}

/**
 * Toast: one line with ellipsis, an optional Undo, closes after 6 s (time to reach Undo).
 * `toast({ message, undo: () => {}, duration })` returns `{ close }`.
 */
export function toast({ message, undo, duration = 6000 } = {}) {
  const el = h("div", { class: "toast" }, h("span", { class: "msg", "data-tip": message }, message));
  let timer = 0;
  const close = () => {
    clearTimeout(timer);
    el.classList.add("closing");
    setTimeout(() => el.remove(), 160);
  };
  if (undo) {
    el.append(button({ label: tr("a.undo"), variant: "flat", size: "sm", onClick: () => {
      close();
      undo();
    } }));
  }
  el.append(iconButton({ icon: "x", label: tr("a.close"), size: "sm", onClick: close }));
  toastRegion().append(el);
  timer = setTimeout(close, duration);
  el.addEventListener("pointerenter", () => clearTimeout(timer));
  el.addEventListener("pointerleave", () => {
    timer = setTimeout(close, 2000);
  });
  return { close };
}
