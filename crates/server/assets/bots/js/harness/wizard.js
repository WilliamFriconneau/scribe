// SPDX-License-Identifier: AGPL-3.0-only
// First-run onboarding: pick a harness, install it, add an account, test, bind it to a folder.

import { h } from "../dom.js";
import { H } from "./client.js";
import { addAccount } from "./accounts.js";
import { bindForm, folderTree, testPanel } from "./bindings.js";
import { detectedLine, statusBadge } from "./harnesses.js";
import { installPanel } from "./install.js";
import { fromApi } from "./errors.js";
import { t } from "./i18n.js";
import { badge, button, note } from "./ui.js";

const STEPS = ["pick", "install", "account", "test", "folder"];

export function wizard(state, ctx) {
  const root = h("section", { class: "hm-wizard", "aria-labelledby": "hm-wizard-title" });
  const picked = { harness: null, account: null, provider: null, source: "managed", detected: ctx.detected || null };
  let step = 0;

  const bar = () =>
    h("ol", { class: "hm-stepper", "aria-label": t("wizard.steps") }, STEPS.map((s, i) => h("li", { class: i === step ? "hm-current" : i < step ? "hm-past" : "", "aria-current": i === step ? "step" : null }, h("span", { class: "hm-num", text: String(i + 1) }), h("span", { text: t(`wizard.step.${s}`) }))));

  const go = async (n, refresh) => {
    if (refresh) {
      Object.assign(state, await H.overview());
      if (picked.harness) picked.harness = state.harnesses.find((x) => x.id === picked.harness.id) || picked.harness;
    }
    step = n;
    render();
  };

  const nav = (back, next) => h("div", { class: "hm-actions hm-nav" }, back === null ? null : button(t("wizard.back"), () => go(back), { small: true }), next);

  function pick() {
    const scan = button(t("wizard.scan"), async () => {
      scan.disabled = true;
      try {
        picked.detected = (await H.detect()).detected;
        ctx.setDetected(picked.detected);
        render();
      } catch (error) {
        scan.after(note("bad", fromApi(error).title));
      }
    }, { small: true });
    const cards = state.harnesses.map((def) => {
      const detected = picked.detected && picked.detected.find((d) => d.id === def.id);
      const choose = button(def.current_ready ? t("wizard.use_installed") : t("wizard.choose"), () => {
        picked.harness = def;
        picked.source = "managed";
        go(def.current_ready ? 2 : 1);
      }, { primary: true });
      const adopt = detected && detected.found && !detected.error ? button(t("wizard.use_found"), () => {
        picked.harness = def;
        picked.source = "detected";
        go(2);
      }, { small: true }) : null;
      return h("article", { class: "hm-card hm-pick" }, h("div", { class: "hm-card-head" }, h("h3", { text: def.name }), statusBadge(def, detected)), h("p", { text: def.summary }), detectedLine(detected), h("div", { class: "hm-actions" }, choose, adopt));
    });
    return h("div", {}, h("p", { text: t("wizard.pick_intro") }), h("div", { class: "hm-actions" }, scan), h("div", { class: "hm-grid" }, cards));
  }

  const installStep = () => h("div", {}, h("p", { text: t("wizard.install_intro", { name: picked.harness.name }) }), installPanel(picked.harness, { version: null, onDone: () => go(2, true) }), nav(0, null));

  function accountStep() {
    const def = picked.harness;
    const mine = state.accounts.filter((a) => a.kind === def.kind && a.credentials_present);
    const existing = mine.length
      ? h("div", {}, h("h4", { text: t("wizard.existing_accounts") }), h("ul", { class: "hm-list" }, mine.map((a) => h("li", { class: "hm-row" }, h("div", { class: "hm-grow" }, h("strong", { text: a.label }), a.providers.length ? h("span", { class: "hm-muted", text: ` · ${a.providers.join(", ")}` }) : null), button(t("wizard.use_account"), () => {
          picked.account = a;
          go(3);
        }, { small: true })))))
      : null;
    return h("div", {}, h("p", { text: t("wizard.account_intro", { name: def.name }) }), existing, h("h4", { text: t("wizard.new_account") }), addAccount(def, state, async (account) => {
      await go(2, true);
      const fresh = state.accounts.find((a) => a.id === account.id);
      if (fresh && fresh.credentials_present) {
        picked.account = fresh;
        root.querySelector(".hm-body").append(button(t("wizard.next"), () => go(3), { primary: true }));
      }
    }), nav(picked.harness.current_ready ? 0 : 1, null));
  }

  function testStep() {
    const def = picked.harness;
    const body = h("div", {});
    const testSlot = h("div", {});
    const form = bindForm(def, picked.account, state, {
      source: picked.source,
      onBound: (provider) => {
        picked.provider = provider;
        testSlot.replaceChildren(h("h4", { text: t("wizard.test_title") }), testPanel(provider.id), button(t("wizard.next"), () => go(4, true), { primary: true }));
      },
    });
    body.append(h("p", { text: t("wizard.test_intro") }), form, testSlot, nav(2, null));
    return body;
  }

  function folderStep() {
    const body = h("div", {}, h("p", { text: t("wizard.folder_intro") }));
    const slot = h("div", {}, h("p", { class: "hm-muted", text: t("common.loading") }));
    body.append(slot);
    const load = () =>
      H.folders()
        .then(({ folders }) => {
          slot.replaceChildren(folderTree(state, folders, load));
        })
        .catch((error) => slot.replaceChildren(note("bad", fromApi(error).title)));
    load();
    body.append(note("ok", t("wizard.done", { id: picked.provider ? picked.provider.id : "" })), h("div", { class: "hm-actions" }, button(t("wizard.finish"), () => ctx.finish(), { primary: true })), nav(3, null));
    return body;
  }

  function render() {
    const views = [pick, installStep, accountStep, testStep, folderStep];
    root.replaceChildren(h("h2", { id: "hm-wizard-title", text: t("wizard.title") }), h("p", { class: "hm-muted", text: t("wizard.lead") }), bar(), h("div", { class: "hm-body" }, views[step]()));
    root.querySelector("h2").focus?.();
  }

  render();
  return root;
}
