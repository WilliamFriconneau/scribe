// SPDX-License-Identifier: AGPL-3.0-only
// Task source, repository link, code options and budget. Contracts (not served yet):
//   `todo-source`: own value "native" | "git" | "none", inherited
//   `repository`:  own value { repo: "owner/name", branch: string|null, write: bool }, per folder
//   `budget`:      own value number (tokens per session), inherited
// Code options appear only for a folder linked to a repository.

import { settingRow } from "../harness/setting-row.js";
import { contract } from "./contract.js";

/** `owner/name` from `owner/name` or a GitHub address. `null` when it is neither. */
export function parseRepo(text) {
  const value = String(text).trim().replace(/\.git$/, "").replace(/\/+$/, "");
  const match = /^(?:https:\/\/github\.com\/)?([A-Za-z0-9][A-Za-z0-9-]{0,38})\/([A-Za-z0-9._-]{1,100})$/.exec(value);
  return match ? `${match[1]}/${match[2]}` : null;
}

export function tasksGroups(ctx, folderId, labelOf, { onSoon, refreshAll }) {
  const { ui } = ctx;
  const { h, boxedList, row, group, select, input, toggleSwitch, field, button, skeleton, openDialog } = ui;
  const tr = ctx.t;
  const source = contract(ctx, { name: "todo-source", path: "todo-source", inherits: true });
  const repository = contract(ctx, { name: "repository", path: "repository" });
  const budget = contract(ctx, { name: "budget", path: "budget", inherits: true });
  const codeSlot = h("div");
  const taskSlot = h("div", null, skeleton({ rows: 2 }));
  const budgetSlot = h("div");
  const hasParent = Boolean(ctx.folder?.parent);

  async function linkDialog(current) {
    const entry = input("text", { value: current?.repo || "", placeholder: tr("config.link.placeholder"), autocomplete: "off", spellcheck: "false", autocapitalize: "off", maxlength: "200" });
    const wrap = field({ label: tr("config.link.field"), control: entry, hint: tr("config.link.note") });
    const go = button({ label: tr("config.link.submit"), variant: "suggested", onClick: async () => {
      const repo = parseRepo(entry.value);
      wrap.querySelector(".err")?.remove();
      if (!repo) {
        entry.setAttribute("aria-invalid", "true");
        wrap.append(h("span", { class: "err", role: "alert" }, tr("config.link.bad")));
        entry.focus();
        return;
      }
      dialog.close(true);
      try {
        await repository.put(folderId, { repo, branch: current?.branch || null, write: current?.write ?? false });
        ctx.toast({ message: tr("config.link.done") });
      } catch {
        ctx.toast({ message: tr("hx.save.failed") });
      }
      refreshAll();
    } });
    const dialog = openDialog({ title: tr("config.link.title"), body: [h("p", null, tr("config.link.text")), wrap], footer: [button({ label: ctx.t("a.cancel"), onClick: () => dialog.close() }), go] });
    entry.addEventListener("keydown", (event) => event.key === "Enter" && go.click());
  }

  async function draw() {
    const [src, repo, bud] = await Promise.all([source.get(folderId), repository.get(folderId), budget.get(folderId)]);
    if (src.soon || repo.soon || bud.soon) onSoon?.();
    const linked = repo.own;

    // --- code options: only for a folder linked to a repository ---
    if (linked) {
      const branch = input("text", { value: linked.branch || "", placeholder: "main", maxlength: "100", autocomplete: "off", spellcheck: "false" });
      branch.addEventListener("change", () => repository.put(folderId, { ...linked, branch: branch.value.trim() || null }).catch(() => ctx.toast({ message: tr("hx.save.failed") })));
      const write = toggleSwitch({ label: tr("config.code.write"), checked: !!linked.write, onChange: (checked) => repository.put(folderId, { ...linked, write: checked }).catch(() => ctx.toast({ message: tr("hx.save.failed") })) });
      codeSlot.replaceChildren(group({
        title: tr("config.code.title"),
        content: boxedList([
          row({ icon: "branch", title: tr("config.code.repo"), subtitle: linked.repo, suffix: [
            button({ label: tr("config.code.change"), variant: "flat", size: "sm", ariaLabel: `${tr("config.code.change")} : ${linked.repo}`, onClick: () => linkDialog(linked) }),
            button({ label: tr("config.code.unlink"), variant: "flat", size: "sm", ariaLabel: `${tr("config.code.unlink")} : ${linked.repo}`, onClick: async () => {
              await repository.put(folderId, null).catch(() => {});
              if (src.own === "git") await source.put(folderId, null).catch(() => {});
              ctx.toast({ message: tr("config.link.removed") });
              refreshAll();
            } }),
          ] }),
          h("li", { class: "row cfg-row" }, field({ label: tr("config.code.branch"), control: branch, hint: tr("config.code.branch.hint") })),
          row({ title: tr("config.code.write"), subtitle: tr("config.code.write.text"), suffix: write }),
        ], { label: tr("config.code.title") }),
      }));
    } else codeSlot.replaceChildren();

    // --- task source ---
    const value = src.effective.value;
    const state = src.own ? { kind: "own", from: folderId } : value ? { kind: "inherited", from: src.effective.from } : { kind: "unset", from: null };
    const choose = select([
      { value: "native", label: tr("config.tasks.native") },
      { value: "git", label: linked ? tr("config.tasks.git") : tr("config.tasks.git.off"), disabled: !linked },
      { value: "none", label: tr("config.tasks.none") },
    ], { value: src.own || "native", "aria-label": tr("config.tasks.source") });
    choose.querySelector('option[value="git"]').disabled = !linked;
    choose.addEventListener("change", async () => {
      await source.put(folderId, choose.value).catch(() => ctx.toast({ message: tr("hx.save.failed") }));
      refreshAll();
    });
    const label = (v) => (v ? tr(`config.tasks.${v}`) : tr("config.tasks.none.value"));
    const rows = [settingRow(ui, tr, {
      name: tr("config.tasks.source"), state, labelOf, display: label(value), control: choose,
      onOverride: async () => { await source.put(folderId, value || "native").catch(() => {}); refreshAll(); },
      onRevert: hasParent ? async () => { await source.put(folderId, null).catch(() => {}); refreshAll(); } : undefined,
    })];
    if (!linked) rows.push(row({ icon: "branch", title: tr("config.tasks.link"), subtitle: tr("config.tasks.link.text"), onActivate: () => linkDialog(null) }));
    taskSlot.replaceChildren(boxedList(rows, { label: tr("config.tasks.title") }));

    // --- budget ---
    const bState = bud.own ? { kind: "own", from: folderId } : bud.effective.value ? { kind: "inherited", from: bud.effective.from } : { kind: "unset", from: null };
    const cap = input("number", { value: bud.own ?? "", min: "1000", step: "1000", inputmode: "numeric", "aria-label": tr("config.budget.field") });
    cap.addEventListener("change", async () => {
      const n = Math.round(Number(cap.value));
      await budget.put(folderId, Number.isFinite(n) && n > 0 ? n : null).catch(() => ctx.toast({ message: tr("hx.save.failed") }));
      refreshAll();
    });
    budgetSlot.replaceChildren(boxedList([settingRow(ui, tr, {
      name: tr("config.budget.name"), hint: tr("config.budget.hint"), state: bState, labelOf,
      display: bud.effective.value ? tr("config.budget.value", { n: ctx.i18n.number(bud.effective.value) }) : tr("config.budget.unset"),
      control: cap,
      onOverride: async () => { await budget.put(folderId, bud.effective.value || 200000).catch(() => {}); refreshAll(); },
      onRevert: hasParent ? async () => { await budget.put(folderId, null).catch(() => {}); refreshAll(); } : undefined,
    })], { label: tr("config.budget.title") }));
  }
  draw().catch(() => taskSlot.replaceChildren(h("p", { class: "cfg-result" }, tr("config.error.text"))));
  return {
    redraw: draw,
    code: codeSlot,
    tasks: group({ title: tr("config.tasks.title"), description: tr("config.tasks.text"), content: taskSlot }),
    budget: group({ title: tr("config.budget.title"), content: budgetSlot }),
  };
}
