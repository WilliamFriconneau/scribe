// SPDX-License-Identifier: AGPL-3.0-only
// "Browser" group: grant, domain allow and block lists, session (isolated or a saved profile).
// Contract `browser` (not served yet, #294): own value
//   { granted: bool, allow: [domain], block: [domain], session: "isolated" | "profile:<name>" }
// inherited along the tree like the other settings.

import { whyFailed } from "../../core/errors.js";
import { settingRow } from "../harness/setting-row.js";
import { contract } from "./contract.js";

const DOMAIN = /^(?=.{1,253}$)([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}$/;

/** Domains typed one per line: lower case, trimmed, duplicates dropped. Returns `{ list, bad }`. */
export function parseDomains(text) {
  const list = [];
  let bad = null;
  for (const raw of String(text).split(/\r?\n/)) {
    const value = raw.trim().toLowerCase().replace(/^\*\./, "");
    if (!value) continue;
    if (!DOMAIN.test(value)) bad ??= raw.trim().slice(0, 80);
    else if (!list.includes(value)) list.push(value);
  }
  return { list, bad };
}

export function browserGroup(ctx, folderId, labelOf, { onSoon }) {
  const { ui } = ctx;
  const { h, boxedList, group, toggleSwitch, textarea, field, select, skeleton } = ui;
  const tr = ctx.t;
  const store = contract(ctx, { name: "browser", path: "browser", inherits: true, served: false });
  const slot = h("div", null, skeleton({ rows: 1 }));
  const section = group({ title: tr("config.browser.title"), description: tr("config.browser.text"), content: slot });

  async function draw() {
    const profiles = (await contract(ctx, { name: "browser-profiles", path: "browser/profiles", served: false }).get(folderId).catch(() => null))?.effective?.value || [];
    const data = await store.get(folderId);
    if (data.soon) onSoon?.();
    const value = data.effective.value;
    const own = data.own;
    const hasParent = !own ? false : (ctx.folder?.path || []).length > 1;
    const state = own ? { kind: "own", from: folderId } : value ? { kind: "inherited", from: data.effective.from } : { kind: "unset", from: null };
    const save = async (next) => {
      try {
        await store.put(folderId, next);
      } catch {
        ctx.toast({ message: tr("hx.save.failed") });
      }
      await draw();
    };
    const summary = (v) => {
      if (!v || !v.granted) return tr("config.browser.off");
      const domains = v.allow?.length || v.block?.length ? tr("config.browser.summary.domains", { allow: v.allow?.length || 0, block: v.block?.length || 0 }) : tr("config.browser.summary.all");
      return `${tr("config.browser.on")} · ${domains} · ${v.session?.startsWith("profile:") ? tr("config.browser.session.profile", { name: v.session.slice(8) }) : tr("config.browser.summary.session")}`;
    };
    const current = own || { granted: false, allow: [], block: [], session: "isolated" };
    const grant = toggleSwitch({ label: tr("config.browser.grant"), checked: !!current.granted, onChange: (granted) => save({ ...current, granted }) });
    const sessionSelect = select([
      { value: "isolated", label: tr("config.browser.session.isolated") },
      ...profiles.map((name) => ({ value: `profile:${name}`, label: tr("config.browser.session.profile", { name }) })),
    ], { value: current.session || "isolated" });
    sessionSelect.addEventListener("change", () => save({ ...current, session: sessionSelect.value }));
    const lists = [];
    for (const kind of ["allow", "block"]) {
      const area = textarea({ rows: 3, value: (current[kind] || []).join("\n"), spellcheck: "false", autocapitalize: "off", autocomplete: "off", maxlength: "4000" });
      const wrap = field({ label: tr(`config.browser.${kind}`), control: area, hint: tr(`config.browser.${kind}.hint`) });
      area.addEventListener("change", () => {
        const { list, bad } = parseDomains(area.value);
        wrap.querySelector(".err")?.remove();
        if (bad) {
          area.setAttribute("aria-invalid", "true");
          wrap.append(h("span", { class: "err", role: "alert" }, tr("config.browser.domain.bad", { value: bad })));
          return;
        }
        save({ ...current, [kind]: list });
      });
      lists.push(wrap);
    }
    const form = h("div", { class: "cfg-form" },
      h("label", { class: "cfg-inline" }, grant, h("span", null, tr("config.browser.grant"))),
      current.granted ? [...lists, field({ label: tr("config.browser.session"), control: sessionSelect, hint: tr("config.browser.session.hint") })] : null);
    const li = settingRow(ui, tr, {
      name: tr("config.browser.setting"), state, labelOf, display: summary(value), control: form,
      onOverride: () => save(value || { granted: true, allow: [], block: [], session: "isolated" }),
      onRevert: hasParent || ctx.folder?.parent ? () => save(null) : undefined,
    });
    slot.replaceChildren(boxedList([li], { label: tr("config.browser.title") }));
  }
  draw().catch((error) => slot.replaceChildren(h("p", { class: "cfg-result" }, whyFailed(error, tr("config.error.text"), tr("err.failed")))));
  return section;
}
