// SPDX-License-Identifier: AGPL-3.0-only
import { h } from "../core/dom.js";
import { icon } from "../icons.js";

/**
 * Button. `variant`: "default" | "flat" | "suggested" | "destructive".
 * States: rest, hover, pressed, focus-visible, disabled (`disabled: true`), pending (`pending: true`:
 * a spinner replaces the label without changing the width).
 */
export function button({ label, icon: iconName, variant = "default", size, onClick, disabled, pending, type = "button", title, ariaLabel, ariaPressed, ariaExpanded, ariaHasPopup, href, id } = {}) {
  const classes = ["btn", variant !== "default" ? variant : "", size || "", pending ? "pending" : ""].filter(Boolean).join(" ");
  const el = h(href ? "a" : "button", {
    class: classes,
    id,
    href,
    type: href ? undefined : type,
    disabled: href ? undefined : disabled,
    "aria-disabled": disabled && href ? "true" : undefined,
    "aria-label": ariaLabel,
    "aria-pressed": ariaPressed === undefined ? undefined : String(ariaPressed),
    "aria-expanded": ariaExpanded === undefined ? undefined : String(ariaExpanded),
    "aria-haspopup": ariaHasPopup,
    "aria-busy": pending ? "true" : undefined,
    "data-tip": title,
    onclick: onClick,
  });
  if (iconName) el.append(icon(iconName));
  if (label) el.append(h("span", null, label));
  return el;
}

/** Icon-only button: the label is mandatory (accessible name and tooltip). */
export function iconButton({ icon: iconName, label, variant = "flat", circular = false, ...rest }) {
  const el = button({ icon: iconName, variant, ariaLabel: label, title: label, ...rest });
  el.classList.add(circular ? "circular" : "icon");
  return el;
}

/** Chip: one line, ellipsis, never wraps. A chip with `onClick` is a button. */
export function chip({ label, icon: iconName, outline = false, onClick, title } = {}) {
  const el = h(onClick ? "button" : "span", {
    class: `chip${outline ? " outline" : ""}`,
    type: onClick ? "button" : undefined,
    "data-tip": title || label,
    onclick: onClick,
  });
  if (iconName) el.append(icon(iconName));
  el.append(h("span", null, label));
  return el;
}

/** Count badge, one to three characters. */
export function badge(value, { accent = false } = {}) {
  return h("span", { class: `badge num${accent ? " accent" : ""}` }, String(value));
}

/** Status: a dot plus neutral text (never a colour alone). `kind`: ok | warn | danger | info | busy | neutral. */
export function status({ kind = "neutral", label }) {
  return h("span", { class: "status" }, h("span", { class: `dot ${kind === "neutral" ? "" : kind}`, "aria-hidden": "true" }), label);
}
