// SPDX-License-Identifier: AGPL-3.0-only
// Tiny DOM helpers. Nothing here ever parses HTML: strings become text nodes
// and attribute values, so message data cannot inject markup.

let seq = 0;
export const uid = (prefix = "id") => `${prefix}-${++seq}`;

/** h("button", { class: "x", onclick: fn, "aria-label": "..." }, "text", child) */
export function h(tag, attrs, ...kids) {
  const el = document.createElement(tag);
  for (const [key, value] of Object.entries(attrs || {})) {
    if (value === undefined || value === null || value === false) continue;
    if (key.startsWith("on") && typeof value === "function") el.addEventListener(key.slice(2), value);
    else if (key === "class") el.className = value;
    else if (key === "text") el.textContent = value;
    else if (value === true) el.setAttribute(key, "");
    else el.setAttribute(key, String(value));
  }
  append(el, kids);
  return el;
}

export function append(el, kids) {
  for (const kid of kids.flat()) {
    if (kid === undefined || kid === null || kid === false) continue;
    el.append(kid instanceof Node ? kid : document.createTextNode(String(kid)));
  }
  return el;
}

export function clear(el) {
  el.replaceChildren();
  return el;
}

const SVG_NS = "http://www.w3.org/2000/svg";
export function svg(tag, attrs, ...kids) {
  const el = document.createElementNS(SVG_NS, tag);
  for (const [key, value] of Object.entries(attrs || {})) {
    if (value !== undefined && value !== null) el.setAttribute(key, String(value));
  }
  for (const kid of kids.flat()) if (kid) el.append(kid);
  return el;
}

/** Only same-origin absolute paths are ever turned into links. */
export function safeHref(value) {
  if (typeof value !== "string") return null;
  if (!value.startsWith("/") || value.startsWith("//") || value.startsWith("/\\")) return null;
  return value;
}

export function text(value, max = 4000) {
  const s = value === undefined || value === null ? "" : typeof value === "string" ? value : JSON.stringify(value);
  return s.length > max ? s.slice(0, max - 1) + "…" : s;
}

export function list(value) {
  return Array.isArray(value) ? value : [];
}

export const sr = (s) => h("span", { class: "sr-only", text: s });
