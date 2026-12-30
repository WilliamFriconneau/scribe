// SPDX-License-Identifier: AGPL-3.0-only
// One word per ticket state, for every screen that names a state (status panel, Plan, Todo, chat cards).

const WORDS = {
  fr: { open: "Ouverte", in_progress: "En cours", waiting: "En attente", needs_you: "Besoin de vous", needs_review: "À relire", done: "Terminée" },
  en: { open: "Open", in_progress: "In progress", waiting: "Waiting", needs_you: "Needs you", needs_review: "Needs review", done: "Done" },
};

/** The words of one language as string entries, each key being `prefix` followed by the state. */
export const stateWords = (lang, prefix) => Object.fromEntries(Object.entries(WORDS[lang]).map(([state, word]) => [`${prefix}${state}`, word]));
