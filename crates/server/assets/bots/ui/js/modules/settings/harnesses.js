// SPDX-License-Identifier: AGPL-3.0-only
// Settings, "Harnesses and accounts": harness rows (install, update, roll back), accounts, ready-to-use
// setups with a test, and the import of a previous tool's keys.

import { isPassing } from "../../core/errors.js";
import { modelName } from "../../core/text.js";
import { explain, harnessApi, loadServerStrings } from "../harness/data.js";
import { openAddAccount } from "./accounts.js";
import { openInstall } from "./install.js";
import { legacyGroup } from "./legacy-import.js";

export async function mountHarnesses(root, ctx) {
  const { ui } = ctx;
  const { h, group, boxedList, row, button, banner, skeleton, status, openMenu, openDialog, iconButton, field, input, select, statusPage } = ui;
  const tr = ctx.t;
  const api = harnessApi(ctx.api);
  root.classList.add("set-harness");
  root.replaceChildren(skeleton({ rows: 4 }));
  let failure = null;
  const [S, overview] = await Promise.all([
    loadServerStrings(ctx.api, ctx.i18n.lang, { signal: ctx.signal }),
    api.overview({ signal: ctx.signal }).catch((error) => (error?.name === "AbortError" ? Promise.reject(error) : ((failure = error), null))),
  ]);
  if (ctx.signal.aborted) return;
  if (!overview) {
    root.replaceChildren(statusPage({ icon: "terminal", title: tr("hx.unavailable.title"), text: isPassing(failure) ? failure.message : tr("hx.unavailable.text"), action: { label: tr("a.retry"), onClick: () => mountHarnesses(root, ctx) } }));
    return;
  }
  const reload = () => mountHarnesses(root, ctx);
  const failed = (error) => ctx.toast({ message: `${tr("set.h.action.failed")} ${explain(S, error).title}` });

  // ---- harnesses ----
  const harnessRows = overview.harnesses.map((def) => {
    const ready = def.current && def.current_ready;
    const verdict = def.running_job ? status({ kind: "busy", label: S("harness.installing") })
      : ready ? status({ kind: "ok", label: S("harness.installed", { version: def.current }) })
      : def.current ? status({ kind: "danger", label: S("harness.broken") }) : status({ kind: "neutral", label: S("harness.not_installed") });
    const subtitle = [def.summary, def.needs_node ? (def.node_ok === false ? S("harness.node_bad", { range: def.needs_node }) : null) : null, def.update_available ? S("harness.update_notice", { version: def.newest_eligible }) : null].filter(Boolean).join(" · ");
    const suffix = [verdict];
    const main = !def.current || def.update_available;
    if (main) {
      suffix.push(button({ label: def.current ? S("harness.update", { version: def.newest_eligible }) : S("harness.install", { name: def.name }), variant: "suggested", size: "sm", disabled: !overview.platform || !!def.running_job,
        onClick: () => openInstall(ctx, S, def, { version: def.current ? def.newest_eligible : null, onDone: reload }) }));
    }
    const items = [];
    const eligible = def.versions.filter((v) => v.eligible && !v.installed);
    if (def.current && eligible.length && !def.update_available) items.push({ label: S("harness.install_other"), icon: "download", onSelect: () => openInstall(ctx, S, def, { version: eligible[0].version, onDone: reload }) });
    if (def.previous) items.push({ label: S("harness.rollback", { version: def.previous }), icon: "refresh", onSelect: () => api.rollback(def.id).then(reload).catch(failed) });
    for (const version of def.installed.filter((v) => v !== def.current && v !== def.previous)) items.push({ label: S("harness.remove", { version }), icon: "trash", danger: true, onSelect: () => api.removeVersion(def.id, version).then(reload).catch(failed) });
    if (items.length) suffix.push(iconButton({ icon: "more", label: tr("set.h.menu", { name: def.name }), ariaHasPopup: "menu", onClick: (e) => openMenu(e.currentTarget, items, { align: "end" }) }));
    if (ready && ["claude", "codex"].includes(def.kind) && !overview.accounts.some((a) => a.kind === def.kind)) {
      suffix.push(button({ label: tr("set.h.connect"), variant: "suggested", size: "sm", onClick: () => openAddAccount(ctx, S, overview, { onDone: reload, method: "login", kind: def.kind }) }));
    }
    return row({ icon: "terminal", title: def.name, subtitle, suffix });
  });
  const found = h("div", { "aria-live": "polite" });
  harnessRows.push(row({ icon: "search", title: S("harness.scan"), onActivate: async () => {
    try {
      const { detected } = await api.detect();
      const hits = detected.filter((d) => d.found);
      found.replaceChildren(hits.length ? boxedList(hits.map((d) => row({ icon: "terminal", title: d.id, subtitle: `${S("harness.detected", { version: d.version || S("harness.version_unknown") })} ${d.path}`, whole: true })), { label: tr("set.h.found") }) : h("p", { class: "conn-note" }, tr("set.h.found.none")));
    } catch (error) { failed(error); }
  } }));
  const harnessGroup = group({ title: tr("set.h.group.harnesses"), description: tr("set.h.group.harnesses.text"), content: [boxedList(harnessRows, { label: tr("set.h.group.harnesses") }), found] });

  // ---- accounts ----
  const accountRows = overview.accounts.map((account) => row({
    icon: "user", title: account.label,
    subtitle: [tr("set.h.account.method", { kind: account.kind, method: tr(`set.h.account.method.${account.method}`) }), account.providers?.length ? S("account.covers", { providers: account.providers.join(", ") }) : null, account.used_by?.length ? S("account.used_by", { list: account.used_by.join(", ") }) : null, account.credentials_present ? null : S("account.no_credentials")].filter(Boolean).join(" · "),
    suffix: [status({ kind: account.credentials_present ? "ok" : "danger", label: account.credentials_present ? S("account.has_credentials") : S("account.no_credentials") }),
      iconButton({ icon: "trash", label: `${S("account.delete")} : ${account.label}`, onClick: () => confirmDelete(account.label, () => api.deleteAccount(account.id)) })],
  }));
  if (!accountRows.length) accountRows.push(row({ icon: "user", title: tr("set.h.accounts.empty") }));
  accountRows.push(row({ icon: "plus", title: S("account.add"), onActivate: () => openAddAccount(ctx, S, overview, { onDone: reload }) }));
  const accountGroup = group({ title: tr("set.h.group.accounts"), description: tr("set.h.group.accounts.text"), content: boxedList(accountRows, { label: tr("set.h.group.accounts") }) });

  function confirmDelete(name, run) {
    const go = button({ label: S("account.delete"), variant: "destructive", onClick: async () => {
      dialog.close();
      try { await run(); ctx.toast({ message: tr("set.h.deleted") }); reload(); } catch (error) { failed(error); }
    } });
    const dialog = openDialog({ title: tr("set.h.delete.confirm", { name }), body: h("p", null, tr("set.h.delete.text")), footer: [button({ label: tr("set.acc.cancel"), onClick: () => dialog.close() }), go] });
  }

  // ---- setups ----
  const results = new Map();
  const setupRows = overview.providers.filter((p) => p.kind !== "demo").map((p) => {
    const out = h("span", { class: "conn-result", role: "status", "aria-live": "polite" }, results.get(p.id) || "");
    const run = button({ label: S("provider.test"), size: "sm", onClick: async () => {
      run.disabled = true;
      out.textContent = S("test.running");
      try {
        const data = await api.testProvider(p.id);
        out.textContent = data.ok ? S("test.ok") + (data.report?.model ? ` ${modelName(data.report.model)}` : "") : explain(S, data.error || {}).title;
      } catch (error) { out.textContent = explain(S, error).title; }
      results.set(p.id, out.textContent);
      run.disabled = false;
    } });
    const subtitle = [p.default_model ? modelName(p.default_model) : S("provider.no_model"), p.executable_present === false ? S("provider.program_missing") : null, p.credentials_present === false ? S("provider.no_credentials") : null].filter(Boolean).join(" · ");
    return row({ icon: "sliders", title: p.label, subtitle, suffix: [out, run, iconButton({ icon: "trash", label: `${S("provider.delete")} : ${p.label}`, onClick: () => confirmDelete(p.label, () => api.deleteProvider(p.id)) })] });
  });
  if (!setupRows.length) setupRows.push(row({ icon: "sliders", title: tr("set.h.setups.empty") }));
  setupRows.push(row({ icon: "plus", title: tr("set.h.new"), onActivate: newSetup }));
  const setupGroup = group({ title: tr("set.h.group.setups"), description: tr("set.h.group.setups.text"), content: boxedList(setupRows, { label: tr("set.h.group.setups") }) });

  function newSetup() {
    const usable = overview.harnesses.filter((d) => d.current && d.current_ready && overview.accounts.some((a) => a.kind === d.kind && a.credentials_present));
    if (!usable.length) return void ctx.toast({ message: tr("set.h.new.none") });
    const harness = select(usable.map((d) => ({ value: d.kind, label: d.name })), { value: usable[0].kind });
    const account = select([], {});
    const fill = () => account.replaceChildren(...overview.accounts.filter((a) => a.kind === harness.value && a.credentials_present).map((a) => h("option", { value: a.id }, a.label)));
    harness.addEventListener("change", fill);
    fill();
    const model = input("text", { placeholder: tr("hx.model.placeholder"), maxlength: "100", autocomplete: "off", spellcheck: "false" });
    const problem = h("div", { "aria-live": "polite" });
    const save = button({ label: S("bind.save"), variant: "suggested", onClick: async () => {
      save.disabled = true;
      try {
        const def = usable.find((d) => d.kind === harness.value);
        await api.bind({ harness: def.id, account: account.value, model: model.value.trim() || null });
        dialog.close();
        ctx.toast({ message: tr("set.h.new.saved") });
        reload();
      } catch (error) {
        const e = explain(S, error);
        problem.replaceChildren(banner({ kind: "danger", inline: true, text: [e.title, e.detail].filter(Boolean).join(" ") }));
        save.disabled = false;
      }
    } });
    const dialog = openDialog({ title: tr("set.h.new"), body: [field({ label: tr("set.h.new.harness"), control: harness }), field({ label: tr("set.h.new.account"), control: account }), field({ label: S("bind.model"), control: model, hint: S("bind.model_hint") }), problem], footer: [button({ label: tr("set.acc.cancel"), onClick: () => dialog.close() }), save] });
  }

  const addAccount = (method) => openAddAccount(ctx, S, overview, { onDone: reload, method });
  const legacy = legacyGroup(ctx, S, { onChanged: reload, addKey: () => addAccount("key"), openLogin: () => addAccount("login") });
  legacy.load(overview);

  root.replaceChildren(
    h("header", { class: "set-subhead" }, iconButton({ icon: "arrowL", label: tr("set.back"), href: "#/settings" }), h("div", null, h("h2", null, tr("set.harness.title")), h("p", null, tr("set.harness.text")))),
    ...(overview.platform ? [] : [banner({ kind: "warn", inline: true, text: tr("set.h.platform") })]),
    harnessGroup, accountGroup, setupGroup, legacy.el);
}
