// SPDX-License-Identifier: AGPL-3.0-only
// "Import from the previous tool": shows the names of the provider keys found in the key store of the
// previous tool, imports the ticked ones when the server can read the store, and otherwise gives the
// exact command for the person who administers the machine. Never shows or sends a key value.

import { explain, harnessApi } from "../harness/data.js";

export function legacyGroup(ctx, S, { onChanged, addKey, openLogin }) {
  const { ui } = ctx;
  const { h, button, banner, group, boxedList, row, toggleSwitch, skeleton, chip } = ui;
  const tr = ctx.t;
  const api = harnessApi(ctx.api);
  const slot = h("div", { class: "set-legacy" }, skeleton({ rows: 1 }));
  const section = group({ title: tr("set.legacy.title"), description: tr("set.legacy.text"), content: slot });
  const picked = new Set();

  const commandBlock = (command) => h("div", { class: "conn-codewrap" }, h("pre", { class: "conn-code", tabindex: "0" }, command),
    button({ label: ctx.t("conn.cli.copy"), icon: "copy", variant: "flat", size: "sm", onClick: async (e) => { try { await navigator.clipboard.writeText(command); e.currentTarget.querySelector("span").textContent = ctx.t("conn.cli.copied"); } catch { ctx.toast({ message: ctx.t("conn.cli.copy.failed") }); } } }));

  function drawReport(state, report, extra = []) {
    const entries = report?.found || [];
    const rows = entries.map((entry) => {
      const sw = toggleSwitch({ label: tr("set.legacy.tick", { name: entry.name }), checked: picked.has(entry.name), disabled: entry.imported, onChange: (on) => (on ? picked.add(entry.name) : picked.delete(entry.name)) });
      const status = entry.imported ? tr("set.legacy.imported") : entry.error ? tr("set.legacy.error") : entry.present_before ? tr("set.legacy.present") : null;
      return row({ icon: "key", title: h("span", { class: "conn-toolname" }, entry.name), subtitle: [tr("set.legacy.provider", { provider: entry.provider }), entry.error].filter(Boolean).join(" · "), suffix: [status ? chip({ label: status, outline: true }) : null, sw] });
    });
    const parts = [...extra];
    if (report) {
      parts.push(h("h4", { class: "set-h" }, tr("set.legacy.found")));
      if (report.dry_run) parts.push(h("p", { class: "conn-note" }, tr("set.legacy.dry")));
      parts.push(rows.length ? boxedList(rows, { label: tr("set.legacy.found") }) : h("p", { class: "conn-note" }, tr("set.legacy.none")));
      if (report.ignored) parts.push(h("p", { class: "conn-note" }, tr("set.legacy.ignored", { n: report.ignored })));
    }
    parts.push(h("p", { class: "conn-note" }, tr("set.legacy.subscriptions")));
    const actions = h("div", { class: "conn-actions" }, button({ label: tr("set.legacy.look"), onClick: () => run(true) }));
    if (entries.length) actions.append(button({ label: tr("set.legacy.run"), variant: "suggested", onClick: () => run(false) }));
    for (const kind of ["claude", "codex"]) {
      const harness = (state.overview?.harnesses || []).find((e) => e.kind === kind && e.current_ready);
      if (harness) actions.append(button({ label: S("login.start", { name: harness.name }), variant: "flat", onClick: () => openLogin() }));
    }
    parts.push(actions);
    slot.replaceChildren(...parts);
  }

  async function run(dry) {
    const names = dry ? [] : [...picked];
    if (!dry && !names.length) return ctx.toast({ message: tr("set.legacy.nothing") });
    try {
      const data = await api.legacyRun({ names, dry_run: dry });
      if (data.needs_privilege) {
        drawReport(state, state.report, [banner({ kind: "info", inline: true, text: tr("set.legacy.privilege") }), h("p", { class: "set-h" }, tr("set.legacy.command")), commandBlock(data.command)]);
        return;
      }
      state.report = data.report;
      for (const entry of data.report.found) if (!entry.present_before && !entry.imported && !dry) picked.add(entry.name);
      if (!dry) {
        ctx.toast({ message: tr("set.legacy.done", { n: data.report.found.filter((e) => e.imported).length }) });
        onChanged();
      } else for (const entry of data.report.found) if (!entry.present_before) picked.add(entry.name);
      drawReport(state, state.report);
    } catch (error) {
      ctx.toast({ message: `${tr("set.legacy.failed")} ${explain(S, error).detail}`.trim() });
    }
  }

  const state = { report: null, overview: null };
  async function load(overview) {
    state.overview = overview;
    try {
      const data = await api.legacy();
      if (!data.configured) return slot.replaceChildren(banner({ kind: "info", inline: true, text: tr("set.legacy.unconfigured") }), h("div", { class: "conn-actions" }, button({ label: S("account.add"), onClick: addKey })), h("p", { class: "conn-note" }, tr("set.legacy.subscriptions")));
      state.report = data.report;
      for (const entry of data.report?.found || []) if (!entry.present_before && !entry.imported) picked.add(entry.name);
      drawReport(state, state.report, data.readable ? [] : [h("p", { class: "conn-note" }, tr("set.legacy.privilege")), commandBlock(data.command)]);
    } catch {
      slot.replaceChildren();
    }
  }
  return { el: section, load };
}
