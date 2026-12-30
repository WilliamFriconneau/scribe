// SPDX-License-Identifier: AGPL-3.0-only
// Search palette (Ctrl K). Results come from providers, each `async (query, signal) => items`.
// An item is `{ group: "<i18n key of the group title>", title, subtitle, icon, hash }`.
// The frame registers folders and pages; a module adds its own with `addSearchProvider`
// (for example notes or files) and the palette lists them under their group.

import { h, uid } from "../core/dom.js";
import { icon } from "../icons.js";
import { openDialog } from "../components/overlay.js";
import { statusPage } from "../components/feedback.js";
import { fold } from "../core/text.js";
import { store } from "../core/store.js";
import { loadStyle } from "./ctx.js";

const GROUP_ORDER = ["search.group.recent", "search.group.folders", "search.group.notes", "search.group.files", "search.group.tasks", "search.group.laws", "search.group.pages"];
const RECENT_MAX = 8;
const recents = () => store.getJson("recent", []).filter((item) => item && item.hash && item.title);
function remember(item) {
  const { title, subtitle, icon: iconName, hash } = item;
  const group = item.group === "search.group.recent" ? item.origin || "search.group.folders" : item.group;
  store.setJson("recent", [{ title, subtitle, icon: iconName, hash, origin: group }, ...recents().filter((other) => other.hash !== hash)].slice(0, RECENT_MAX));
}

const providers = new Set();
export function addSearchProvider(provider) {
  providers.add(provider);
  return () => providers.delete(provider);
}

export function openSearch({ t, router }) {
  loadStyle(new URL("../../css/search.css", import.meta.url));
  const listId = uid("results");
  const input = h("input", {
    class: "entry",
    type: "search",
    role: "combobox",
    "aria-expanded": "true",
    "aria-controls": listId,
    "aria-autocomplete": "list",
    "aria-label": t("search.title"),
    placeholder: t("search.placeholder"),
    autocomplete: "off",
    enterkeyhint: "go",
  });
  const list = h("div", { id: listId, class: "palette-list", role: "listbox", "aria-label": t("search.results"), tabindex: "-1" });
  const live = h("div", { class: "sr-only", role: "status", "aria-live": "polite" });
  const body = h("div", { class: "palette" }, h("div", { class: "search-entry" }, icon("search"), input), h("p", { class: "caption palette-scope" }, t("search.scope")), list, live);
  let items = [];
  let active = 0;
  let controller = null;
  let timer = 0;
  let pending = false;

  const dialog = openDialog({ title: t("search.title"), body, wide: false, initialFocus: "input", onClose: () => controller?.abort() });
  dialog.el.classList.add("palette-dialog");

  function draw() {
    list.replaceChildren();
    live.textContent = items.length ? t("search.count", { n: items.length }) : t("search.none.title");
    if (!items.length) {
      input.removeAttribute("aria-activedescendant");
      list.append(statusPage({ icon: "search", title: t("search.none.title"), text: t("search.none.text"), compact: true }));
      return;
    }
    let group = null;
    items.forEach((item, at) => {
      if (item.group !== group) {
        group = item.group;
        list.append(h("div", { class: "cp-group", role: "presentation" }, t(group)));
      }
      list.append(h("div", { class: "cp-item", role: "option", id: `${listId}-${at}`, "aria-selected": String(at === active), "data-i": at }, icon(item.icon || "folder"), h("span", { class: "t clamp-1" }, item.title), item.subtitle ? h("span", { class: "s clamp-1" }, item.subtitle) : null));
    });
    input.setAttribute("aria-activedescendant", `${listId}-${active}`);
  }

  async function run() {
    pending = false;
    controller?.abort();
    controller = new AbortController();
    const { signal } = controller;
    // Providers receive the query without case or accents: a hit never depends on how it was typed.
    const query = fold(input.value.trim());
    const found = await Promise.all([...providers].map((provider) => Promise.resolve(provider(query, signal)).catch(() => [])));
    if (signal.aborted) return;
    const seen = new Set();
    const merged = found.flat().filter((item) => !seen.has(item.hash + item.group) && seen.add(item.hash + item.group));
    if (!query) merged.unshift(...recents().map((item) => ({ ...item, group: "search.group.recent" })));
    const rank = (item) => (GROUP_ORDER.includes(item.group) ? GROUP_ORDER.indexOf(item.group) : GROUP_ORDER.length);
    items = merged.map((item, at) => [item, at]).sort((a, b) => rank(a[0]) - rank(b[0]) || a[1] - b[1]).map(([item]) => item).slice(0, 40);
    active = 0;
    draw();
  }

  async function go(at) {
    // A key press before the debounce fired must act on the results of what was typed.
    if (pending) {
      clearTimeout(timer);
      await run();
    }
    const item = items[at];
    if (!item) return;
    remember(item);
    dialog.close();
    router.go(item.hash);
  }

  input.addEventListener("input", () => {
    pending = true;
    clearTimeout(timer);
    timer = setTimeout(run, 120);
  });
  input.addEventListener("keydown", (event) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      if (!items.length) return;
      active = (active + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
      draw();
      document.getElementById(`${listId}-${active}`)?.scrollIntoView({ block: "nearest" });
      event.preventDefault();
    } else if (event.key === "Enter") {
      go(active);
      event.preventDefault();
    }
  });
  list.addEventListener("click", (event) => {
    const row = event.target.closest("[data-i]");
    if (row) go(Number(row.dataset.i));
  });
  run();
  return dialog;
}
