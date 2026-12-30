// SPDX-License-Identifier: AGPL-3.0-only
import { h } from "../core/dom.js";
import { openMenu, openDialog } from "../components/overlay.js";
import { boxedList } from "../components/list.js";

/** Main menu: theme, language, shortcuts, link to the previous interface. */
export function openMainMenu(anchor, { services }) {
  const { i18n, theme } = services;
  const t = i18n.t;
  return openMenu(anchor, [
    { label: t("menu.theme.auto"), icon: "contrast", checked: theme.pref === "auto", onSelect: () => theme.set("auto") },
    { label: t("menu.theme.light"), icon: "sun", checked: theme.pref === "light", onSelect: () => theme.set("light") },
    { label: t("menu.theme.dark"), icon: "moon", checked: theme.pref === "dark", onSelect: () => theme.set("dark") },
    "-",
    { label: "Français", icon: "globe", checked: i18n.lang === "fr", onSelect: () => i18n.setLang("fr") },
    { label: "English", icon: "globe", checked: i18n.lang === "en", onSelect: () => i18n.setLang("en") },
    "-",
    { label: t("menu.shortcuts"), icon: "keyboard", kbd: "Ctrl ?", onSelect: () => openShortcuts(t) },
    { label: t("menu.legacy"), icon: "link", onSelect: () => location.assign("/legacy") },
  ], { label: t("a.menu"), align: "start" });
}

export function openShortcuts(t) {
  const keys = [
    ["Ctrl K", "shortcuts.search"],
    ["F10", "shortcuts.menu"],
    ["Ctrl ?", "shortcuts.help"],
    ["↑ ↓ ← →", "shortcuts.tree"],
    ["← →", "shortcuts.tabs"],
    ["← → Home End", "shortcuts.splitter"],
    ["Esc", "shortcuts.escape"],
  ];
  const rows = keys.map(([combo, key]) => h("li", { class: "row" }, h("span", { class: "body" }, h("span", { class: "rt" }, t(key))), h("span", { class: "suffix" }, h("kbd", null, combo))));
  return openDialog({ title: t("shortcuts.title"), body: boxedList(rows) });
}
