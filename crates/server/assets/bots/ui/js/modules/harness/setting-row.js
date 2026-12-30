// SPDX-License-Identifier: AGPL-3.0-only
// One row of a settings list that can be inherited from a parent folder: the title, a chip that says
// where the value comes from, the value or its editor, and the two actions "Override here" and
// "Back to inherited". Used by every Config group and by the tree view.

/**
 * settingRow(ui, tr, {
 *   name,               // accessible name of the setting ("Model")
 *   hint,               // one line under the title (optional)
 *   state,              // { kind: "own" | "inherited" | "unset", from }  (see inherit.js stateOf)
 *   labelOf,            // folder id to its label
 *   display,            // node or text shown while the value is inherited or unset
 *   control,            // node shown while the value is set here
 *   onOverride,         // () => void, "Override here" or "Set here"
 *   onRevert,           // () => void, "Back to inherited"; omit when nothing above can be inherited
 *   reach,              // number of folders below that follow this value (own only)
 *   busy,
 * }) -> <li>
 */
export function settingRow(ui, tr, { name, hint, state, labelOf = (id) => id, display, control, onOverride, onRevert, reach = 0, busy = false, canInherit = true, revertLabel }) {
  const { h, chip, button } = ui;
  const head = h("div", { class: "cfg-head" }, h("span", { class: "body" }, h("span", { class: "rt" }, name), hint ? h("span", { class: "rs" }, hint) : null));
  if (state.kind === "inherited") head.append(chip({ label: tr("hx.inherited", { from: labelOf(state.from) }), icon: "tree", outline: true }));
  else if (state.kind === "own" && canInherit && onRevert) head.append(chip({ label: tr("hx.own"), outline: true }));
  const body = h("div", { class: "cfg-ctl" });
  if (state.kind === "own") {
    body.append(control);
    if (onRevert) body.append(button({ label: revertLabel || tr("hx.revert"), variant: "flat", size: "sm", ariaLabel: revertLabel ? `${revertLabel} : ${name}` : tr("hx.revert.label", { name }), disabled: busy, onClick: onRevert }));
  } else {
    body.append(h("div", { class: "cfg-value" }, display ?? tr("hx.unset")));
    if (onOverride) body.append(button({ label: state.kind === "unset" ? tr("hx.define") : tr("hx.override"), variant: "flat", size: "sm", ariaLabel: state.kind === "unset" ? tr("hx.define.label", { name }) : tr("hx.override.label", { name }), disabled: busy, onClick: onOverride }));
  }
  const row = h("li", { class: "row cfg-row", "data-state": state.kind }, head, body);
  if (state.kind === "own" && reach > 0) row.append(h("p", { class: "cfg-reach" }, tr("hx.reach", { n: reach })));
  return row;
}
