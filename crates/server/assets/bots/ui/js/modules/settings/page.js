// SPDX-License-Identifier: AGPL-3.0-only
// Global page "Settings": language, theme, density, harnesses and accounts, keyboard shortcuts,
// account and sessions, data and export, about. `#/settings/harnesses` is the harness screen.

import harnessStrings from "../harness/strings.js";
import { quietAbort } from "../harness/data.js";
import { mountHarnesses } from "./harnesses.js";
import strings from "./strings.js";
import connStrings from "../connections/strings.js";

const SHORTCUTS = [["Ctrl K", "shortcuts.search"], ["F10", "shortcuts.menu"], ["Ctrl ?", "shortcuts.help"], ["↑ ↓ ← →", "shortcuts.tree"], ["← →", "shortcuts.tabs"], ["← → Home End", "shortcuts.splitter"], ["Esc", "shortcuts.escape"]];
const DENSITY_KEY = "scribe.ui.density";

function applyDensity(value) {
  document.documentElement.dataset.density = value === "compact" ? "compact" : "comfortable";
}

export default {
  id: "settings",
  kind: "page",
  icon: "gear",
  titleKey: "page.settings.title",
  mount: quietAbort(async (container, ctx) => {
    const { ui } = ctx;
    const { h, group, boxedList, row, segmented, button, icon } = ui;
    ctx.i18n.add(harnessStrings);
    ctx.i18n.add(connStrings);
    ctx.i18n.add(strings);
    ctx.useStyle(new URL("../connections/connections.css", import.meta.url));
    ctx.useStyle(new URL("./settings.css", import.meta.url));
    const tr = ctx.t;
    const root = h("div", { class: "module-root page set-page" });
    container.append(root);

    if (ctx.route.rest?.[0] === "harnesses") {
      root.classList.add("wide");
      await mountHarnesses(root, ctx);
      return;
    }

    const stacked = (label, control) => h("li", { class: "row stack" }, h("span", { class: "body" }, h("span", { class: "rt" }, label)), h("span", { class: "suffix" }, control));
    const theme = segmented({ label: tr("menu.theme"), value: ctx.theme.pref, options: [{ value: "auto", label: tr("menu.theme.auto") }, { value: "light", label: tr("menu.theme.light") }, { value: "dark", label: tr("menu.theme.dark") }], onChange: (v) => ctx.theme.set(v) });
    const language = segmented({ label: tr("menu.language"), value: ctx.i18n.lang, options: [{ value: "fr", label: "Français" }, { value: "en", label: "English" }], onChange: (v) => ctx.i18n.setLang(v) });
    let density = "comfortable";
    try { density = localStorage.getItem(DENSITY_KEY) === "compact" ? "compact" : "comfortable"; } catch { /* default */ }
    const densityControl = segmented({ label: tr("set.appearance.density"), value: density, options: [{ value: "comfortable", label: tr("set.density.comfortable") }, { value: "compact", label: tr("set.density.compact") }], onChange: (v) => {
      try { localStorage.setItem(DENSITY_KEY, v); } catch { /* kept for this page */ }
      applyDensity(v);
    } });

    const appearance = group({ title: tr("page.settings.appearance"), description: tr("page.settings.appearance.text"), content: boxedList([stacked(tr("menu.theme"), theme.el), stacked(tr("menu.language"), language.el), stacked(tr("set.appearance.density"), densityControl.el)], { label: tr("page.settings.appearance") }) });
    const harness = group({ title: tr("set.harness.title"), description: tr("set.harness.text"), content: boxedList([row({ icon: "terminal", title: tr("set.harness.link"), suffix: icon("chevR"), onActivate: () => ctx.router.go("#/settings/harnesses") })], { label: tr("set.harness.title") }) });
    const shortcuts = group({ title: tr("set.shortcuts.title"), description: tr("set.shortcuts.text"), content: boxedList(SHORTCUTS.map(([combo, key]) => row({ title: tr(key), suffix: h("kbd", null, combo) })), { label: tr("set.shortcuts.title") }) });
    shortcuts.classList.add("set-shortcuts");

    // account and sessions
    const accountSlot = h("div");
    const account = group({ title: tr("set.account.title"), description: tr("set.account.text"), content: accountSlot });
    ctx.api.get("session", { signal: ctx.signal }).then((session) => {
      const rows = [row({ icon: "user", title: tr("set.account.user"), subtitle: session.user?.name || session.user?.id }), row({ icon: "key", title: tr("set.account.mode"), subtitle: session.mode === "token" ? tr("set.account.mode.token") : tr("set.account.mode.session") })];
      if (session.mode === "token") rows.push(row({ icon: "x", title: tr("set.account.forget"), subtitle: tr("set.account.forget.text"), onActivate: () => {
        try { sessionStorage.removeItem("scribe.bots.token"); } catch { /* nothing to forget */ }
        ctx.toast({ message: tr("set.account.forgotten") });
      } }));
      else rows.push(row({ icon: "lock", title: tr("set.account.login"), suffix: icon("chevR"), onActivate: () => location.assign("/settings") }));
      rows.push(row({ icon: "clock", title: tr("set.sessions"), subtitle: tr("set.sessions.text"), suffix: ui.chip({ label: tr("set.sessions.soon"), outline: true }) }));
      accountSlot.replaceChildren(boxedList(rows, { label: tr("set.account.title") }));
    }).catch(() => {});

    const data = group({ title: tr("set.data.title"), description: tr("set.data.text"), content: boxedList([
      row({ icon: "upload", title: tr("set.data.import"), subtitle: tr("set.data.import.text"), suffix: icon("chevR"), onActivate: () => location.assign("/import") }),
      row({ icon: "database", title: tr("set.data.storage"), subtitle: tr("set.data.storage.text"), suffix: icon("chevR"), onActivate: () => location.assign("/storage") }),
      row({ icon: "download", title: tr("set.data.export"), subtitle: tr("set.data.export.text"), suffix: icon("chevR"), onActivate: () => location.assign("/settings") }),
    ], { label: tr("set.data.title") }) });
    const about = group({ title: tr("set.about.title"), description: tr("set.about.text"), content: boxedList([
      row({ icon: "quill", title: tr("set.about.name") }),
      row({ icon: "book", title: tr("set.about.docs"), suffix: icon("chevR"), onActivate: () => window.open("https://github.com/WilliamFriconneau/scribe/tree/main/docs", "_blank", "noopener") }),
      row({ icon: "link", title: tr("set.about.legacy"), suffix: icon("chevR"), onActivate: () => location.assign("/legacy") }),
    ], { label: tr("set.about.title") }) });
    void button;
    root.append(appearance, harness, shortcuts, account, data, about);
  }),
};
