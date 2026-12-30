// SPDX-License-Identifier: AGPL-3.0-only
// Choosing a model and an effort for a harness and an account, testing the
// connection with a real turn, and binding a provider to folders with inheritance.

import { h } from "../dom.js";
import { H } from "./client.js";
import { explain, fromApi } from "./errors.js";
import { t } from "./i18n.js";
import { badge, button, field, note } from "./ui.js";

/** A real one-line turn. Shows tokens and cost, or the failure in clear words. */
export function testPanel(providerId) {
  const out = h("div", { class: "hm-result", "aria-live": "polite" });
  const run = h("button", { type: "button", class: "hm-btn hm-primary", text: t("test.run") });
  run.addEventListener("click", async () => {
    run.disabled = true;
    out.replaceChildren(h("p", { class: "hm-muted", text: t("test.running") }));
    try {
      const data = await H.testProvider(providerId);
      if (data.ok) {
        const r = data.report;
        out.replaceChildren(
          note("ok", h("strong", { text: t("test.ok") }), h("dl", { class: "hm-facts" }, fact(t("test.model"), r.model || "?"), fact(t("test.version"), `${r.version || "?"} (${r.version_status || "?"})`), fact(t("test.tokens"), t("test.tokens_value", { input: r.input_tokens, output: r.output_tokens, cached: r.cached_input_tokens })), fact(t("test.cost"), typeof r.cost_usd === "number" ? `$${r.cost_usd.toFixed(4)}` : "?"), fact(t("test.elapsed"), `${(r.elapsed_ms / 1000).toFixed(1)} s`))),
        );
      } else {
        const e = explain(data.error.code, data.error.message);
        out.replaceChildren(note("bad", h("strong", { text: e.title }), e.hint ? h("p", { text: e.hint }) : null, e.detail ? h("p", { class: "hm-detail", text: e.detail }) : null));
      }
    } catch (error) {
      const e = fromApi(error);
      out.replaceChildren(note("bad", h("strong", { text: e.title }), e.hint ? h("p", { text: e.hint }) : null, e.detail ? h("p", { class: "hm-detail", text: e.detail }) : null));
    } finally {
      run.disabled = false;
    }
  });
  return h("div", {}, h("p", { class: "hm-hint", text: t("test.hint") }), h("div", { class: "hm-actions" }, run), out);
}

function fact(label, value) {
  return h("div", { class: "hm-fact" }, h("dt", { text: label }), h("dd", { text: value }));
}

/** Model, effort and presets for a harness and an account; creates or updates the provider. */
export function bindForm(def, account, state, { source, onBound }) {
  const model = h("input", { type: "text", list: "hm-models", maxlength: 100, autocomplete: "off", spellcheck: "false" });
  const list = h("datalist", { id: "hm-models" });
  const effort = h("select", {}, h("option", { value: "", text: t("bind.effort_default") }), def.efforts.map((e) => h("option", { value: e, text: e })));
  const status = h("p", { class: "hm-muted", text: t("bind.models_loading") });
  const out = h("div", { class: "hm-result" });
  const chips = h("div", { class: "hm-chips" });

  H.models(def.id, account.id)
    .then(({ listing }) => {
      list.replaceChildren(...listing.models.map((m) => h("option", { value: m.id })));
      status.textContent = listing.source === "discovered" ? t("bind.models_found", { count: listing.models.length }) : listing.source === "documented" ? t("bind.models_documented") : listing.note || t("bind.models_manual");
    })
    .catch((error) => (status.textContent = fromApi(error).title));

  for (const preset of state.presets.filter((p) => p.kind === def.kind)) {
    chips.append(
      h("button", { type: "button", class: "hm-chip", text: t("bind.preset", { model: preset.model, effort: preset.effort || "" }), onclick: () => {
        model.value = preset.model;
        effort.value = preset.effort || "";
      } }),
    );
  }

  const submit = h("button", { type: "submit", class: "hm-btn hm-primary", text: t("bind.save") });
  const form = h("form", { class: "hm-form" }, chips, field(t("bind.model"), model, def.kind === "pi" ? t("bind.model_hint_pi") : t("bind.model_hint")), list, status, field(t("bind.effort"), effort, def.efforts.length ? "" : t("bind.effort_none")), h("div", { class: "hm-actions" }, submit), out);
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    submit.disabled = true;
    try {
      const data = await H.bind({ harness: def.id, account: account.id, model: model.value.trim() || null, effort: effort.value || null, source: source || "managed" });
      out.replaceChildren(note("ok", t("bind.saved", { id: data.provider.id })));
      onBound(data.provider);
    } catch (error) {
      const e = fromApi(error);
      out.replaceChildren(note("bad", h("strong", { text: e.title }), e.detail ? h("p", { class: "hm-detail", text: e.detail }) : null));
    } finally {
      submit.disabled = false;
    }
  });
  return form;
}

function inherited(effective, own, key) {
  const eff = effective[key];
  if (!eff.value) return h("span", { class: "hm-muted", text: t("folder.unset") });
  const text = eff.value;
  if (own[key]) return h("span", {}, h("strong", { text }));
  return h("span", {}, text, " ", badge("muted", t("folder.inherited", { from: eff.from })));
}

/** The folders of the workspace, each with its own binding or the inherited one. */
export function folderTree(state, folders, reload) {
  if (!folders.length) return h("p", { class: "hm-muted", text: t("folder.none") });
  const depthOf = (f) => {
    let d = 0;
    let p = f.parent;
    while (p && d < 20) {
      d += 1;
      p = (folders.find((x) => x.id === p) || {}).parent;
    }
    return d;
  };
  const rows = folders.map((f) => {
    const editor = h("div", { class: "hm-folder-edit", hidden: true });
    const row = h(
      "li",
      { class: "hm-folder", style: `--depth:${Math.min(depthOf(f), 8)}` },
      h("div", { class: "hm-row" }, h("div", { class: "hm-grow" }, h("strong", { text: f.label }), h("div", { class: "hm-folder-values" }, inherited(f.effective, f.own, "provider"), " · ", inherited(f.effective, f.own, "model"), " · ", inherited(f.effective, f.own, "effort"))), button(t("folder.edit"), () => {
        editor.hidden = !editor.hidden;
        if (!editor.hidden && !editor.firstChild) editor.append(folderForm(state, f, reload));
      }, { small: true })),
      editor,
    );
    return row;
  });
  return h("ul", { class: "hm-tree" }, rows);
}

function folderForm(state, folder, reload) {
  const provider = h("select", {}, h("option", { value: "", text: t("folder.inherit") }), state.providers.map((p) => h("option", { value: p.id, text: p.label || p.id })));
  const model = h("input", { type: "text", maxlength: 100, autocomplete: "off", spellcheck: "false", placeholder: t("folder.inherit") });
  const effort = h("input", { type: "text", maxlength: 20, autocomplete: "off", spellcheck: "false", placeholder: t("folder.inherit") });
  provider.value = folder.own.provider || "";
  model.value = folder.own.model || "";
  effort.value = folder.own.effort || "";
  const out = h("div", { class: "hm-result" });
  const form = h("form", { class: "hm-form" }, field(t("folder.provider"), provider), field(t("bind.model"), model), field(t("bind.effort"), effort), h("div", { class: "hm-actions" }, h("button", { type: "submit", class: "hm-btn hm-primary", text: t("folder.save") })), out);
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    try {
      await H.setFolder(folder.id, { provider: provider.value || null, model: model.value.trim() || null, effort: effort.value.trim() || null });
      reload();
    } catch (error) {
      const e = fromApi(error);
      out.replaceChildren(note("bad", h("strong", { text: e.title }), e.detail ? h("p", { class: "hm-detail", text: e.detail }) : null));
    }
  });
  return form;
}

export function providerList(state, { onTest, onChange }) {
  if (!state.providers.length) return h("p", { class: "hm-muted", text: t("provider.none") });
  return h(
    "ul",
    { class: "hm-list" },
    state.providers.map((p) => {
      const panel = h("div", { hidden: true });
      const toggle = button(t("provider.test"), () => {
        panel.hidden = !panel.hidden;
        if (!panel.hidden && !panel.firstChild) panel.append(testPanel(p.id));
      }, { small: true });
      const remove = button(t("provider.delete"), async () => {
        try {
          await H.deleteProvider(p.id);
          onChange();
        } catch (error) {
          const e = fromApi(error);
          remove.after(note("bad", e.title));
        }
      }, { small: true, danger: true });
      return h(
        "li",
        { class: "hm-row hm-stack" },
        h("div", { class: "hm-row" }, h("div", { class: "hm-grow" }, h("strong", { text: p.label || p.id }), " ", badge("muted", p.kind), p.executable_present === false ? badge("bad", t("provider.program_missing")) : null, p.credentials_present === false ? badge("warn", t("provider.no_credentials")) : null, h("p", { class: "hm-muted", text: [p.default_model, p.effort].filter(Boolean).join(" · ") || t("provider.no_model") })), toggle, remove),
        panel,
      );
    }),
  );
}
