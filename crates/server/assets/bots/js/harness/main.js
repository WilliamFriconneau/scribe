// SPDX-License-Identifier: AGPL-3.0-only
// The Harnesses section of the workspace: harnesses, accounts and bindings, and the
// first-run wizard when nothing is configured. Self-contained: it only uses the
// shared API client, the DOM helpers and the shared theme tokens.

import { api, apiRequest } from "../api.js";
import { applyTheme, getTheme, nextTheme } from "../theme.js";
import { h } from "../dom.js";
import { accountList, addAccount } from "./accounts.js";
import { folderTree, providerList } from "./bindings.js";
import { H } from "./client.js";
import { fromApi } from "./errors.js";
import { harnessCard } from "./harnesses.js";
import { loadStrings, t } from "./i18n.js";
import { button, note } from "./ui.js";
import { wizard } from "./wizard.js";

const app = document.getElementById("app");
const params = new URLSearchParams(location.search);
let state = null;
let detected = null;
let showWizard = null;
let tab = "harnesses";

applyTheme(getTheme());

function chrome(content) {
  const theme = button(t("common.theme"), () => {
    applyTheme(nextTheme(getTheme()));
  }, { small: true });
  return h(
    "div",
    { class: "hm-shell" },
    h("header", { class: "hm-header" }, h("a", { class: "hm-brand", href: "/", text: "Scribe" }), h("h1", { text: t("page.title") }), h("nav", { class: "hm-links" }, h("a", { href: "/", text: t("page.workspace") }), h("a", { href: "/connexions", text: t("page.connections") }), theme)),
    h("main", { class: "hm-main", id: "main" }, content),
  );
}

function tabs() {
  const names = ["harnesses", "accounts", "bindings"];
  return h("div", { class: "hm-tabs", role: "tablist" }, names.map((n) => h("button", { type: "button", role: "tab", class: "hm-tab", "aria-selected": String(tab === n), onclick: () => ((tab = n), render()), text: t(`tab.${n}`) })));
}

async function reload() {
  try {
    state = await H.overview();
    render();
  } catch (error) {
    app.replaceChildren(chrome(note("bad", fromApi(error).title)));
  }
}

function setup() {
  const ctx = { reload, platform: state.platform, detected, setDetected: (d) => (detected = d), finish: () => { showWizard = false; tab = "bindings"; reload(); } };
  return { ctx };
}

function setupBanner() {
  const items = [];
  if (!state.platform) items.push(note("bad", t("setup.platform")));
  if (!state.harness_home) items.push(note("bad", t("setup.home")));
  return items;
}

function harnessesView(ctx) {
  const scan = button(t("harness.scan"), async () => {
    scan.disabled = true;
    try {
      detected = (await H.detect()).detected;
      render();
    } catch (error) {
      scan.disabled = false;
      scan.after(note("bad", fromApi(error).title));
    }
  }, { small: true });
  return h("div", {}, h("p", { class: "hm-muted", text: t("harness.where", { home: state.harness_home || "?" }) }), h("div", { class: "hm-actions" }, scan, button(t("wizard.reopen"), () => ((showWizard = true), render()), { small: true })), h("div", { class: "hm-grid" }, state.harnesses.map((def) => harnessCard({ ...def, min_age_days: state.min_age_days }, ctx))));
}

function accountsView() {
  const add = h("div", { class: "hm-add" });
  const kinds = state.harnesses;
  const pick = h("select", { "aria-label": t("account.for") }, kinds.map((d) => h("option", { value: d.id, text: d.name })));
  const draw = () => {
    const def = kinds.find((d) => d.id === pick.value);
    add.replaceChildren(addAccount(def, state, () => reload()));
  };
  pick.addEventListener("change", draw);
  draw();
  return h("div", {}, h("h2", { text: t("account.list") }), accountList(state, reload), h("h2", { text: t("account.add") }), h("label", { class: "hm-inline" }, h("span", { text: t("account.for") }), pick), add);
}

function bindingsView() {
  const slot = h("div", {}, h("p", { class: "hm-muted", text: t("common.loading") }));
  const loadFolders = () =>
    H.folders()
      .then(({ folders }) => slot.replaceChildren(folderTree(state, folders, async () => { state = await H.overview(); loadFolders(); })))
      .catch((error) => slot.replaceChildren(note("bad", fromApi(error).title)));
  loadFolders();
  return h("div", {}, h("h2", { text: t("provider.list") }), h("p", { class: "hm-hint", text: t("provider.intro") }), providerList(state, { onChange: reload }), h("h2", { text: t("folder.title") }), h("p", { class: "hm-hint", text: t("folder.intro") }), slot);
}

function render() {
  if (!state) return;
  const { ctx } = setup();
  const wanted = showWizard === null ? state.needs_setup : showWizard;
  let content;
  if (wanted) {
    content = h("div", {}, ...setupBanner(), wizard(state, ctx), h("p", {}, button(t("wizard.skip"), () => ((showWizard = false), render()), { small: true })));
  } else {
    content = h("div", {}, ...setupBanner(), tabs(), tab === "harnesses" ? harnessesView(ctx) : tab === "accounts" ? accountsView() : bindingsView());
  }
  app.replaceChildren(chrome(content));
}

(async () => {
  try {
    await api.session();
    await loadStrings(apiRequest, params.get("lang"));
    document.title = t("page.title");
    await reload();
  } catch (error) {
    if (error && error.unauthenticated) {
      const url = error.auth && error.auth.login_url;
      location.href = url || "/mem?next=%2Fharnesses";
      return;
    }
    app.replaceChildren(h("p", { class: "hm-note hm-bad", text: error && error.message ? error.message : "Error" }));
  }
})();
