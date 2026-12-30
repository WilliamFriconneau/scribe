// SPDX-License-Identifier: AGPL-3.0-only
// Strings of the helpers the memory and files screens share, and the helper that registers a
// module's own tables. Literal keys are read with the module's translator).

/** Registers `tables` ({ fr, en }) on the context and returns the translator `tx(key, params)`. */
export function useStrings(ctx, ...tables) {
  for (const table of tables) ctx.i18n.add(table);
  return (key, params) => ctx.t(key, params);
}

export const sharedStrings = {
  fr: {
    "pick.search": "Chercher un dossier",
    "pick.current": "actuel",
    "pick.none": "Aucun dossier ne correspond.",
    "pick.confirm": "Déplacer ici",
    "tags.add": "Ajouter une étiquette",
    "tags.remove": "Retirer l’étiquette {name}",
    "tags.hint": "Entrée ou virgule pour ajouter.",
    "tags.none": "Aucune étiquette",
  },
  en: {
    "pick.search": "Find a folder",
    "pick.current": "current",
    "pick.none": "No folder matches.",
    "pick.confirm": "Move here",
    "tags.add": "Add a tag",
    "tags.remove": "Remove the tag {name}",
    "tags.hint": "Enter or comma to add.",
    "tags.none": "No tags",
  },
};
