// SPDX-License-Identifier: AGPL-3.0-only
// Interface strings: one flat table per language, French by default.
//
// Rules for contributors:
//   - one key per complete sentence; never build a sentence by joining keys;
//   - values with a number use `{n}` and the `.one` / `.other` key pair;
//   - the English table must have exactly the keys of the French table (a unit test checks it);
//   - a module adds its own strings with `i18n.add({ fr: {...}, en: {...} })`, keys prefixed by its id.

export const LANGS = ["fr", "en"];
export const DEFAULT_LANG = "fr";

/** Plural category. French counts 0 and 1 as singular. */
export function pluralOf(lang, n) {
  if (lang === "fr") return n === 0 || n === 1 ? "one" : "other";
  return n === 1 ? "one" : "other";
}

export function createI18n({ tables = {}, lang = DEFAULT_LANG, onMissing } = {}) {
  const data = Object.fromEntries(LANGS.map((code) => [code, { ...(tables[code] || {}) }]));
  const listeners = new Set();
  let current = LANGS.includes(lang) ? lang : DEFAULT_LANG;

  function lookup(key, code) {
    return data[code]?.[key];
  }

  function t(key, params) {
    let text;
    if (params && typeof params.n === "number") {
      const category = pluralOf(current, params.n);
      text = lookup(`${key}.${category}`, current) ?? lookup(`${key}.other`, current);
    }
    text ??= lookup(key, current) ?? lookup(key, DEFAULT_LANG);
    if (text === undefined) {
      onMissing?.(key);
      return key;
    }
    if (!params) return text;
    return text.replace(/\{(\w+)\}/g, (whole, name) => (name in params ? String(params[name]) : whole));
  }

  return {
    t,
    get lang() {
      return current;
    },
    langs: LANGS,
    setLang(code) {
      if (!LANGS.includes(code) || code === current) return;
      current = code;
      for (const listener of [...listeners]) listener(current);
    },
    /** Merge more strings (a module's own). Later keys win. */
    add(extra) {
      for (const code of LANGS) Object.assign(data[code], extra?.[code] || {});
    },
    has(key) {
      return lookup(key, current) !== undefined || lookup(`${key}.other`, current) !== undefined;
    },
    onChange(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    number(value, options) {
      return new Intl.NumberFormat(current, options).format(value);
    },
    date(value, options = { dateStyle: "medium" }) {
      return new Intl.DateTimeFormat(current, options).format(value instanceof Date ? value : new Date(value));
    },
    /** Keys of one language, for the parity test. */
    keys(code) {
      return Object.keys(data[code] || {});
    },
  };
}
