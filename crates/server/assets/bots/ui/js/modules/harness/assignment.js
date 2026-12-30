// SPDX-License-Identifier: AGPL-3.0-only
// The assignment of a harness to a folder: harness, account, model and effort, each one set here or
// inherited from the nearest parent that sets it, with the source shown. A reusable component: the
// Config tab uses it for the selected folder, and the tree view can mount it for any folder.
//
//   const part = harnessAssignment({ ctx, folderId, data, reload })
//   part.rows        // <li> elements for a boxed list
//   part.footer      // node under the list (test result)
//
// `data` is `{ overview, folders, S }`; `reload()` fetches the data again and redraws.

import { modelName } from "../../core/text.js";
import { describeProviders, explain, harnessApi, providerHealth } from "./data.js";
import { indexFolders, reachOf, stateOf } from "./inherit.js";
import { settingRow } from "./setting-row.js";

export function harnessAssignment({ ctx, folderId, data, reload }) {
  const { ui } = ctx;
  const { h, button, select, input } = ui;
  const tr = ctx.t;
  const { overview, folders, S } = data;
  const api = harnessApi(ctx.api);
  const index = indexFolders(folders);
  const me = index.get(folderId);
  const labelOf = (id) => index.get(id)?.label || id;
  const providers = describeProviders(overview);
  const providerState = stateOf(index, folderId, "provider");
  const effectiveProvider = providers.find((row) => row.id === providerState.value) || null;
  const harness = effectiveProvider?.harness || null;
  const result = h("p", { class: "cfg-result", role: "status", "aria-live": "polite" });
  let busy = false;

  const ownValues = () => ({ provider: me?.own?.provider ?? null, model: me?.own?.model ?? null, effort: me?.own?.effort ?? null });

  async function save(patch) {
    if (busy) return;
    busy = true;
    try {
      await api.setFolder(folderId, { ...ownValues(), ...patch });
      ctx.toast({ message: tr("hx.saved") });
    } catch (error) {
      const e = explain(S, error);
      ctx.toast({ message: `${tr("hx.save.failed")} ${error?.field ? `(${error.field}) ` : ""}${e.detail || e.title}` });
    }
    busy = false;
    await reload();
  }

  const harnessChoices = (overview.harnesses || []).filter((entry) => providers.some((row) => row.kind === entry.kind));
  const providersOf = (kind) => providers.filter((row) => row.kind === kind);
  const accountLabel = (row) => row.account?.label || row.label;

  // --- harness and account: one value, the provider of the registry (harness x account) ---
  const harnessSelect = select(
    [{ value: "", label: "—" }, ...harnessChoices.map((entry) => ({ value: entry.kind, label: entry.name }))],
    { value: effectiveProvider?.kind || "", "aria-label": tr("hx.harness") },
  );
  harnessSelect.addEventListener("change", () => {
    const next = providersOf(harnessSelect.value).find((row) => providerHealth(row) === "connected") || providersOf(harnessSelect.value)[0];
    if (next) save({ provider: next.id, model: null, effort: null });
  });
  const accountOptions = [
    ...providersOf(effectiveProvider?.kind).map((row) => ({ value: row.id, label: accountLabel(row) })),
    { value: "__add", label: `${tr("hx.account.add")}…` },
  ];
  const accountSelect = select(accountOptions, { value: effectiveProvider?.id || "", "aria-label": tr("hx.account") });
  accountSelect.addEventListener("change", () => {
    if (accountSelect.value === "__add") {
      accountSelect.value = effectiveProvider?.id || "";
      ctx.router.go("#/settings/harnesses");
    } else save({ provider: accountSelect.value, model: null, effort: null });
  });

  const overrideProvider = () => save({ provider: providerState.value || harnessChoices.flatMap((entry) => providersOf(entry.kind))[0]?.id || null });
  const revert = (field) => () => save({ [field]: null });
  const hasParentValue = (field) => {
    let at = me?.parent;
    const seen = new Set();
    while (at && index.has(at) && !seen.has(at)) {
      seen.add(at);
      const v = index.get(at).own?.[field];
      if (v) return true;
      at = index.get(at).parent;
    }
    return false;
  };

  const rows = [];
  rows.push(settingRow(ui, tr, {
    name: tr("hx.harness"), hint: tr("hx.harness.what"), state: providerState, labelOf, busy,
    display: effectiveProvider ? (effectiveProvider.harness?.name || effectiveProvider.kind) : tr("hx.harness.none"),
    control: harnessSelect, onOverride: harnessChoices.length ? overrideProvider : undefined,
    onRevert: hasParentValue("provider") ? revert("provider") : undefined, reach: reachOf(index, folderId, "provider"),
  }));
  rows.push(settingRow(ui, tr, {
    name: tr("hx.account"), hint: providerState.kind === "own" ? tr("hx.account.what") : tr("hx.account.follows"),
    state: providerState, labelOf, busy,
    display: effectiveProvider ? accountLabel(effectiveProvider) : tr("hx.unset"),
    control: accountSelect,
  }));

  // --- model ---
  const modelState = stateOf(index, folderId, "model");
  const modelInput = input("text", { value: me?.own?.model || "", placeholder: tr("hx.model.placeholder"), maxlength: "100", autocomplete: "off", spellcheck: "false", list: `cfg-models-${folderId}`.replace(/[^\w-]/g, "_"), "aria-label": tr("hx.model") });
  const datalist = h("datalist", { id: modelInput.getAttribute("list") });
  modelInput.addEventListener("change", () => save({ model: modelInput.value.trim() || null }));
  if (modelState.kind === "own" && effectiveProvider?.harness) {
    api.models(effectiveProvider.harness.id, effectiveProvider.account?.id, { signal: ctx.signal }).then((data) => {
      for (const entry of data.listing?.models || []) datalist.append(h("option", { value: typeof entry === "string" ? entry : entry.id || entry.name || "" }));
    }).catch(() => {});
  }
  rows.push(settingRow(ui, tr, {
    name: tr("hx.model"), state: modelState, labelOf, busy,
    display: modelName(modelState.value || effectiveProvider?.default_model) || tr("hx.model.default"),
    control: h("div", { class: "cfg-input" }, modelInput, datalist),
    onOverride: () => save({ model: modelState.value || effectiveProvider?.default_model || "default" }),
    onRevert: hasParentValue("model") ? revert("model") : undefined, reach: reachOf(index, folderId, "model"),
  }));

  // --- effort ---
  const efforts = harness?.efforts || [];
  const effortState = stateOf(index, folderId, "effort");
  const effortSelect = select([{ value: "", label: tr("hx.effort.default") }, ...efforts.map((value) => ({ value, label: value }))], { value: me?.own?.effort || "", "aria-label": tr("hx.effort") });
  effortSelect.addEventListener("change", () => save({ effort: effortSelect.value || null }));
  const effortText = input("text", { value: me?.own?.effort || "", maxlength: "40", "aria-label": tr("hx.effort") });
  effortText.addEventListener("change", () => save({ effort: effortText.value.trim() || null }));
  rows.push(settingRow(ui, tr, {
    name: tr("hx.effort"), state: effortState, labelOf, busy,
    display: effortState.value || tr("hx.effort.default"),
    control: efforts.length ? effortSelect : effortText,
    onOverride: () => save({ effort: effortState.value || efforts[Math.min(2, efforts.length - 1)] || "default" }),
    onRevert: hasParentValue("effort") ? revert("effort") : undefined, reach: reachOf(index, folderId, "effort"),
  }));

  // --- test turn ---
  const testButton = button({ label: S("test.run"), icon: "play", variant: "flat", size: "sm", disabled: !effectiveProvider });
  testButton.addEventListener("click", async () => {
    if (!effectiveProvider) return void (result.textContent = tr("hx.test.none"));
    testButton.disabled = true;
    result.textContent = S("test.running");
    try {
      const reply = await api.testProvider(effectiveProvider.id);
      result.textContent = reply.ok
        ? tr("hx.test.ok", { model: modelName(reply.report?.model || effectiveProvider.default_model) })
        : `${tr("hx.test.failed")} ${explain(S, reply.error || {}).title}`;
    } catch (error) {
      result.textContent = `${tr("hx.test.failed")} ${explain(S, error).title}`;
    }
    testButton.disabled = false;
  });
  const footer = h("div", { class: "cfg-foot" }, testButton, result);
  return { rows, footer, provider: effectiveProvider, state: providerState };
}
