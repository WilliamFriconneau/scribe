// SPDX-License-Identifier: AGPL-3.0-only
// Assigning an assistant to a branch: the dialog (assistant, model, effort and "what will change"),
// and the picker used with a keyboard or a phone instead of dragging.

import { h } from "../../core/dom.js";
import { icon } from "../../icons.js";
import { resolveBinding, resolveMode, defaultMode, previewAssignment, norm, descendants, shorten, MODES } from "./model.js";

const MAX_NAMES = 8;

function names(model, ids) {
  const shown = ids.slice(0, MAX_NAMES).map((id) => model.byId.get(id).label);
  return shown.join(", ") + (ids.length > MAX_NAMES ? " …" : "");
}

export function efforts(kinds, provider) {
  return kinds.find((k) => k.kind === provider?.kind)?.efforts || [];
}

export function openAssign({ ctx, L, model, id, providers, kinds, assistantId, modeEditable = true, rolesLibrary = [], rolesEditable = true, onApply }) {
  const { ui } = ctx;
  const folder = model.byId.get(id);
  if (!providers.length) {
    return ui.openDialog({
      title: L("tree.assign.title", { name: shorten(folder.label) }),
      body: ui.statusPage({ icon: "plug", title: L("tree.none.title"), text: L("tree.none.text"), action: { label: L("tree.none.action"), href: "#/settings/harnesses" }, compact: true }),
    });
  }
  const current = resolveBinding(model, id);
  let provider = providers.find((p) => p.id === (assistantId || current?.provider)) || providers[0];
  const same = () => current && current.provider === provider.id;
  const labelOf = (providerId) => providers.find((p) => p.id === providerId)?.label || providerId;

  const assistant = ui.select(providers.map((p) => ({ value: p.id, label: p.label })), { value: provider.id });
  const modelInput = ui.input("text", { list: "tree-models", autocomplete: "off", spellcheck: "false", maxlength: "100" });
  const datalist = h("datalist", { id: "tree-models" });
  const effort = ui.select([], {});
  const modeOptions = [{ value: "", label: L("tree.mode.default", { mode: L(`tree.mode.${defaultMode(model, id)}`) }) }, ...MODES.map((value) => ({ value, label: L(`tree.mode.${value}`) }))];
  const modeSelect = ui.select(modeOptions, { value: resolveMode(model, id).explicit ? resolveMode(model, id).mode : "" });
  modeSelect.disabled = !modeEditable;
  const modeHelp = h("ul", { class: "tv-modes" }, MODES.map((value) => h("li", null, h("b", null, `${L(`tree.mode.${value}`)} : `), L(`tree.mode.${value}.help`))));
  const chosenRoles = new Set(folder.roles || []);
  const rolesBox = h("fieldset", { class: "tv-rolebox" }, h("legend", null, L("tree.roles.label")),
    ...(rolesLibrary.length ? rolesLibrary.map((role) => {
      const box = h("input", { type: "checkbox", class: "check", checked: chosenRoles.has(role.id), disabled: !rolesEditable, onchange: () => {
        if (box.checked) chosenRoles.add(role.id);
        else chosenRoles.delete(role.id);
        drawPreview();
      } });
      return h("label", { class: "tv-check" }, box, h("span", null, role.label));
    }) : [h("p", { class: "caption" }, L("tree.roles.empty"))]),
    h("p", { class: "caption" }, L("tree.roles.help")));
  const preview = h("div", { class: "tv-preview" });
  const error = h("p", { class: "err", role: "alert", hidden: true });

  const fillProvider = () => {
    modelInput.value = (same() && current.model) || provider.default_model || "";
    const known = new Set([provider.default_model, ...[...model.byId.values()].filter((f) => f.own?.provider === provider.id).map((f) => f.own.model)].filter(Boolean));
    datalist.replaceChildren(...[...known].map((value) => h("option", { value })));
    const list = efforts(kinds, provider);
    effort.replaceChildren(h("option", { value: "" }, L("tree.assign.effort.default")), ...list.map((value) => h("option", { value }, value)));
    effort.value = same() && current.effort && list.includes(current.effort) ? current.effort : provider.effort && list.includes(provider.effort) ? provider.effort : "";
    drawPreview();
  };

  const drawPreview = () => {
    const change = previewAssignment(model, id);
    const rows = [
      ui.row({ icon: "tree", title: L("tree.preview.use", { n: 1 + change.inherit.length, name: provider.label }), subtitle: folder.label + (change.inherit.length ? `, ${names(model, change.inherit)}` : ""), clamp: 3 }),
    ];
    const sameRoles = (folder.roles || []).length === chosenRoles.size && (folder.roles || []).every((r) => chosenRoles.has(r));
    if (chosenRoles.size && !sameRoles) {
      const roleChange = previewAssignment(model, id, (entry) => entry.roles.length > 0);
      rows.push(ui.row({ icon: "tree", title: L("tree.preview.roles", { n: 1 + roleChange.inherit.length }), subtitle: folder.label + (roleChange.inherit.length ? `, ${names(model, roleChange.inherit)}` : ""), clamp: 3 }));
      if (roleChange.keep.length) rows.push(ui.row({ icon: "lock", title: L("tree.preview.rolekeep", { n: roleChange.keep.length }), subtitle: names(model, roleChange.keep), clamp: 3 }));
    }
    if (change.keep.length) {
      rows.push(ui.row({ icon: "lock", title: L("tree.preview.keep", { n: change.keep.length }), subtitle: change.keep.slice(0, MAX_NAMES).map((key) => `${model.byId.get(key).label} (${labelOf(model.byId.get(key).own.provider)})`).join(", ") + (change.keep.length > MAX_NAMES ? " …" : "") + (change.shadowed > change.keep.length ? ` · ${L("tree.preview.below", { n: change.shadowed - change.keep.length })}` : ""), clamp: 3 }));
    } else if (!descendants(model, id).length) {
      rows.push(ui.row({ icon: "info", title: L("tree.preview.leaf") }));
    }
    preview.replaceChildren(h("h3", { class: "heading" }, L("tree.preview.title")), ui.boxedList(rows));
  };

  assistant.addEventListener("change", () => {
    provider = providers.find((p) => p.id === assistant.value) || provider;
    fillProvider();
  });
  fillProvider();

  const apply = ui.button({ label: L("tree.assign.apply"), variant: "suggested", onClick: async () => {
    apply.disabled = true;
    error.hidden = true;
    try {
      await onApply(id, { provider: provider.id, model: modelInput.value.trim() || null, effort: effort.value || null, ...(modeEditable ? { mode: modeSelect.value || null } : { mode: folder.mode }), ...(rolesEditable ? { roles: [...chosenRoles] } : { roles: folder.roles }) });
      dialog.close(true);
    } catch (failure) {
      error.textContent = failure?.message || L("tree.error.apply");
      error.hidden = false;
      apply.disabled = false;
    }
  } });
  const cancel = ui.button({ label: L("a.cancel"), onClick: () => dialog.close() });
  const dialog = ui.openDialog({
    title: L("tree.assign.title", { name: shorten(folder.label) }),
    body: h("div", { class: "tv-assign" },
      ui.field({ label: L("tree.assign.assistant"), control: assistant }),
      h("div", { class: "two" }, ui.field({ label: L("tree.assign.model"), control: modelInput, hint: L("tree.assign.model.hint") }), ui.field({ label: L("tree.assign.effort"), control: effort })),
      ui.field({ label: L("tree.mode.label"), control: modeSelect, hint: modeEditable ? undefined : L("tree.mode.unsupported") }), modeHelp, rolesBox,
      datalist, preview, error),
    footer: [cancel, apply],
    wide: true,
  });
  return dialog;
}

/** Keyboard and phone alternative to dragging: pick the branch for an assistant from a list. */
export function openPickBranch({ ctx, L, model, order, provider, onPick }) {
  const { ui } = ctx;
  const query = ui.input("search", { autocomplete: "off", "aria-label": L("tree.search"), placeholder: L("tree.search") });
  const list = h("ul", { class: "boxed tv-pick" });
  const entries = order.map((id) => {
    const folder = model.byId.get(id);
    const button = h("button", { type: "button", class: "row-hit", onclick: () => {
      dialog.close();
      onPick(id);
    } }, h("span", { class: "prefix" }, icon("folder")), h("span", { class: "body" }, h("span", { class: "rt clamp-1", "data-tip": folder.label }, folder.label)));
    button.style.paddingLeft = `calc(var(--g2) + ${folder.depth * 14}px)`;
    return { id, folder, el: h("li", { class: "row activatable" }, button) };
  });
  list.append(...entries.map((e) => e.el));
  query.addEventListener("input", () => {
    const needle = norm(query.value).trim();
    for (const e of entries) e.el.hidden = Boolean(needle) && !norm(e.folder.label).includes(needle);
  });
  const dialog = ui.openDialog({
    title: L("tree.pick.title", { name: shorten(provider.label) }),
    body: h("div", { class: "tv-pickbody" }, h("p", null, L("tree.pick.text")), query, list),
    initialFocus: "input",
  });
  return dialog;
}
