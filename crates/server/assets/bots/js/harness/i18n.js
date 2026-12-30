// SPDX-License-Identifier: AGPL-3.0-only
// Texts of the harness screens. The table lives on the server (French and English,
// `GET api/bots/v1/harness/strings`); a missing key shows the key itself, so a gap is visible.

let table = {};
let language = "en";

export async function loadStrings(request, forced) {
  const data = await request("GET", `harness/strings${forced ? `?lang=${encodeURIComponent(forced)}` : ""}`);
  table = data.strings || {};
  language = data.lang || "en";
  document.documentElement.lang = language;
}

export const lang = () => language;

/** t("key", { name: "x" }) replaces {name}. Values are inserted as text only. */
export function t(key, vars) {
  const raw = Object.prototype.hasOwnProperty.call(table, key) ? table[key] : key;
  if (!vars) return raw;
  return raw.replace(/\{(\w+)\}/g, (_, name) => (vars[name] === undefined || vars[name] === null ? "" : String(vars[name])));
}
