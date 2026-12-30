// SPDX-License-Identifier: AGPL-3.0-only
// "Mode" of the folder's bot: planner, executor or hybrid. Not inherited as a value: the default
// comes from the position in the tree (a root folder or a folder with sub-folders plans, a leaf is
// hybrid), and a folder can replace it. Contract `mode` (the field lands with the prompt
// organisation work): own value "plan" | "exec" | "hybrid", per folder. A fixture holds it until then.

import { settingRow } from "../harness/setting-row.js";
import { contract } from "./contract.js";

export const MODES = ["plan", "exec", "hybrid"];

/** The default role and why: `{ mode, why }` with why `root`, `parent` or `leaf`. */
export function defaultMode(folder) {
  if (!folder?.parent) return { mode: "plan", why: "root" };
  if ((folder.node?.children || []).length > 0) return { mode: "plan", why: "parent" };
  return { mode: "hybrid", why: "leaf" };
}

export function modeGroup(ctx, folderId, labelOf, { onSoon }) {
  const { ui } = ctx;
  const { h, group, boxedList, select, skeleton } = ui;
  const tr = ctx.t;
  const store = contract(ctx, { name: "mode", path: "mode" });
  const slot = h("div", null, skeleton({ rows: 1 }));
  const section = group({ title: tr("config.mode.title"), description: tr("config.mode.text"), content: slot });
  const fallback = defaultMode(ctx.folder);

  async function draw() {
    const data = await store.get(folderId);
    if (data.soon) onSoon?.();
    const own = MODES.includes(data.own) ? data.own : null;
    const value = own || fallback.mode;
    const explain = h("p", { class: "cfg-reach" }, tr(`config.mode.${value}.text`));
    const control = select(MODES.map((mode) => ({ value: mode, label: tr(`config.mode.${mode}`) })), { value, "aria-label": tr("config.mode.name") });
    control.addEventListener("change", async () => {
      await store.put(folderId, control.value).catch(() => ctx.toast({ message: tr("hx.save.failed") }));
      draw();
    });
    const li = settingRow(ui, tr, {
      name: tr("config.mode.name"), state: own ? { kind: "own", from: folderId } : { kind: "default", from: null }, labelOf,
      display: h("span", null, tr(`config.mode.${fallback.mode}`), ` · ${tr("config.mode.default", { why: tr(`config.mode.why.${fallback.why}`) })}`),
      control,
      onOverride: async () => { await store.put(folderId, fallback.mode).catch(() => {}); draw(); },
      onRevert: async () => { await store.put(folderId, null).catch(() => {}); draw(); },
      revertLabel: tr("config.mode.revert"),
    });
    li.append(explain);
    slot.replaceChildren(boxedList([li], { label: tr("config.mode.title") }));
  }
  draw().catch(() => slot.replaceChildren(h("p", { class: "cfg-result" }, tr("config.error.text"))));
  return section;
}
