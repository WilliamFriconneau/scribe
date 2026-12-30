// SPDX-License-Identifier: AGPL-3.0-only
// Tag editor: removable chips and an entry. Enter or a comma adds, Backspace on an empty entry
// removes the last one. Suggestions come from a datalist (the tags already in use).

/** `tagEditor({ ctx, tx, tags, suggestions, onChange })` returns `{ el, get, set, focus }`. */
export function tagEditor({ ctx, tx, tags = [], suggestions = [], onChange }) {
  const { h, icon } = ctx.ui;
  let list = [...tags];
  const listId = `tags-${Math.random().toString(36).slice(2, 8)}`;
  const entry = ctx.ui.input("text", { class: "entry tag-entry", placeholder: tx("tags.add"), "aria-label": tx("tags.add"), autocomplete: "off", list: listId, enterkeyhint: "done" });
  const datalist = h("datalist", { id: listId }, suggestions.slice(0, 60).map((tag) => h("option", { value: tag })));
  const chips = h("ul", { class: "tag-chips", "aria-label": tx("tags.none") });
  const hint = h("span", { class: "hint" }, tx("tags.hint"));
  const el = h("div", { class: "tag-edit" }, chips, entry, datalist, hint);

  function paint() {
    chips.replaceChildren(...list.map((tag) => h("li", null, h("button", {
      type: "button",
      class: "chip tag-chip",
      "aria-label": tx("tags.remove", { name: tag }),
      "data-tip": tag,
      onclick: () => {
        list = list.filter((other) => other !== tag);
        paint();
        onChange?.(list);
        entry.focus();
      },
    }, h("span", null, tag), icon("x")))));
    chips.hidden = !list.length;
  }
  function commit() {
    const parts = entry.value.split(",").map((part) => part.trim()).filter(Boolean);
    if (!parts.length) return;
    for (const part of parts) if (!list.includes(part)) list.push(part);
    entry.value = "";
    paint();
    onChange?.(list);
  }
  entry.addEventListener("keydown", (event) => {
    if (event.key === "Enter" || event.key === ",") {
      event.preventDefault();
      commit();
    } else if (event.key === "Backspace" && !entry.value && list.length) {
      list.pop();
      paint();
      onChange?.(list);
    }
  });
  entry.addEventListener("blur", commit);
  paint();
  return {
    el,
    get: () => {
      commit();
      return [...list];
    },
    set: (next) => {
      list = [...next];
      paint();
    },
    focus: () => entry.focus(),
  };
}
