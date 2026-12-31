// SPDX-License-Identifier: AGPL-3.0-only
// The folder screen: chat pane | splitter | panel with six tabs (desktop), a drawer (tablet),
// two pages and a bottom bar (phone). Both hosts render modules through the same path.

import { h, uid } from "../core/dom.js";
import { createHost } from "../core/host.js";
import { TABS } from "../core/router.js";
import { buildCtx, loadStyle } from "./ctx.js";
import { icon } from "../icons.js";
import { tabs as makeTabs } from "../components/tabs.js";
import { splitter as makeSplitter, clamp } from "../components/splitter.js";
import { iconButton, button } from "../components/button.js";
import { openMenu, openDialog } from "../components/overlay.js";
import { statusPage } from "../components/feedback.js";
import { row, boxedList } from "../components/list.js";
import { botStateText } from "./bot-state.js";

export const PANEL_MIN = 340;
export const PANEL_MAX = 720;
export const PANEL_DEFAULT = 480;
const PHONE_BAR = ["chat", "memory", "todo", "laws"];
const MORE_TABS = ["status", "plan", "files", "truths", "config"];

/** A folder with sub-folders is a manager: the panel opens on the live status there. */
export const hasSubfolders = (info) => Array.isArray(info?.node?.children) && info.node.children.length > 0;

export function createFolderView({ services, registry, store, getMode, openSearch }) {
  const { i18n, router } = services;
  const t = i18n.t;
  const panelId = uid("panel");
  const tablist = registry.list("tab");

  // ---- chat pane header --------------------------------------------------------------
  const crumbs = h("nav", { class: "crumbs", "aria-label": t("crumbs.label") });
  const title = h("h1", { class: "sr-only" });
  const backButton = iconButton({ icon: "arrowL", label: t("a.back"), onClick: () => router.go("#/") });
  backButton.classList.add("back-btn");
  const drawerButton = iconButton({ icon: "panel", label: t("panel.open"), onClick: () => toggleDrawer() });
  drawerButton.classList.add("only-narrow");
  const chatHost = h("div", { class: "pane-body", id: uid("chat") });
  const folderState = h("div", { class: "folder-state", hidden: true });
  const chatPane = h("section", { class: "chat-pane", "aria-label": t("chat.title") }, h("header", { class: "hb" }, backButton, crumbs, h("div", { class: "end" }, drawerButton), folderState), title, chatHost);

  // ---- panel ---------------------------------------------------------------------------
  const panelBody = h("div", { class: "pane-body", id: panelId, role: "tabpanel", tabindex: "0" });
  const strip = makeTabs({
    label: t("panel.tabs"),
    items: tablist.map((def) => ({ id: def.id, label: t(def.titleKey), icon: def.icon })),
    selected: store.get("tab", "memory"),
    panelId,
    onSelect: (id) => router.go({ view: "folder", folder: current.folderId, tab: id }),
  });
  panelBody.setAttribute("aria-labelledby", strip.tabId(store.get("tab", "memory")));
  const expandButton = iconButton({ icon: "expand", label: t("panel.expand"), onClick: () => setExpanded(!folder.classList.contains("expanded")) });
  expandButton.classList.add("expand-btn");
  const closeDrawerButton = iconButton({ icon: "x", label: t("panel.close"), onClick: () => toggleDrawer(false) });
  closeDrawerButton.classList.add("only-narrow");
  const phoneTitle = h("span", { class: "title wrap" });
  const phoneFolder = h("small", { class: "wrap" });
  const phoneState = h("div", { class: "phone-state", hidden: true });
  const phoneBack = iconButton({ icon: "arrowL", label: t("a.back"), onClick: () => router.go({ view: "folder", folder: current.folderId, tab: "chat" }) });
  const inspector = h("aside", { class: "inspector", "aria-label": t("panel.label") },
    h("header", { class: "hb phone-head" }, phoneBack, h("div", { class: "title" }, phoneTitle, phoneFolder, phoneState)),
    h("div", { class: "itabs" }, strip.el, expandButton, closeDrawerButton),
    panelBody);

  let folder = null;
  const splitter = makeSplitter({
    min: PANEL_MIN,
    max: PANEL_MAX,
    initial: clamp(Number.parseInt(store.get("panelW", PANEL_DEFAULT), 10) || PANEL_DEFAULT, PANEL_MIN, PANEL_MAX),
    label: t("panel.resize"),
    getMax: () => Math.max(PANEL_MIN, Math.min(PANEL_MAX, (folder?.clientWidth || innerWidth) - 360)),
    onChange: (value, { final }) => {
      document.documentElement.style.setProperty("--panel-w", `${value}px`);
      if (final) store.set("panelW", value);
    },
  });
  folder = h("div", { class: "folder" }, chatPane, splitter.el, inspector);
  // The window can shrink under the stored width: show a clamped one, keep the stored value.
  const reclamp = () => splitter.set(Number.parseInt(store.get("panelW", PANEL_DEFAULT), 10) || PANEL_DEFAULT, false);
  addEventListener("resize", reclamp);

  // ---- phone bottom bar --------------------------------------------------------------
  const bar = h("nav", { class: "tabbar", "aria-label": t("nav.bottom") });
  const barButtons = new Map();
  for (const id of PHONE_BAR) {
    const def = id === "chat" ? registry.get("chat", "chat") : registry.get("tab", id);
    const el = button({ label: t(def.titleKey), icon: def.icon, variant: "flat", onClick: () => router.go({ view: "folder", folder: current.folderId, tab: id }) });
    el.className = "";
    barButtons.set(id, el);
    bar.append(el);
  }
  const moreButton = button({ label: t("a.more"), icon: "more", variant: "flat", ariaHasPopup: "dialog", onClick: () => openMore() });
  moreButton.className = "";
  barButtons.set("more", moreButton);
  bar.append(moreButton);

  function openMore() {
    const go = (hash) => {
      dialog.close();
      router.go(hash);
    };
    const tabRows = MORE_TABS.map((id) => {
      const def = registry.get("tab", id);
      return row({ icon: def.icon, title: t(def.titleKey), onActivate: () => go({ view: "folder", folder: current.folderId, tab: id }) });
    });
    const globalRows = [
      row({ icon: "search", title: t("a.search"), onActivate: () => {
        dialog.close();
        openSearch();
      } }),
      row({ icon: "shield", title: t("nav.approvals"), onActivate: () => go("#/approvals") }),
      row({ icon: "plug", title: t("nav.connections"), onActivate: () => go("#/connections") }),
      row({ icon: "archive", title: t("nav.files"), onActivate: () => go("#/files") }),
      row({ icon: "gear", title: t("nav.settings"), onActivate: () => go("#/settings") }),
    ];
    const dialog = openDialog({ title: t("a.more"), sheet: true, body: [boxedList(tabRows), boxedList(globalRows)] });
  }

  // ---- state ---------------------------------------------------------------------------
  const chatHostRunner = createHost({ onError: drawError });
  const panelHostRunner = createHost({ onError: drawError });
  const current = { folderId: null, panelKey: "", pathKey: "", node: null };

  function stateLines(node) {
    if (!node || (!node.has_bot && !node.child_active)) return [];
    const parts = [];
    if (node.has_bot) {
      const mapped = {
        botState: node.state || "idle",
        stateSince: node.state_since,
        taskTitle: node.task_title,
        waitingFor: node.waiting_for,
        waitingDetail: node.waiting_detail,
        lastActivityAt: node.last_activity_at,
      };
      const info = botStateText(mapped, t, i18n.lang, Date.now() / 1000);
      parts.push(h("span", { class: "bot-line", "data-bot-state": info.state },
        h("span", { class: "dot-wrap", "aria-hidden": "true" }, h("span", { class: `dot ${info.shape}` })),
        h("span", { class: "bot-text" }, h("span", { class: "bot-label" }, info.label), info.detail ? h("span", { class: "bot-detail" }, info.detail) : null)));
    }
    if (node.child_active) {
      parts.push(h("span", { class: "bot-line", "data-bot-state": "child" },
        h("span", { class: "dot-wrap", "aria-hidden": "true" }, h("span", { class: "dot info" })),
        h("span", { class: "bot-text" }, h("span", { class: "bot-label" }, t("tree.child.active")))));
    }
    return parts;
  }

  function paintState(node) {
    current.node = node;
    for (const slot of [folderState, phoneState]) {
      const parts = stateLines(node);
      slot.hidden = parts.length === 0;
      slot.replaceChildren(...parts);
    }
  }

  function drawError(container, error, retry) {
    container.append(statusPage({ icon: "warn", title: t("module.error.title"), text: t("module.error.text"), action: { label: t("a.retry"), onClick: retry } }));
  }

  // The count the Todo tab last showed for a folder: the tree's count can differ (a git source),
  // and the badge must read the same on every tab of the folder.
  const todoCounts = new Map();

  function makeCtxFor(info, route, tabId) {
    return (signal) => buildCtx(services, {
      folder: info,
      route,
      setBadge: (count) => {
        if (tabId === "todo") todoCounts.set(info.id, count);
        // A badge set by a tab that is no longer the folder on screen would paint the wrong folder.
        if (current.folderId === info.id) strip.setBadge(tabId, count, count ? describeBadge(tabId, count) : "");
      },
      loadStyle,
    });
  }

  const describeBadge = (id, count) => (id === "todo" ? t("tab.todo.badge", { n: count }) : String(count));

  function setExpanded(on) {
    folder.classList.toggle("expanded", on);
    const label = t(on ? "panel.shrink" : "panel.expand");
    expandButton.setAttribute("aria-label", label);
    expandButton.setAttribute("data-tip", label);
    expandButton.replaceChildren(icon(on ? "collapse" : "expand"));
  }

  function toggleDrawer(force) {
    const open = force ?? folder.dataset.drawer !== "open";
    if (open) folder.dataset.drawer = "open";
    else delete folder.dataset.drawer;
    drawerButton.setAttribute("aria-expanded", String(open));
    if (open) strip.focusSelected();
  }

  function renderCrumbs(info) {
    const parts = info.path;
    const items = [];
    const mid = parts.length > 3 ? parts.slice(1, -2) : [];
    const shown = parts.length > 3 ? [parts[0], null, ...parts.slice(-2)] : parts;
    shown.forEach((part, at) => {
      const last = at === shown.length - 1;
      const far = at < shown.length - 2;
      if (at > 0) items.push(h("span", { class: `sep${far || shown[at - 1] === null ? " far" : ""}`, "aria-hidden": "true" }, icon("chevR")));
      if (part === null) {
        const ell = button({ icon: "more", variant: "flat", ariaLabel: t("crumbs.parents"), title: t("crumbs.parents"), ariaHasPopup: "menu", onClick: (event) => {
          openMenu(event.currentTarget, mid.map((m) => ({ label: m.label, onSelect: () => router.go({ view: "folder", folder: m.id, tab: "chat" }) })), { label: t("crumbs.parents") });
        } });
        ell.className = "c ell";
        items.push(ell);
      } else if (last) {
        items.push(h("span", { class: "c last", "aria-current": "page", "data-tip": part.label }, h("span", null, part.label)));
      } else {
        items.push(h("a", { class: `c${far ? " far" : ""}`, href: router.href({ view: "folder", folder: part.id, tab: "chat" }), "data-tip": part.label }, h("span", null, part.label)));
      }
    });
    crumbs.replaceChildren(...items);
  }

  /**
   * Show a folder. `route.tab` is "chat" or one of the six tabs. On desktop and tablet the chat is
   * always shown, so "chat" keeps the panel on the tab used last; on a phone the route chooses the page.
   */
  async function show(route, info) {
    const mode = getMode();
    const managed = hasSubfolders(info);
    // The panel shows the live status by default for a folder with sub-folders, the tab used last elsewhere.
    const usable = (id) => Boolean(id && registry.get("tab", id));
    const lastHere = store.get(`tab.${info.id}`);
    const lastAny = store.get("tab", "memory");
    const remembered = usable(lastHere) ? lastHere : managed ? "status" : usable(lastAny) ? lastAny : "memory";
    const tabId = route.tab === "chat" ? remembered : route.tab;
    if (route.tab !== "chat") {
      store.set(`tab.${info.id}`, tabId);
      if (tabId !== "status") store.set("tab", tabId);
    }
    const folderChanged = current.folderId !== info.id;
    const pathKey = info.path.map((part) => `${part.id}\u0000${part.label}`).join("\u0000");
    current.folderId = info.id;
    current.pathKey = pathKey;

    if (folderChanged) {
      const open = todoCounts.has(info.id) ? todoCounts.get(info.id) : info.node.tickets_open || 0;
      strip.setBadge("todo", open, open ? t("tab.todo.badge", { n: open }) : "");
      chatHostRunner.show(registry.get("chat", "chat"), chatHost, makeCtxFor(info, route, "chat"));
    }
    if (folderChanged || current.renderedPath !== pathKey) {
      current.renderedPath = pathKey;
      renderCrumbs(info);
      title.textContent = info.label;
    }
    paintState(info.node);
    strip.select(tabId);
    panelBody.setAttribute("aria-labelledby", strip.tabId(tabId));
    const def = registry.get("tab", tabId);
    phoneTitle.textContent = t(def.titleKey);
    phoneFolder.textContent = info.label;
    // A phone showing the chat page has no visible panel: mount it when its page is opened.
    const panelVisible = mode !== "phone" || route.tab !== "chat";
    const key = `${info.id}/${tabId}`;
    if (panelVisible && current.panelKey !== key) {
      current.panelKey = key;
      panelHostRunner.show(def, panelBody, makeCtxFor(info, route, tabId));
    }
    // Which page is visible on a phone, which side panel state on a tablet.
    const app = document.getElementById("app");
    if (mode === "phone") {
      app.dataset.page = route.tab === "chat" ? "chat" : "panel";
      for (const [id, el] of barButtons) {
        const on = id === "more" ? MORE_TABS.includes(route.tab) : id === route.tab;
        if (on) el.setAttribute("aria-current", "true");
        else el.removeAttribute("aria-current");
      }
    } else if (mode === "tablet") {
      toggleDrawer(route.tab !== "chat");
    }
  }

  async function destroy() {
    removeEventListener("resize", reclamp);
    await Promise.all([chatHostRunner.clear(chatHost), panelHostRunner.clear(panelBody)]);
  }

  reclamp();
  return { el: folder, bar, show, destroy, strip, tick() {
    if (current.node?.state === "working") paintState(current.node);
  }, get tabIds() {
    return TABS;
  } };
}
