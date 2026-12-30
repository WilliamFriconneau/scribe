// SPDX-License-Identifier: AGPL-3.0-only
// Global page "Roles": the library of permanent reusable profiles (list, create, duplicate, edit,
// delete) and the editor of one role (`#/roles/<id>`): identity, default engine and mode, tool
// ceiling, working method, laws, truths, skills, and the folders that wear it.

import harnessStrings from "../harness/strings.js";
import configStrings from "../config/strings.js";
import { describeProviders, harnessApi, quietAbort } from "../harness/data.js";
import strings from "./strings.js";
import { blankRole, rolesStore } from "./store.js";

const MODES = ["plan", "exec", "hybrid"];

export default {
  id: "roles",
  kind: "page",
  icon: "briefcase",
  titleKey: "page.roles.title",
  mount: quietAbort(async (container, ctx) => {
    const { ui } = ctx;
    const { h, icon, button, iconButton, chip, banner, skeleton, statusPage, boxedList, row, group, openMenu, openDialog } = ui;
    ctx.i18n.add(harnessStrings);
    ctx.i18n.add(configStrings);
    ctx.i18n.add(strings);
    ctx.useStyle(new URL("../harness/harness.css", import.meta.url));
    ctx.useStyle(new URL("../config/config.css", import.meta.url));
    ctx.useStyle(new URL("./roles.css", import.meta.url));
    const tr = ctx.t;
    const store = rolesStore(ctx);
    const root = h("div", { class: "module-root page roles-page" });
    container.append(root);
    root.append(h("div", { "aria-label": tr("roles.loading") }, skeleton({ rows: 3 })));
    const folderLabels = new Map((await ctx.api.tree({ signal: ctx.signal }).catch(() => ({ tree: [] }))).tree?.flatMap(function walk(node) { return [[node.id, node.label], ...(node.children || []).flatMap(walk)]; }) || []);

    let loaded;
    try {
      loaded = await store.list();
    } catch (error) {
      if (error?.name === "AbortError") throw error;
      root.replaceChildren(statusPage({ icon: "warn", title: tr("roles.error.title"), text: tr("roles.error.text"), action: { label: tr("a.retry"), onClick: () => ctx.router.go("#/roles") } }));
      return;
    }
    const { data: roles, soon } = loaded;
    const wantedId = ctx.route.rest?.[0];
    const soonNote = soon ? [banner({ kind: "info", inline: true, text: tr("roles.soon") })] : [];

    if (wantedId) {
      const role = wantedId === "new" ? blankRole(tr("roles.default.name")) : roles.find((r) => r.id === wantedId);
      if (!role) return void root.replaceChildren(statusPage({ icon: "briefcase", title: tr("roles.error.title"), text: tr("roles.error.text"), action: { label: tr("roles.back"), href: "#/roles" } }));
      await editor(role, soonNote);
      return;
    }
    list();

    // ---- the library ----
    function list() {
      const rows = roles.map((role) => {
        const n = role.worn_by.length;
        const sub = [tr("roles.row.sub", { laws: role.laws.length, truths: role.truths.length, skills: role.skills.length }), n ? tr("roles.row.worn", { n }) : tr("roles.row.worn.none")].join(" · ");
        const li = row({ icon: "briefcase", title: role.name, subtitle: role.description ? `${role.description} ${sub}` : sub, onActivate: () => ctx.router.go(`#/roles/${encodeURIComponent(role.id)}`), clamp: 1, suffix: [chip({ label: tr(`config.mode.${role.mode || "hybrid"}`), outline: true })], label: role.name });
        const menu = iconButton({ icon: "more", label: tr("roles.menu", { name: role.name }), ariaHasPopup: "menu", onClick: (e) => openMenu(e.currentTarget, [
          { label: tr("roles.edit"), icon: "edit", onSelect: () => ctx.router.go(`#/roles/${encodeURIComponent(role.id)}`) },
          { label: tr("roles.duplicate"), icon: "copy", onSelect: async () => { await store.duplicate(role).catch(() => ctx.toast({ message: tr("roles.save.failed") })); ctx.router.go("#/roles"); location.reload(); } },
          "-",
          { label: tr("roles.delete"), icon: "trash", danger: true, onSelect: () => confirmDelete(role) },
        ], { align: "end" }) });
        li.append(h("span", { class: "suffix roles-menu" }, menu));
        return li;
      });
      root.replaceChildren(
        h("header", { class: "set-subhead" }, h("div", null, h("h2", null, tr("roles.title")), h("p", null, tr("roles.intro"))), button({ label: tr("roles.new"), icon: "plus", variant: "suggested", href: "#/roles/new" })),
        ...soonNote,
        rows.length ? boxedList(rows, { label: tr("roles.title") }) : statusPage({ icon: "briefcase", title: tr("roles.empty.title"), text: tr("roles.empty.text"), compact: true }));
    }

    function confirmDelete(role) {
      const go = button({ label: tr("roles.delete"), variant: "destructive", onClick: async () => {
        dialog.close();
        await store.remove(role.id).catch(() => {});
        ctx.toast({ message: tr("roles.deleted") });
        location.reload();
      } });
      const dialog = openDialog({ title: tr("roles.delete.title"), body: h("p", null, tr("roles.delete.text", { name: role.name })), footer: [button({ label: tr("roles.cancel"), onClick: () => dialog.close() }), go] });
    }

    // ---- the editor of one role ----
    async function editor(role, notes) {
      const draft = structuredClone(role);
      const { field, input, textarea, select, toggleSwitch } = ui;
      const overview = await harnessApi(ctx.api).overview({ signal: ctx.signal }).catch(() => null);
      const servers = (await ctx.api.get("mcp-servers", { signal: ctx.signal }).catch(() => ({ servers: [] }))).servers || [];
      const providers = overview ? describeProviders(overview).filter((p) => p.kind !== "demo") : [];
      const problem = h("div", { "aria-live": "polite" });

      const name = input("text", { value: draft.name, maxlength: "80", autocomplete: "off" });
      name.addEventListener("input", () => { draft.name = name.value; });
      const description = textarea({ rows: 2, maxlength: "400" });
      description.value = draft.description;
      description.addEventListener("input", () => { draft.description = description.value; });
      const identity = group({ title: tr("roles.e.identity"), content: h("div", { class: "roles-card" }, field({ label: tr("roles.e.name"), control: name }), field({ label: tr("roles.e.description"), control: description })) });

      const mode = select(MODES.map((m) => ({ value: m, label: tr(`config.mode.${m}`) })), { value: draft.mode || "hybrid" });
      mode.addEventListener("change", () => { draft.mode = mode.value; });
      const provider = select([{ value: "", label: tr("roles.e.harness.none") }, ...providers.map((p) => ({ value: p.id, label: tr("hx.provider.label", { harness: p.harness?.name || p.kind, account: p.account?.label || p.label }) }))], { value: draft.provider || "" });
      provider.addEventListener("change", () => { draft.provider = provider.value || null; });
      const model = input("text", { value: draft.model || "", maxlength: "100", autocomplete: "off", spellcheck: "false" });
      model.addEventListener("input", () => { draft.model = model.value.trim(); });
      const effort = input("text", { value: draft.effort || "", maxlength: "40", autocomplete: "off" });
      effort.addEventListener("input", () => { draft.effort = effort.value.trim(); });
      const defaults = group({ title: tr("roles.e.defaults"), description: tr("roles.e.defaults.text"), content: h("div", { class: "roles-card" }, field({ label: tr("roles.e.mode"), control: mode }), field({ label: tr("roles.e.harness"), control: provider }), field({ label: tr("roles.e.model"), control: model }), field({ label: tr("roles.e.effort"), control: effort })) });

      const ceilingRows = servers.length ? servers.map((server) => row({ icon: "plug", title: server.name, clamp: 1, suffix: toggleSwitch({ label: tr("roles.e.ceiling.switch", { name: server.name }), checked: (draft.ceiling || []).includes(server.name), onChange: (on) => { draft.ceiling = on ? [...new Set([...(draft.ceiling || []), server.name])] : (draft.ceiling || []).filter((n) => n !== server.name); } }) })) : [row({ title: tr("roles.e.ceiling.none") })];
      const ceiling = group({ title: tr("roles.e.ceiling"), description: tr("roles.e.ceiling.text"), content: boxedList(ceilingRows, { label: tr("roles.e.ceiling") }) });

      const method = textarea({ rows: 4, maxlength: "4000" });
      method.value = draft.method || "";
      method.addEventListener("input", () => { draft.method = method.value; });
      const methodGroup = group({ title: tr("roles.e.method"), description: tr("roles.e.method.text"), content: h("div", { class: "roles-card" }, field({ label: tr("roles.e.method"), control: method, hideLabel: true })) });

      // laws and truths: a list of short texts (the Laws and Truths editors take over when they are shared)
      const textList = (key, titleKey, textKey) => {
        const slot = h("div");
        const draw = () => {
          const rows = draft[key].map((item, i) => {
            const entry = input("text", { value: item.text, maxlength: "500", autocomplete: "off", "aria-label": `${tr(titleKey)} ${i + 1}` });
            entry.addEventListener("input", () => { item.text = entry.value; });
            return h("li", { class: "row cfg-row roles-item" }, entry, iconButton({ icon: "trash", label: tr("roles.e.item.remove", { text: item.text.slice(0, 40) }), onClick: () => { draft[key].splice(i, 1); draw(); } }));
          });
          slot.replaceChildren(rows.length ? h("ul", { class: "boxed" }, rows) : h("p", { class: "conn-note" }, tr("roles.e.item.empty")),
            button({ label: tr("roles.e.item.add"), icon: "plus", variant: "flat", size: "sm", onClick: () => { draft[key].push({ id: `${key}-${Date.now()}`, text: "" }); draw(); slot.querySelector("li:last-child input")?.focus(); } }));
        };
        draw();
        return group({ title: tr(titleKey), description: tr(textKey), content: slot });
      };
      const laws = textList("laws", "roles.e.laws", "roles.e.laws.text");
      const truths = textList("truths", "roles.e.truths", "roles.e.truths.text");

      // skills: name, one-line description, text
      const skillSlot = h("div");
      const drawSkills = () => {
        const rows = draft.skills.map((skill, i) => row({ icon: "notes", title: skill.name, subtitle: skill.description, clamp: 1, onActivate: () => skillDialog(skill, i), label: skill.name,
          suffix: iconButton({ icon: "trash", label: tr("roles.e.skill.remove", { name: skill.name }), onClick: (e) => { e.stopPropagation(); draft.skills.splice(i, 1); drawSkills(); } }) }));
        rows.push(row({ icon: "plus", title: tr("roles.e.skill.add"), onActivate: () => skillDialog(null, -1) }));
        skillSlot.replaceChildren(boxedList(rows, { label: tr("roles.e.skills") }));
      };
      function skillDialog(skill, at) {
        const n = input("text", { value: skill?.name || "", maxlength: "80", autocomplete: "off" });
        const d = input("text", { value: skill?.description || "", maxlength: "200", autocomplete: "off" });
        const t = textarea({ rows: 6, maxlength: "6000" });
        t.value = skill?.text || "";
        const save = button({ label: tr("roles.e.skill.save"), variant: "suggested", onClick: () => {
          if (!n.value.trim()) return void n.setAttribute("aria-invalid", "true");
          const next = { id: skill?.id || `skill-${Date.now()}`, name: n.value.trim(), description: d.value.trim(), text: t.value };
          if (at >= 0) draft.skills[at] = next; else draft.skills.push(next);
          dialog.close();
          drawSkills();
        } });
        const dialog = openDialog({ title: skill ? skill.name : tr("roles.e.skill.add"), body: [field({ label: tr("roles.e.skill.name"), control: n }), field({ label: tr("roles.e.skill.description"), control: d }), field({ label: tr("roles.e.skill.text.field"), control: t })], footer: [button({ label: tr("roles.cancel"), onClick: () => dialog.close() }), save] });
      }
      drawSkills();
      const skills = group({ title: tr("roles.e.skills"), description: tr("roles.e.skills.text"), content: skillSlot });

      const wornBy = (role.worn_by || []).map((id) => row({ icon: "folder", title: folderLabels.get(id) || id, clamp: 1, onActivate: () => ctx.router.go(`#/f/${encodeURIComponent(id)}/config`), suffix: ui.icon("chevR") }));
      const worn = group({ title: tr("roles.e.worn"), description: tr("roles.e.worn.text"), content: wornBy.length ? boxedList(wornBy, { label: tr("roles.e.worn") }) : h("p", { class: "conn-note" }, tr("roles.e.worn.none")) });

      const save = button({ label: tr("roles.e.save"), variant: "suggested", onClick: async () => {
        problem.replaceChildren();
        if (!draft.name.trim()) {
          name.setAttribute("aria-invalid", "true");
          problem.replaceChildren(banner({ kind: "danger", inline: true, text: tr("roles.e.name.missing") }));
          return name.focus();
        }
        save.disabled = true;
        try {
          const { data } = await store.save({ ...draft, name: draft.name.trim() });
          ctx.toast({ message: tr("roles.saved") });
          ctx.router.go(`#/roles/${encodeURIComponent(data.id)}`);
        } catch (error) {
          save.disabled = false;
          problem.replaceChildren(banner({ kind: "danger", inline: true, text: `${tr("roles.save.failed")} ${error?.message || ""}`.trim() }));
        }
      } });
      root.classList.add("wide");
      root.replaceChildren(
        h("header", { class: "set-subhead" }, button({ label: tr("roles.back"), icon: "arrowL", variant: "flat", href: "#/roles" }), h("div", null, h("h2", null, role.id ? role.name : tr("roles.new")))),
        ...notes, identity, defaults, ceiling, methodGroup, laws, truths, skills, worn, problem, h("div", { class: "roles-save" }, save));
      void icon;
    }
  }),
};
