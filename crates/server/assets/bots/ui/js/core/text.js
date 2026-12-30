// SPDX-License-Identifier: AGPL-3.0-only
// Text helpers shared by the screens that search and list: accent-insensitive comparison,
// sizes, relative dates. DOM-free, unit tested.

const LIGATURES = { "œ": "oe", "æ": "ae", "ß": "ss", "ø": "o", "’": "'", "‘": "'" };

/** Lower case, accents and ligatures removed: the form two texts are compared in. */
export function fold(text) {
  return String(text ?? "")
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .replace(/[œæßø’‘]/g, (char) => LIGATURES[char]);
}

/** Every word of `query` appears in `text`, accents and case ignored. */
export function matchesAll(text, query) {
  const hay = fold(text);
  return fold(query).split(/\s+/).filter(Boolean).every((word) => hay.includes(word));
}

/**
 * A one-line summary without its Markdown markers (bold, italics, strikethrough, code, links, heading). Summaries are often cut
 * short, so an unpaired bold marker goes too. Stars that are part of a path or a pattern (`*.js`, `**\/x`) stay.
 */
export function plainSummary(text) {
  return String(text ?? "")
    .replace(/^\s*#{1,6}\s+/, "")
    .replace(/!?\[([^\]\n]+)\]\((?:[^()\s]|\([^()\s]*\))+\)/g, "$1")
    .replace(/(^|[\s(«"'])\*\*(?=[^\s*/.])/g, "$1")
    .replace(/(?<=[^\s*/])\*\*(?=$|[\s).,:;!?»"'…])/g, "")
    .replace(/(^|[\s(«])\*(?=[^\s*/.])([^*\n]*[^\s*/])\*(?=$|[\s).,:;!?»…])/g, "$1$2")
    .replace(/~~(?=\S)([^~\n]*\S)~~/g, "$1")
    .replace(/`+/g, "");
}

/** "12 B", "3.4 KB", "5.1 MB" (decimal point or comma follows the language). */
export function formatSize(bytes, lang = "en") {
  const units = ["B", "KB", "MB", "GB"];
  let value = Number(bytes) || 0;
  let at = 0;
  while (value >= 1000 && at < units.length - 1) {
    value /= 1000;
    at += 1;
  }
  const text = at === 0 ? String(Math.round(value)) : new Intl.NumberFormat(lang, { maximumFractionDigits: value < 10 ? 1 : 0 }).format(value);
  return `${text} ${lang === "fr" ? ["o", "Ko", "Mo", "Go"][at] : units[at]}`;
}

/** Seconds since the epoch to a short date; today shows the time. */
export function shortDate(seconds, lang = "en", now = Date.now()) {
  const date = new Date(seconds * 1000);
  const same = new Date(now);
  if (date.toDateString() === same.toDateString()) return new Intl.DateTimeFormat(lang, { hour: "2-digit", minute: "2-digit" }).format(date);
  const options = date.getFullYear() === same.getFullYear() ? { day: "numeric", month: "short" } : { day: "numeric", month: "short", year: "numeric" };
  return new Intl.DateTimeFormat(lang, options).format(date);
}

export function longDate(seconds, lang = "en") {
  return new Intl.DateTimeFormat(lang, { dateStyle: "medium", timeStyle: "short" }).format(new Date(seconds * 1000));
}

/** `name (2).ext` when `name.ext` is taken. */
export function uniqueName(name, taken) {
  if (!taken.has(name)) return name;
  const dot = name.lastIndexOf(".");
  const [stem, ext] = dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
  for (let at = 2; at < 1000; at += 1) {
    const candidate = `${stem} (${at})${ext}`;
    if (!taken.has(candidate)) return candidate;
  }
  return `${stem} (${Date.now()})${ext}`;
}
