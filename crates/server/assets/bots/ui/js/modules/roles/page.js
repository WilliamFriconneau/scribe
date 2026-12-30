// SPDX-License-Identifier: AGPL-3.0-only
// Global page "Roles": the library of permanent reusable profiles and the editor of one role
// (`#/roles/<id>`, the id is the folder name of the role): default engine and mode, tool ceiling,
// skills, and the folders that wear it. Everything shown and saved here goes through the server
// (see store.js); creating, renaming, duplicating and deleting a role, the working method and the
// text of laws and truths are not served yet and say so.

import harnessStrings from "../harness/strings.js";
import configStrings from "../config/strings.js";
import { describeProviders, harnessApi, quietAbort } from "../harness/data.js";
import strings from "./strings.js";
import { rolesStore } from "./store.js";

const MODES = ["plan", "exec", "hybrid"];
// Tool names a ceiling can name (the built-ins of the harnesses); any other name already in a ceiling stays.
const TOOLS = ["read", "grep", "find", "ls", "bash", "edit", "write"];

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
    const account = await ctx.api.tree({ signal: ctx.signal }).catch(() => ({ tree: [] }));
    const folderLabels = new Map(account.tree?.flatMap(function walk(node) { return [[node.id, node.label], ...(node.children || []).flatMap(walk)]; }) || []);

    let roles;
    try {
      roles = await store.list();
    } catch (error) {
      if (error?.name === "AbortError") throw error;
      root.replaceChildren(statusPage({ icon: "warn", title: tr("roles.error.title"), text: tr("roles.error.text"), action: { label: tr("a.retry"), onClick: () => ctx.router.go("#/roles") } }));
      return;
    }
    const wantedId = ctx.route.rest?.[0];
    const soonNote = [banner({ kind: "info", inline: true, text: tr("roles.soon") })];

    if (wantedId) {
      const found = roles.find((r) => r.id === wantedId);
      const role = found ? await store.read(found.id).catch(() => found) : null;
      if (!role) return void root.replaceChildren(statusPage({ icon: "briefcase", title: tr("roles.error.title"), text: tr("roles.error.text"), action: { label: tr("roles.back"), href: "#/roles" } }));
      await editor(role, soonNote);
      return;
    }
    list();

    // ---- the library ----
    function list() {
      const rows = roles.map((role) => {
        const n = role.worn_by.length;
        const sub = [tr("roles.row.sub", { laws: role.counts.laws, truths: role.counts.truths, skills: role.counts.skills }), n ? tr("roles.row.worn", { n }) : tr("roles.row.worn.none")].join(" · ");
        return row({ icon: "briefcase", title: role.name, subtitle: sub, onActivate: () => ctx.router.go(`#/roles/${encodeURIComponent(role.id)}`), suffix: [chip({ label: tr(`config.mode.${role.mode || "hybrid"}`), outline: true })], label: role.name });
      });
      root.replaceChildren(
        h("header", { class: "set-subhead" }, h("div", null, h("p", null, tr("roles.intro")))),
        // What can be changed on a role only means something once there is one.
        ...(rows.length ? soonNote : []),
        rows.length ? boxedList(rows, { label: tr("roles.title") }) : statusPage({ icon: "briefcase", title: tr("roles.empty.title"), text: tr("roles.empty.text", { general: folderLabels.get(account.general) || "Assistants" }), action: { label: tr("roles.empty.action"), href: "#/connections" }, compact: true }));
    }

    // ---- the editor of one role ----
    async function editor(role, notes) {
      const draft = structuredClone(role);
      const { field, input, textarea, select, toggleSwitch } = ui;
      const overview = await harnessApi(ctx.api).overview({ signal: ctx.signal }).catch(() => null);
      const providers = overview ? describeProviders(overview).filter((p) => p.kind !== "demo") : [];
      const problem = h("div", { "aria-live": "polite" });

      // Name, description and working method are shown, not edited: the server has no route for them.
      const identity = group({ title: tr("roles.e.identity"), content: h("div", { class: "roles-card" },
        h("p", null, h("strong", null, role.name)),
        role.method ? h("p", { class: "cfg-reach" }, role.method) : h("p", { class: "conn-note" }, tr("roles.e.method.none")),
        h("p", { class: "conn-note" }, tr("roles.e.counts", { laws: role.counts.laws, truths: role.counts.truths })),
        button({ label: tr("roles.e.laws.open"), variant: "flat", size: "sm", href: `#/f/${encodeURIComponent(role.id)}/laws` })) });

      const mode = select(MODES.map((m) => ({ value: m, label: tr(`config.mode.${m}`) })), { value: draft.mode || "hybrid" });
      mode.addEventListener("change", () => { draft.mode = mode.value; });
      const provider = select([{ value: "", label: tr("roles.e.harness.none") }, ...providers.map((p) => ({ value: p.id, label: tr("hx.provider.label", { harness: p.harness?.name || p.kind, account: p.account?.label || p.label }) }))], { value: draft.provider || "" });
      provider.addEventListener("change", () => { draft.provider = provider.value || null; });
      const model = input("text", { value: draft.model || "", maxlength: "100", autocomplete: "off", spellcheck: "false" });
      model.addEventListener("input", () => { draft.model = model.value.trim(); });
      const effort = input("text", { value: draft.effort || "", maxlength: "40", autocomplete: "off" });
      effort.addEventListener("input", () => { draft.effort = effort.value.trim(); });
      const defaults = group({ title: tr("roles.e.defaults"), description: tr("roles.e.defaults.text"), content: h("div", { class: "roles-card" }, field({ label: tr("roles.e.mode"), control: mode }), field({ label: tr("roles.e.harness"), control: provider }), field({ label: tr("roles.e.model"), control: model }), field({ label: tr("roles.e.effort"), control: effort })) });

      const tools = [...new Set([...TOOLS, ...(role.ceiling || [])])];
      const ceilingRows = tools.map((tool) => row({ icon: "plug", title: tool, suffix: toggleSwitch({ label: tr("roles.e.ceiling.switch", { name: tool }), checked: (draft.ceiling || []).includes(tool), onChange: (on) => { const next = on ? [...new Set([...(draft.ceiling || []), tool])] : (draft.ceiling || []).filter((n) => n !== tool); draft.ceiling = next.length ? next : null; } }) }));
      const ceiling = group({ title: tr("roles.e.ceiling"), description: tr("roles.e.ceiling.text"), content: boxedList(ceilingRows, { label: tr("roles.e.ceiling") }) });

      // skills: the server lists them and adds one; it has no route to edit or remove one
      const skillSlot = h("div");
      const drawSkills = () => {
        const rows = draft.skills.map((skill) => row({ icon: "notes", title: skill.name, subtitle: skill.description, label: skill.name }));
        rows.push(row({ icon: "plus", title: tr("roles.e.skill.add"), onActivate: () => skillDialog() }));
        skillSlot.replaceChildren(boxedList(rows, { label: tr("roles.e.skills") }));
      };
      function skillDialog() {
        const n = input("text", { value: "", maxlength: "80", autocomplete: "off" });
        const d = input("text", { value: "", maxlength: "200", autocomplete: "off" });
        const t = textarea({ rows: 6, maxlength: "6000" });
        const save = button({ label: tr("roles.e.skill.save"), variant: "suggested", onClick: async () => {
          if (!n.value.trim() || !d.value.trim()) return void (n.value.trim() ? d : n).setAttribute("aria-invalid", "true");
          save.disabled = true;
          try {
            await store.addSkill(role.id, { name: n.value.trim(), description: d.value.trim(), text: t.value.trim() });
            draft.skills.push({ id: n.value.trim(), name: n.value.trim(), description: d.value.trim(), text: t.value });
            dialog.close();
            drawSkills();
          } catch (error) {
            save.disabled = false;
            ctx.toast({ message: `${tr("roles.save.failed")} ${error?.message || ""}`.trim() });
          }
        } });
        const dialog = openDialog({ title: tr("roles.e.skill.add"), body: [field({ label: tr("roles.e.skill.name"), control: n }), field({ label: tr("roles.e.skill.description"), control: d }), field({ label: tr("roles.e.skill.text.field"), control: t })], footer: [button({ label: tr("roles.cancel"), onClick: () => dialog.close() }), save] });
      }
      drawSkills();
      const skills = group({ title: tr("roles.e.skills"), description: tr("roles.e.skills.text"), content: skillSlot });

      const wornBy = (role.worn_by || []).map((id) => row({ icon: "folder", title: folderLabels.get(id) || id, onActivate: () => ctx.router.go(`#/f/${encodeURIComponent(id)}/config`), suffix: ui.icon("chevR") }));
      const worn = group({ title: tr("roles.e.worn"), description: tr("roles.e.worn.text"), content: wornBy.length ? boxedList(wornBy, { label: tr("roles.e.worn") }) : h("p", { class: "conn-note" }, tr("roles.e.worn.none")) });

      const same = (a, b) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
      const save = button({ label: tr("roles.e.save"), variant: "suggested", onClick: async () => {
        problem.replaceChildren();
        save.disabled = true;
        try {
          // Only what changed is written, each to its own route.
          if (!same(draft.mode, role.mode)) await store.setMode(role.id, draft.mode);
          if (!same(draft.ceiling, role.ceiling)) await store.setCeiling(role.id, draft.ceiling);
          if (draft.provider !== role.provider || draft.model !== role.model || draft.effort !== role.effort) await store.setEngine(role.id, draft);
          ctx.toast({ message: tr("roles.saved") });
          location.reload();
        } catch (error) {
          save.disabled = false;
          problem.replaceChildren(banner({ kind: "danger", inline: true, text: `${tr("roles.save.failed")} ${error?.message || ""}`.trim() }));
        }
      } });
      root.classList.add("wide");
      root.replaceChildren(
        h("header", { class: "set-subhead" }, iconButton({ icon: "arrowL", label: tr("roles.back"), href: "#/roles" }), h("div", null, h("h2", null, role.name))),
        ...notes, identity, defaults, ceiling, skills, worn, problem, h("div", { class: "roles-save" }, save));
      void icon;
    }
  }),
};
