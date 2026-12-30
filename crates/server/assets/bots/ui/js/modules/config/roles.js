// SPDX-License-Identifier: AGPL-3.0-only
// "Roles" row of the Config tab: the roles the folder's bot wears (one or several), inherited like the
// harness binding, with a preview of what each adds. Roles come from the library (`roles` module).

import { settingRow } from "../harness/setting-row.js";
import { rolesStore } from "../roles/store.js";

export function rolesGroup(ctx, folderId, labelOf, { onSoon }) {
  const { ui } = ctx;
  const { h, group, boxedList, toggleSwitch, skeleton, button } = ui;
  const tr = ctx.t;
  const store = rolesStore(ctx);
  const slot = h("div", null, skeleton({ rows: 1 }));
  const section = group({ title: tr("roles.row.title"), description: tr("roles.row.text"), content: slot });
  const hasParent = Boolean(ctx.folder?.parent);

  async function draw() {
    const [{ data: roles, soon: soonList }, { data: worn, soon: soonWorn }] = await Promise.all([store.list(), store.worn(folderId)]);
    if (soonList || soonWorn) onSoon?.();
    const byId = new Map(roles.map((role) => [role.id, role]));
    const own = Array.isArray(worn.own) ? worn.own : null;
    const effective = (own || (Array.isArray(worn.effective?.value) ? worn.effective.value : [])).filter((id) => byId.has(id));
    const state = own ? { kind: "own", from: folderId } : worn.effective?.value ? { kind: "inherited", from: worn.effective.from } : { kind: "unset", from: null };
    const save = async (ids) => {
      try { await store.setWorn(folderId, ids); } catch { ctx.toast({ message: tr("hx.save.failed") }); }
      draw();
    };
    const preview = (role) => h("li", { class: "roles-preview" }, h("strong", null, role.name),
      h("span", null, tr("roles.row.adds", { laws: role.laws.length, truths: role.truths.length, skills: role.skills.length })),
      h("span", null, tr("roles.row.mode", { mode: tr(`config.mode.${role.mode || "hybrid"}`) })));
    const picks = roles.length ? roles.map((role) => h("label", { class: "cfg-inline" },
      toggleSwitch({ label: tr("roles.row.switch", { name: role.name }), checked: effective.includes(role.id), onChange: (on) => save(on ? [...effective, role.id] : effective.filter((id) => id !== role.id)) }),
      h("span", null, role.name))) : [h("p", { class: "cfg-result" }, tr("roles.row.empty"))];
    const li = settingRow(ui, tr, {
      name: tr("roles.row.name"), state, labelOf,
      display: effective.length ? effective.map((id) => byId.get(id).name).join(", ") : tr("roles.row.none"),
      control: h("div", { class: "cfg-form", role: "group", "aria-label": tr("roles.row.pick") }, ...picks),
      onOverride: () => save(effective),
      onRevert: hasParent ? () => save(null) : undefined,
    });
    if (effective.length) li.append(h("ul", { class: "roles-previews" }, effective.map((id) => preview(byId.get(id)))));
    slot.replaceChildren(boxedList([li], { label: tr("roles.row.title") }), h("div", { class: "cfg-foot" }, button({ label: tr("roles.row.library"), variant: "flat", size: "sm", href: "#/roles" })));
  }
  draw().catch(() => slot.replaceChildren(h("p", { class: "cfg-result" }, tr("config.error.text"))));
  return section;
}
