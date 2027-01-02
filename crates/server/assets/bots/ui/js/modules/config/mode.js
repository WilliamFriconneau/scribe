// SPDX-License-Identifier: AGPL-3.0-only
// "Mode" of the folder's bot: planner, executor or hybrid. Not inherited as a value: the default
// comes from the position in the tree (a root folder or a folder with sub-folders plans, a leaf is
// hybrid), and a folder can replace it. Read and written on the server (served.js): the mode the
// autonomy engine enforces and the prompt states.

import { whyFailed } from "../../core/errors.js";
import { settingRow } from "../harness/setting-row.js";
import { modeStore } from "./served.js";

export const MODES = ["plan", "exec", "hybrid"];

/** The default role and why: `{ mode, why }` with why `root`, `parent` or `leaf`. */
export function defaultMode(folder) {
  if (!folder?.parent) return { mode: "plan", why: "root" };
  if ((folder.node?.children || []).length > 0) return { mode: "plan", why: "parent" };
  return { mode: "hybrid", why: "leaf" };
}

export function modeGroup(ctx, folderId, labelOf) {
  const { ui } = ctx;
  const { h, group, boxedList, select, skeleton } = ui;
  const tr = ctx.t;
  const store = modeStore(ctx);
  const slot = h("div", null, skeleton({ rows: 1 }));
  const section = group({ title: tr("config.mode.title"), description: tr("config.mode.text"), content: slot });

  async function draw() {
    const data = await store.get(folderId);
    // The default is the server's reading of the place in the tree; the local one only fills in when it has no row.
    const fallback = !data.own && data.why && MODES.includes(data.effective.value) ? { mode: data.effective.value, why: data.why } : defaultMode(ctx.folder);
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
  draw().catch((error) => slot.replaceChildren(h("p", { class: "cfg-result" }, whyFailed(error, tr("config.error.text"), tr("err.failed")))));
  return section;
}
