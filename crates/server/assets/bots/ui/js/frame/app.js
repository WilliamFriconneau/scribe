// SPDX-License-Identifier: AGPL-3.0-only
// Application frame: wires services, the sidebar, the folder screen and the global pages.

import { h } from "../core/dom.js";
import { createStore } from "../core/store.js";
import { createI18n } from "../core/i18n.js";
import { createTheme } from "../core/theme.js";
import { createRouter } from "../core/router.js";
import { createApi, consumeFragmentToken } from "../core/api.js";
import { createRegistry } from "../core/registry.js";
import { createHost } from "../core/host.js";
import * as components from "../components/index.js";
import { buildCtx, loadStyle } from "./ctx.js";
import { watchViewport } from "./viewport.js";
import { createSidebar } from "./sidebar.js";
import { createFolderView } from "./folder-view.js";
import { openSearch, addSearchProvider } from "./search.js";
import { watchApprovals } from "./approvals-badge.js";
import { fold } from "../core/text.js";
import { openMainMenu, openShortcuts } from "./menus.js";
import { createTreeSocket, sessionBearer } from "../modules/chat/socket.js";
import { MODULES } from "../modules/index.js";
import { shouldOnboard } from "../modules/onboarding/gate.js";
import fr from "../../locales/fr.js";
import en from "../../locales/en.js";

const ui = Object.freeze({ ...components });

/** Folder index: id to `{ id, label, path, parent, node }`, plus the nodes in the shape the tree takes. */
export function indexTree(apiNodes) {
  const index = new Map();
  const walk = (list, path, parent) => list.map((node) => {
    const here = [...path, { id: node.id, label: node.label }];
    const entry = { id: node.id, label: node.label, path: here, parent, node };
    index.set(node.id, entry);
    return {
      id: node.id,
      label: node.label,
      hasBot: Boolean(node.has_bot),
      botState: node.state || "idle",
      stateSince: node.state_since ?? null,
      taskTitle: node.task_title || "",
      waitingFor: node.waiting_for || "",
      waitingDetail: node.waiting_detail || "",
      lastActivityAt: node.last_activity_at ?? null,
      childActive: Boolean(node.child_active),
      childState: ["working", "waiting", "error"].includes(node.child_state) ? node.child_state : null,
      children: walk(node.children || [], here, node.id),
    };
  });
  return { index, nodes: walk(apiNodes, [], null) };
}

export async function startApp({ win = window, modules = MODULES } = {}) {
  const doc = win.document;
  const root = doc.documentElement;
  const mount = doc.getElementById("app");
  mount.classList.add("app");

  const store = createStore();
  const i18n = createI18n({ tables: { fr: fr, en: en }, lang: store.get("lang", "fr"), onMissing: (key) => console.warn(`missing string: ${key}`) });
  root.lang = i18n.lang;
  const theme = createTheme({ store, root, matchMedia: win.matchMedia.bind(win) });
  theme.apply();
  const router = createRouter(win);
  const api = createApi({ bearer: consumeFragmentToken(win) });
  const registry = createRegistry();
  for (const def of modules) registry.register(def);
  components.setTranslator((key, params) => i18n.t(key, params));
  components.installTooltips(doc);
  const services = { api, i18n, theme, router, ui, store };
  const t = (key, params) => i18n.t(key, params);

  // ---- state -----------------------------------------------------------------------------
  let tree = { status: "loading", index: new Map(), nodes: [] };
  let folderView = null;
  let sidebar = null;
  let pageHost = createHost({ onError: drawModuleError });
  let content = null;
  let viewport = null;
  const badges = new Map(); // global page id to the count shown next to its entry
  let approvalsWatch = null;
  let treeLive = null;
  let treeLiveOpened = false;
  let treeRefreshTimer = 0;
  let treeRefreshKind = null;
  let treeRefreshPromise = null;
  let treeRefreshAgain = false;
  const formerCache = new Map();
  const formerPending = new Map();
  const setPageBadge = (page, count) => {
    badges.set(page, count);
    sidebar?.setBadge(page, count);
  };
  const banners = h("div", { class: "banners" });

  function drawModuleError(container, error, retry) {
    container.append(ui.statusPage({ icon: "warn", title: t("module.error.title"), text: t("module.error.text"), action: { label: t("a.retry"), onClick: retry } }));
  }

  addSearchProvider(async (query) => {
    const hits = [];
    for (const entry of tree.index.values()) {
      const where = entry.path.slice(0, -1).map((part) => part.label).join(" / ");
      if (!query || fold(`${entry.label} ${where}`).includes(query)) hits.push({ group: "search.group.folders", title: entry.label, subtitle: where, icon: "folder", hash: router.href({ view: "folder", folder: entry.id, tab: "chat" }) });
    }
    for (const [page, iconName, key] of [["tree", "tree", "nav.tree"], ["veilleur", "eye", "nav.veilleur"], ["connections", "plug", "nav.connections"], ["files", "archive", "nav.files"], ["settings", "gear", "nav.settings"], ["approvals", "shield", "nav.approvals"]]) {
      if (!query || fold(t(key)).includes(query)) hits.push({ group: "search.group.pages", title: t(key), icon: iconName, hash: `#/${page}` });
    }
    return hits.sort((a, b) => (a.group === b.group ? 0 : a.group === "search.group.pages" ? 1 : -1)).slice(0, 30);
  });

  const search = () => openSearch({ t, router });
  const mainMenu = (anchor) => openMainMenu(anchor, { services });

  // ---- shell -------------------------------------------------------------------------------
  function buildShell() {
    mount.replaceChildren();
    sidebar = createSidebar({ services, store, openSearch: search, openMainMenu: mainMenu, onFolderCreated: async (id) => { await refreshTree(); router.go({ view: "folder", folder: id, tab: "chat" }); } });
    content = h("main", { class: "content", id: "content", tabindex: "-1" });
    mount.append(sidebar.el, content);
    sidebar.setTree(tree.status === "ready" ? { status: tree.nodes.length ? "ready" : "empty" } : tree, tree.nodes);
    for (const [page, count] of badges) sidebar.setBadge(page, count);
    folderView = null;
  }

  function showStatus(node) {
    disposeFolder();
    content.replaceChildren(phoneHeader(""), banners, h("div", { class: "pane-body" }, node));
  }

  function phoneHeader(title, up = "#/") {
    const back = ui.iconButton({ icon: "arrowL", label: t("a.back"), onClick: () => router.go(up) });
    back.classList.add("back-btn");
    return h("header", { class: "hb" }, back, title ? h("h1", { class: "title wrap" }, title) : h("h1", { class: "sr-only" }, t("app.title")));
  }

  function disposeFolder() {
    if (!folderView) return;
    folderView.destroy();
    folderView = null;
  }

  // ---- rendering -----------------------------------------------------------------------------
  async function render() {
    const route = router.current;
    const mode = viewport.mode;
    approvalsWatch?.refresh(false);
    // The tree is the start page: on a desktop or a tablet, home shows it. A phone keeps the folder list.
    const startsOnTree = route.view === "home" && mode !== "phone";
    sidebar.setRoute(startsOnTree ? { view: "page", page: "tree" } : route);
    mount.dataset.view = route.view;
    mount.toggleAttribute("data-onboarding", route.view === "page" && route.page === "onboarding");
    mount.dataset.page = route.view === "home" ? "tree" : route.view === "folder" ? (route.tab === "chat" ? "chat" : "panel") : "global";
    // Without the phone tree page there is nothing else to show for "home" on a phone.
    if (tree.status === "unauthenticated") return showStatus(ui.statusPage({ icon: "lock", title: t("auth.title"), text: t("auth.text"), action: { label: t("auth.action"), href: tree.loginUrl || "/mem?next=%2F" } }));

    if (startsOnTree) {
      return showPage("tree", { ...route, view: "page", page: "tree", rest: [] });
    }
    if (route.view === "home") {
      doc.title = t("app.title");
      disposeFolder();
      content.replaceChildren(phoneHeader(""), banners, h("div", { class: "pane-body" }, ui.statusPage({ icon: "folder", title: t("home.title"), text: t("home.text") })));
      return;
    }
    if (route.view === "folder") {
      if (tree.status === "loading") return showStatus(ui.skeleton({ rows: 5 }));
      const info = tree.index.get(route.folder);
      if (!info) {
        const former = await formerOf(route.folder);
        if (router.current.view !== "folder" || router.current.folder !== route.folder) return;
        if (former?.retired) {
          doc.title = `${t("folder.retired.title")} · ${t("app.title")}`;
          const parent = former.parent;
          return showStatus(ui.statusPage({
            icon: "folder",
            title: t("folder.retired.title"),
            text: t("folder.retired.text", { name: former.label || route.folder }),
            action: parent
              ? { label: t("folder.retired.parent", { name: parent.label }), href: router.href({ view: "folder", folder: parent.id, tab: "chat" }) }
              : { label: t("folder.missing.action"), href: "#/" },
          }));
        }
        doc.title = t("app.title");
        return showStatus(ui.statusPage({ icon: "folder", title: t("folder.missing.title"), text: t("folder.missing.text"), action: { label: t("folder.missing.action"), href: "#/" } }));
      }
      doc.title = `${info.label} · ${t("app.title")}`;
      if (!folderView) {
        folderView = createFolderView({ services, registry, store, getMode: () => viewport.mode, openSearch: search });
        content.replaceChildren(banners, folderView.el, folderView.bar);
      }
      await folderView.show(route, info);
      return;
    }
    if (route.view === "page") return showPage(route.page, route);
    doc.title = t("app.title");
    showStatus(ui.statusPage({ icon: "info", title: t("route.missing.title"), text: t("route.missing.text"), action: { label: t("route.missing.action"), href: "#/" } }));
  }

  async function showPage(page, route) {
    const def = registry.get("page", page);
    disposeFolder();
    doc.title = `${t(def.titleKey)} · ${t("app.title")}`;
    const body = h("div", { class: "pane-body", tabindex: "0", "aria-label": t(def.titleKey), role: "region" });
    // A screen below a page (one role, the harness screen) goes back to that page, not to the start.
    content.replaceChildren(...(page === "onboarding" ? [] : [phoneHeader(t(def.titleKey), route.rest?.length ? `#/${page}` : "#/")]), banners, body);
    await pageHost.show(def, body, () => buildCtx(services, { folder: null, route, setBadge: (count) => setPageBadge(page, count), loadStyle }));
  }

  async function formerOf(id) {
    if (formerCache.has(id)) return formerCache.get(id);
    if (!formerPending.has(id)) {
      const pending = api.former(id)
        .then((data) => {
          formerCache.set(id, data);
          return data;
        })
        .catch((error) => {
          if (error?.status === 404) formerCache.set(id, null);
          return null;
        })
        .finally(() => formerPending.delete(id));
      formerPending.set(id, pending);
    }
    return formerPending.get(id);
  }

  function connectTreeLive() {
    if (treeLive) return;
    treeLive = createTreeSocket({
      event: (frame) => {
        if (frame.type === "folders" || frame.type === "bots") scheduleTreeRefresh(frame.type);
      },
      resync: () => scheduleTreeRefresh(),
      status: (status) => {
        if (status !== "open") return;
        // The first open catches a write that landed between the first read and this socket.
        if (treeLiveOpened) scheduleTreeRefresh();
        treeLiveOpened = true;
      },
    }, { bearer: sessionBearer(), location: win.location, WebSocketImpl: win.WebSocket });
    treeLive.open();
    const online = () => {
      treeLive?.nudge();
      scheduleTreeRefresh();
    };
    const visible = () => {
      if (doc.visibilityState !== "visible") return;
      treeLive?.nudge();
      scheduleTreeRefresh();
    };
    win.addEventListener("online", online);
    doc.addEventListener("visibilitychange", visible);
  }

  function scheduleTreeRefresh(kind = null) {
    if (kind === "folders" || !treeRefreshKind) treeRefreshKind = kind;
    if (treeRefreshTimer) return;
    treeRefreshTimer = win.setTimeout(() => {
      treeRefreshTimer = 0;
      const pending = treeRefreshKind;
      treeRefreshKind = null;
      refreshTree(pending);
    }, 40);
  }

  async function refreshTree(kind = null) {
    if (treeRefreshPromise) {
      treeRefreshAgain = true;
      return treeRefreshPromise;
    }
    treeRefreshPromise = (async () => {
      do {
        treeRefreshAgain = false;
        try {
          const data = await api.tree();
          const { index, nodes } = indexTree(data.tree || []);
          formerCache.clear();
          tree = { status: nodes.length ? "ready" : "empty", index, nodes, retry: loadTree };
          if (tree.status === "ready" && !approvalsWatch) approvalsWatch = watchApprovals({ api, onCount: (count) => setPageBadge("approvals", count) });
          sidebar?.setTree(tree, tree.nodes);
          if (kind === "bots") approvalsWatch?.refresh();
          const route = router.current;
          if (kind === "bots" && route.view !== "folder") {
            // A bot state frame must not remount another page (an approval card would lose its
            // answer): the tree page takes the new nodes in place, other pages keep their state.
            if ((route.view === "home" || (route.view === "page" && route.page === "tree")) && pageHost.activeId === "tree") {
              win.dispatchEvent(new win.CustomEvent("scribe:tree-bots", { detail: { nodes: tree.nodes } }));
            }
          } else {
            await render();
          }
        } catch (error) {
          if (error?.unauthenticated) {
            tree = { status: "unauthenticated", index: new Map(), nodes: [], loginUrl: error.auth?.login_url, retry: loadTree };
            sidebar?.setTree(tree, []);
            await render();
          }
        }
      } while (treeRefreshAgain);
    })().finally(() => {
      treeRefreshPromise = null;
    });
    return treeRefreshPromise;
  }

  async function loadTree() {
    tree = { status: "loading", index: new Map(), nodes: [], retry: loadTree };
    sidebar.setTree(tree, []);
    banners.replaceChildren();
    try {
      await api.session();
      const data = await api.tree();
      const { index, nodes } = indexTree(data.tree || []);
      tree = { status: nodes.length ? "ready" : "empty", index, nodes, retry: loadTree };
    } catch (error) {
      if (error.unauthenticated) tree = { status: "unauthenticated", index: new Map(), nodes: [], loginUrl: error.auth?.login_url, retry: loadTree };
      else {
        tree = { status: "error", index: new Map(), nodes: [], retry: loadTree };
        if (error.offline) banners.replaceChildren(ui.banner({ kind: "warn", text: t("net.offline"), action: { label: t("a.retry"), onClick: loadTree } }));
      }
    }
    sidebar.setTree(tree, tree.nodes);
    if (tree.status === "ready" && !approvalsWatch) approvalsWatch = watchApprovals({ api, onCount: (count) => setPageBadge("approvals", count) });
    if (tree.status === "ready" || tree.status === "empty") connectTreeLive();
    // First run: no harness configured and the screens not seen yet.
    if ((tree.status === "ready" || tree.status === "empty") && router.current.view !== "page" && await shouldOnboard(api, store)) router.go("#/onboarding/1", { replace: true });
    await render();
  }

  // ---- start ----------------------------------------------------------------------------------
  const skip = h("a", { class: "skip", href: "#content", onclick: (event) => {
    event.preventDefault();
    content.focus();
  } }, t("app.skip"));
  doc.body.prepend(skip);
  viewport = watchViewport(win, mount, () => {
    // The layout mode changed (rotation, window resized across a breakpoint): redraw from the route.
    disposeFolder();
    render();
  });
  buildShell();
  win.setInterval(() => {
    sidebar?.tick();
    folderView?.tick();
  }, 1000);
  router.onChange(() => render());
  i18n.onChange((lang) => {
    store.set("lang", lang);
    root.lang = lang;
    skip.textContent = t("app.skip");
    pageHost.clear(null);
    disposeFolder();
    buildShell();
    render();
  });
  doc.addEventListener("keydown", (event) => {
    const mod = event.ctrlKey || event.metaKey;
    if (mod && event.key.toLowerCase() === "k") {
      event.preventDefault();
      search();
    } else if (event.key === "F10" && !event.shiftKey) {
      event.preventDefault();
      doc.getElementById("main-menu-btn")?.click();
    } else if (mod && (event.key === "?" || event.key === "/")) {
      event.preventDefault();
      openShortcuts(t);
    }
  });
  await loadTree();
  return { store, i18n, theme, router, api, registry, services };
}
