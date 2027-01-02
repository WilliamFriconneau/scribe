// SPDX-License-Identifier: AGPL-3.0-only
// Config tab of a folder: engine (harness, account, model, effort), MCP servers, browser access,
// code repository, task source, budget, icon, and the danger zone. Every row that can be inherited
// shows where its value comes from, with "Override here" and "Back to inherited".

import { isPassing } from "../../core/errors.js";
import harnessStrings from "../harness/strings.js";
import { harnessAssignment } from "../harness/assignment.js";
import { harnessApi, loadServerStrings, quietAbort } from "../harness/data.js";
import strings from "./strings.js";
import { browserGroup } from "./browser.js";
import { dangerGroup } from "./danger.js";
import { iconStore, pickIcon } from "./icon.js";
import { mcpGroup } from "./mcp.js";
import { rolesGroup } from "./roles.js";
import rolesStrings from "../roles/strings.js";
import { modeGroup } from "./mode.js";
import { tasksGroups } from "./tasks.js";

export default {
  id: "config",
  kind: "tab",
  icon: "sliders",
  titleKey: "tab.config",
  mount: quietAbort(async (container, ctx) => {
    const { ui } = ctx;
    const { h, icon, group, boxedList, row, chip, banner, skeleton } = ui;
    ctx.i18n.add(harnessStrings);
    ctx.i18n.add(strings);
    ctx.i18n.add(rolesStrings);
    ctx.useStyle(new URL("../harness/harness.css", import.meta.url));
    ctx.useStyle(new URL("./config.css", import.meta.url));
    const tr = ctx.t;
    const folder = ctx.folder;
    const root = h("div", { class: "module-root cfg-root" });
    container.append(root);
    if (!folder) return;
    root.append(h("div", { "aria-label": tr("config.loading") }, skeleton({ rows: 5 })));

    const api = harnessApi(ctx.api);
    let failure = null; // why the program screens could not be read
    const [S, overview, folders] = await Promise.all([
      loadServerStrings(ctx.api, ctx.i18n.lang, { signal: ctx.signal }),
      api.overview({ signal: ctx.signal }).catch((error) => (error?.name === "AbortError" ? Promise.reject(error) : ((failure = error), null))),
      api.folders({ signal: ctx.signal }).catch((error) => (error?.name === "AbortError" ? Promise.reject(error) : ((failure = error), null))),
    ]);
    if (ctx.signal.aborted) return;

    const labels = new Map((ctx.folder.path || []).map((part) => [part.id, part.label]));
    for (const entry of folders || []) labels.set(entry.id, entry.label);
    const labelOf = (id) => labels.get(id) || id;
    const parent = folder.parent ? labelOf(folder.parent) : null;

    const soonGroups = new Set();
    const markSoon = (section) => () => {
      if (soonGroups.has(section)) return;
      soonGroups.add(section);
      const header = section.querySelector("header");
      header?.append(chip({ label: tr("config.soon"), outline: true, title: tr("config.soon.text") }));
    };

    // --- folder: icon ---
    const icons = iconStore(ctx);
    const iconSlot = h("div");
    const folderSection = group({ title: tr("config.folder.title"), content: iconSlot });
    async function drawIcon() {
      const data = await icons.get(folder.id).catch(() => ({ own: null, soon: true }));
      const current = data.own || { icon: "folder", color: "accent" };
      if (data.soon) markSoon(folderSection)();
      iconSlot.replaceChildren(boxedList([row({
        icon: current.icon, title: tr("config.folder.icon"), subtitle: tr("config.folder.icon.text"), suffix: icon("chevR"),
        onActivate: async () => {
          const next = await pickIcon(ctx, current);
          if (next) {
            await icons.put(folder.id, next).catch(() => ctx.toast({ message: tr("hx.save.failed") }));
            drawIcon();
          }
        },
      })], { label: tr("config.folder.title") }));
    }
    drawIcon();

    // --- engine ---
    const engineSlot = h("div");
    const engine = group({ title: tr("config.engine.title"), description: tr("config.engine.text"), content: engineSlot });
    if (parent) engine.querySelector("header").append(chip({ label: tr("config.engine.inherits", { name: parent }), icon: "tree", outline: true }));
    async function drawEngine() {
      let data = { overview, folders, S };
      if (!overview || !folders) {
        engineSlot.replaceChildren(banner({ kind: "info", inline: true, text: isPassing(failure) ? failure.message : tr("hx.unavailable.text") }));
        return;
      }
      if (drawEngine.reloading) {
        const [o, f] = await Promise.all([api.overview({ signal: ctx.signal }), api.folders({ signal: ctx.signal })]).catch(() => [null, null]);
        if (!o || !f) return;
        data = { overview: o, folders: f, S };
        for (const entry of f) labels.set(entry.id, entry.label);
      }
      drawEngine.reloading = true;
      const part = harnessAssignment({ ctx, folderId: folder.id, data, reload: drawEngine });
      const rows = [...part.rows, row({ icon: "download", title: tr("config.engine.install"), subtitle: tr("config.engine.install.text"), onActivate: () => ctx.router.go("#/settings/harnesses") })];
      engineSlot.replaceChildren(boxedList(rows, { label: tr("config.engine.title") }), part.footer);
    }
    drawEngine();

    const mode = modeGroup(ctx, folder.id, labelOf);

    const roles = rolesGroup(ctx, folder.id, labelOf);

    // --- MCP, browser ---
    const mcp = mcpGroup(ctx, folder.id, labelOf);
    const browserSection = browserGroup(ctx, folder.id, labelOf, { onSoon: () => markSoon(browserSection)() });

    // --- tasks, code, budget ---
    let parts;
    const refreshAll = () => parts.redraw();
    parts = tasksGroups(ctx, folder.id, labelOf, { onSoon: (which, section) => markSoon(section || parts[which])(), refreshAll });

    root.replaceChildren(folderSection, engine, mode, roles, mcp, browserSection, parts.code, parts.tasks, parts.budget, dangerGroup(ctx, folder));
  }),
};
