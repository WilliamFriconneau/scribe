// SPDX-License-Identifier: AGPL-3.0-only
// Language of the workspace: French or English, chosen once per browser. The choice is kept in
// local storage and in a cookie, so the pages of the memory interface shown in the right pane
// (rendered by the server) follow it. Without a choice the browser language decides, French by
// default, like the server. All strings live in strings.js.

import { STRINGS } from "./strings.js";

const KEY = "scribe.lang";
const COOKIE = "scribe_lang";
export const LANGS = ["fr", "en"];

function detect() {
  try {
    const stored = localStorage.getItem(KEY);
    if (LANGS.includes(stored)) return stored;
  } catch { /* storage unavailable */ }
  for (const tag of navigator.languages || [navigator.language]) {
    const primary = String(tag || "").slice(0, 2).toLowerCase();
    if (LANGS.includes(primary)) return primary;
  }
  return "fr";
}

let lang = detect();
document.documentElement.lang = lang;
try { document.cookie = `${COOKIE}=${lang}; Path=/; Max-Age=31536000; SameSite=Lax`; } catch { /* cookies blocked */ }

export const getLang = () => lang;

/** Remember the language; the caller reloads the page so every string is drawn again. */
export function setLang(next) {
  if (!LANGS.includes(next)) return;
  lang = next;
  try { localStorage.setItem(KEY, next); } catch { /* the cookie still carries it */ }
  try { document.cookie = `${COOKIE}=${next}; Path=/; Max-Age=31536000; SameSite=Lax`; } catch { /* cookies blocked */ }
}

function fill(template, vars) {
  return vars ? template.replace(/\{(\w+)\}/g, (m, name) => (name in vars ? String(vars[name]) : m)) : template;
}

/** t("tab.memory"), t("chat.to", { name }). A missing key falls back to English, then to the key. */
export function t(key, vars) {
  const value = STRINGS[lang]?.[key] ?? STRINGS.en[key] ?? key;
  return fill(value, vars);
}

/** Plural: keys "x.one" and "x.other" (French treats 0 and 1 as singular). */
export function tn(key, n, vars) {
  const one = lang === "fr" ? n === 0 || n === 1 : n === 1;
  return t(`${key}.${one ? "one" : "other"}`, { n: number(n), ...vars });
}

export const number = (n) => new Intl.NumberFormat(lang).format(n);
