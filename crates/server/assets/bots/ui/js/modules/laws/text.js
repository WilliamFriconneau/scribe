// SPDX-License-Identifier: AGPL-3.0-only
// Pure helpers of the Laws tab (no DOM): word counting, the date heuristic, grouping of the
// effective list by source folder, the budget summary. Unit tested in scripts/ui-unit.

export const WORD_LIMIT = 20;
/** Soft hint: a folder with this many own laws gets a gentle note. Not a limit. */
export const SOFT_LIMIT = 25;
export const KINDS = ["law"];

/** Words of a line: runs of non-blank characters. */
export function countWords(text) {
  const trimmed = String(text ?? "").trim();
  return trimmed ? trimmed.split(/\s+/u).length : 0;
}

const DATED = new RegExp(
  [
    "\\b\\d{1,2}\\s?(?:janv|fevr|mars|avr|mai|juin|juil|aout|sept|oct|nov|dec)\\w*",
    "\\b(?:demain|ce soir|cette semaine|ce mois|avant le|d'ici|jusqu'au|jusqu'a|une seule fois|une fois)\\b",
    "\\b(?:tomorrow|tonight|this week|this month|by the|until|before the|just once|one time)\\b",
    "\\b\\d{1,2}[/.-]\\d{1,2}(?:[/.-]\\d{2,4})?\\b",
    "\\b20\\d{2}\\b",
  ].join("|"),
  "u",
);

/** A rough check that a line depends on a date or happens once: it is probably a task, not a law. */
export function looksDated(text) {
  const plain = String(text ?? "")
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .replace(/[’]/gu, "'")
    .toLowerCase();
  return DATED.test(plain);
}

/** The line to show for an item: its text (the title is kept for a future use, never shown instead). */
export function lineOf(entry) {
  return String(entry.text || entry.title || "").trim();
}

/** A short single line made from a longer passage, for a card title (at most `max` characters). */
export function shortTitle(text, max = 120) {
  const line = String(text ?? "").trim().split(/\r?\n/u)[0].trim();
  if (line.length <= max) return line;
  return `${line.slice(0, max - 1).trimEnd()}…`;
}

/**
 * Split the effective list of one kind into what the tab shows.
 *   own:       items of this folder, in their order
 *   linked:    items of other folders that this folder links
 *   children:  laws written in subfolders, grouped by owner folder
 *   groups:    inherited items grouped by owner folder, root first, the general folder first
 *   general:   the group of the general scope, or null
 *   omitted:   entries that did not fit in the budget
 */
export function arrange(entries, { chain = [], general = null, space } = {}) {
  const own = [];
  const linked = [];
  const childByOwner = new Map();
  const byOwner = new Map();
  for (const entry of entries || []) {
    if (entry.via === "own" || entry.owner === space) own.push(entry);
    else if (entry.via === "linked") linked.push(entry);
    else if (entry.via === "child") {
      if (!childByOwner.has(entry.owner)) childByOwner.set(entry.owner, []);
      childByOwner.get(entry.owner).push(entry);
    } else {
      if (!byOwner.has(entry.owner)) byOwner.set(entry.owner, []);
      byOwner.get(entry.owner).push(entry);
    }
  }
  const children = [...childByOwner.entries()]
    .map(([owner, items]) => ({ owner, items: items.slice().sort((a, b) => a.order - b.order) }))
    .sort((a, b) => a.owner.localeCompare(b.owner));
  const rank = (owner) => {
    const at = chain.findIndex((link) => link.space === owner);
    return at < 0 ? Number.MAX_SAFE_INTEGER : at;
  };
  const groups = [...byOwner.entries()]
    .map(([owner, items]) => ({ owner, general: owner === general, items: items.slice().sort((a, b) => a.order - b.order) }))
    .sort((a, b) => (a.general === b.general ? rank(a.owner) - rank(b.owner) : a.general ? -1 : 1));
  own.sort((a, b) => a.order - b.order);
  return {
    own,
    linked,
    children,
    groups: groups.filter((group) => !group.general),
    general: groups.find((group) => group.general) || null,
    omitted: (entries || []).filter((entry) => entry.included === false),
  };
}

/** The numbers of the size line: `{ lines, tokens, budget, omitted, over }`. */
export function budgetOf(size) {
  const section = (size && size.laws) || {};
  const budget = Number(section.budget) || 0;
  const tokens = Number(section.tokens) || 0;
  const entries = Number(section.entries) || 0;
  const omitted = Number(section.omitted) || 0;
  return { lines: Math.max(0, entries - omitted), total: entries, tokens, fullTokens: Number(section.full_tokens) || tokens, budget, omitted, ratio: budget ? Math.min(1, tokens / budget) : 0, over: omitted > 0 };
}

/** Legacy notes shown once: the legacy and the todo notes of the chain, each note id one time. */
export function legacyNotes(effective) {
  const seen = new Set();
  const notes = [];
  for (const note of [...(effective?.legacy || []), ...(effective?.todo || [])]) {
    if (seen.has(note.note_id)) continue;
    seen.add(note.note_id);
    notes.push(note);
  }
  return notes;
}

/** The new order of ids after moving `id` by `step` positions (-1 up, +1 down); the same list at the ends. */
export function moved(ids, id, step) {
  const at = ids.indexOf(id);
  const to = at + step;
  if (at < 0 || to < 0 || to >= ids.length) return ids.slice();
  const next = ids.slice();
  next.splice(at, 1);
  next.splice(to, 0, id);
  return next;
}

/** The same list with `id` placed at index `to`. */
export function placed(ids, id, to) {
  const at = ids.indexOf(id);
  if (at < 0) return ids.slice();
  const next = ids.slice();
  next.splice(at, 1);
  next.splice(Math.max(0, Math.min(next.length, to)), 0, id);
  return next;
}

/** The note passage selected inside `root`, or "". Only a selection fully inside `root` counts. */
export function selectedPassage(root, selection) {
  if (!selection || selection.rangeCount === 0 || selection.isCollapsed) return "";
  const range = selection.getRangeAt(0);
  if (!root.contains(range.startContainer) || !root.contains(range.endContainer)) return "";
  return selection.toString().trim();
}
