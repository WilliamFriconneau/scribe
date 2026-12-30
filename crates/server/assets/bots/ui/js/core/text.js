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

/** A table row or a separator run (`|---|:--:|`, possibly cut short): the sign that pipes are table borders, not text. */
const TABLE = /\|\s*:?-{2,}:?\s*\||^\s*\|.*\|\s*$/m;

/**
 * Titles, previews and summaries without their Markdown markers (heading, quote, list, table, code fence, bold, italics,
 * strikethrough, code, links), on one line. They are often cut short or flattened to one line by the server, so an unpaired
 * bold marker goes too, and so do heading and list markers met in the middle of a text. Stars and pipes that are part of a
 * path, a pattern or a command (`*.js`, `**\/x`, `ls | wc`) stay.
 */
export function plainSummary(text) {
  let out = String(text ?? "")
    .replace(/^[ \t]*(?:```|~~~)[\w+-]*[ \t]*$/gm, "")
    .replace(/^[ \t]*(?:[-*_][ \t]*){3,}$/gm, "")
    .replace(/^[ \t]*(?:>[ \t]?)+/gm, "");
  // A title followed by its list, flattened: "Weekend — - tent - stove".
  const listed = /^\s*[-*+][ \t]+\S/.test(out) || /—[ \t]+[-*+][ \t]+\S/.test(out);
  out = out
    .replace(/^[ \t]*#{1,6}[ \t]+/gm, "")
    .replace(/(^|\s)#{2,6}[ \t]+(?=\S)/g, "$1")
    .replace(/^[ \t]*[-*+][ \t]+(?:\[[ xX]\][ \t]+)?/gm, "")
    .replace(/—[ \t]+[-*+•][ \t]+(?:\[[ xX]\][ \t]+)?(?=\S)/g, "— ")
    .replace(/(^|\s)[-*+][ \t]+\[[ xX]\][ \t]+/g, "$1");
  if (listed) out = out.replace(/[ \t]+[-*+][ \t]+(?=\S)/g, " · ");
  if (TABLE.test(out)) {
    out = out
      .replace(/\s*\n\s*/g, " ")
      .replace(/\|?(?:[ \t]*:?-{2,}:?[ \t]*\|)+(?:[ \t]*:?-{2,}:?)?/g, "|")
      .replace(/(?:[ \t]*\|)+[ \t]*/g, " · ")
      .replace(/^\s*·\s*|\s*·\s*$/g, "");
  }
  return out
    .replace(/!?\[([^\]\n]+)\]\((?:[^()\s]|\([^()\s]*\))+\)/g, "$1")
    .replace(/(^|[\s(«"'])\*\*(?=[^\s*/.])/g, "$1")
    .replace(/(?<=[^\s*/])\*\*(?=$|[\s).,:;!?»"'…])/g, "")
    .replace(/(^|[\s(«])\*(?=[^\s*/.])([^*\n]*[^\s*/])\*(?=$|[\s).,:;!?»…])/g, "$1$2")
    .replace(/~~(?=\S)([^~\n]*\S)~~/g, "$1")
    .replace(/`+/g, "")
    .replace(/\s*\n\s*/g, " ")
    .replace(/—[ \t]*(?:·[ \t]*)+/g, "— ")
    .trim();
}

const MODEL_WORDS = { deepseek: "DeepSeek", glm: "GLM", gpt: "GPT", kimi: "Kimi", mimo: "MiMo", minimax: "MiniMax" };

/**
 * A model identifier as a name people can read: "vendor/sample-4-5-20250101" is "Sample 4.5".
 * Only for display: what is sent to the server stays the identifier.
 */
export function modelName(id) {
  const [base, ...tags] = String(id ?? "").split("/").pop().split(":");
  const words = [];
  for (const part of base.replace(/-\d{8}$/, "").split("-").filter(Boolean)) {
    const last = words.length - 1;
    if (/^\d{1,2}$/.test(part) && /^\d{1,2}(\.\d{1,2})*$/.test(words[last] ?? "")) words[last] += `.${part}`;
    else words.push(MODEL_WORDS[part.toLowerCase()] ?? part[0].toUpperCase() + part.slice(1));
  }
  return [words.join(" "), ...tags].join(":");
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
