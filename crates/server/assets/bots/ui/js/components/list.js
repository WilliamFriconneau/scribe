// SPDX-License-Identifier: AGPL-3.0-only
import { h } from "../core/dom.js";
import { icon } from "../icons.js";

/**
 * Row of a boxed list: optional prefix icon, title, subtitle, suffix nodes. The title is always shown
 * whole; the subtitle is a preview of two lines unless `whole` says it holds names to be read.
 * With `onActivate` the row is a real button (Enter and Space work, focus ring shows).
 */
export function row({ icon: iconName, title, subtitle, suffix, onActivate, whole = false, label } = {}) {
  const body = h("span", { class: "body" }, h("span", { class: "rt" }, title), subtitle ? h("span", { class: whole ? "rs wrap" : "rs clamp-2" }, subtitle) : null);
  const parts = [iconName ? h("span", { class: "prefix" }, icon(iconName)) : null, body, suffix ? h("span", { class: "suffix" }, suffix) : null];
  if (!onActivate) return h("li", { class: "row" }, parts);
  const item = h("li", { class: "row activatable" });
  const control = h("button", { type: "button", class: "row-hit", "aria-label": label, onclick: onActivate }, parts);
  item.append(control);
  return item;
}

/** Boxed list (a <ul> with a 12 px radius). `rows` are elements from `row()`. */
export function boxedList(rows, { label } = {}) {
  return h("ul", { class: "boxed", "aria-label": label }, rows);
}

/** Preference-style group: heading, optional description, then the boxed list or any content. */
export function group({ title, description, content }) {
  return h("section", { class: "group" }, h("header", null, h("div", null, h("h3", null, title), description ? h("p", null, description) : null)), content);
}
