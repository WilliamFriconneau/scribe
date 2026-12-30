// SPDX-License-Identifier: AGPL-3.0-only
// Small building blocks of the harness screens. No HTML is ever parsed: every
// value, including long hostile ones, becomes a text node.

import { h } from "../dom.js";
import { t } from "./i18n.js";

export function bytes(n) {
  if (typeof n !== "number" || !Number.isFinite(n)) return "?";
  const units = ["B", "KB", "MB", "GB"];
  let value = n;
  let i = 0;
  while (value >= 1000 && i < units.length - 1) {
    value /= 1000;
    i += 1;
  }
  return `${value >= 100 || i === 0 ? Math.round(value) : value.toFixed(1)} ${units[i]}`;
}

export function day(iso) {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? "?" : d.toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });
}

export const badge = (tone, text) => h("span", { class: `hm-badge hm-${tone}`, text });

export function copyButton(value, label) {
  const button = h("button", { type: "button", class: "hm-btn hm-small", text: label || t("common.copy") });
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(value);
      button.textContent = t("common.copied");
    } catch {
      button.textContent = t("common.copy_failed");
    }
    setTimeout(() => (button.textContent = label || t("common.copy")), 1800);
  });
  return button;
}

export function progress(done, total, label) {
  const pct = total > 0 ? Math.min(99, Math.floor((done / total) * 100)) : 0;
  const bar = h("progress", { class: "hm-progress", max: 100, value: pct, "aria-label": label || t("install.progress") });
  return h("div", { class: "hm-progress-row" }, bar, h("span", { class: "hm-muted", text: `${pct}%  ${bytes(done)} / ${bytes(total)}` }));
}

export function field(label, input, hint) {
  const id = `f-${Math.random().toString(36).slice(2, 9)}`;
  input.id = id;
  return h("div", { class: "hm-field" }, h("label", { for: id, text: label }), input, hint ? h("p", { class: "hm-hint", text: hint }) : null);
}

export const note = (tone, ...kids) => h("div", { class: `hm-note hm-${tone}`, role: tone === "bad" ? "alert" : "status" }, ...kids);

export const button = (text, onclick, opts = {}) =>
  h("button", { type: "button", class: `hm-btn ${opts.primary ? "hm-primary" : ""} ${opts.small ? "hm-small" : ""} ${opts.danger ? "hm-danger" : ""}`, onclick, disabled: opts.disabled, text });

export function details(summary, ...kids) {
  return h("details", { class: "hm-details" }, h("summary", { text: summary }), ...kids);
}

/** A key that is turned into a short word on screen, never shown in full. */
export function busy(on) {
  document.body.toggleAttribute("aria-busy", !!on);
}

let flashTimer = 0;
/** A message that survives the page being redrawn (a saved key redraws the lists). */
export function flash(message, tone = "ok") {
  let box = document.getElementById("hm-flash");
  if (!box) {
    box = h("div", { id: "hm-flash", class: "hm-flash", role: "status", "aria-live": "polite" });
    document.body.append(box);
  }
  box.replaceChildren(h("div", { class: `hm-note hm-${tone}`, text: message }));
  clearTimeout(flashTimer);
  flashTimer = setTimeout(() => box.replaceChildren(), 8000);
}
