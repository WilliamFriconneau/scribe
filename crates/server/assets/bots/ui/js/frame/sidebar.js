// SPDX-License-Identifier: AGPL-3.0-only
// Sidebar: brand and main menu, search, folder tree, global entries. On a phone it is the first page.

import { h } from "../core/dom.js";
import { icon } from "../icons.js";
import { createTree } from "../components/tree.js";
import { iconButton } from "../components/button.js";
import { statusPage, skeleton } from "../components/feedback.js";
import { openNewFolder } from "./new-folder.js";
import { botStateText, botStateOf } from "./bot-state.js";

const PAGES = [["tree", "tree", "nav.tree"], ["veilleur", "eye", "nav.veilleur"], ["approvals", "shield", "nav.approvals"], ["connections", "plug", "nav.connections"], ["roles", "briefcase", "nav.roles"], ["files", "archive", "nav.files"], ["settings", "gear", "nav.settings"]];

export function createSidebar({ services, store, openSearch, openMainMenu, onFolderCreated }) {
  const { i18n, router } = services;
  const t = i18n.t;
  const el = h("aside", { class: "sidebar", id: "sidebar", "aria-label": t("nav.folders") });
  let treeState = { status: "loading" };
  let treeNodes = [];
  let nodeIndex = new Map();
  let expandedApplied = false;
  let selectedId = null;
  let route = router.current;

  const tree = createTree({
    label: t("tree.label"),
    onSelect: (id) => router.go({ view: "folder", folder: id, tab: "chat" }),
    onExpandedChange: (set) => store.setJson("expanded", [...set]),
    // One state line per bot: shape and words (elapsed time and task, wait reason, last activity, error).
    renderSub: (node) => {
      if (!node.hasBot && !node.childActive) return null;
      const block = h("div", { class: "state-block", "data-id": node.id, "data-bot-state": node.hasBot ? botStateOf(node) : "child" });
      if (node.hasBot) {
        const info = botStateText(node, t, i18n.lang, Date.now() / 1000);
        const line = h("span", { class: "bot-line", "data-bot-state": info.state },
          h("span", { class: "dot-wrap", "aria-hidden": "true" }, h("span", { class: `dot ${info.shape}` })),
          h("span", { class: "bot-text" }, h("span", { class: "bot-label" }, info.label), info.detail ? h("span", { class: "bot-detail" }, info.detail) : null));
        block.append(line);
      }
      if (node.childActive) {
        block.append(h("span", { class: "bot-line", "data-bot-state": "child" },
          h("span", { class: "dot-wrap", "aria-hidden": "true" }, h("span", { class: "dot info" })),
          h("span", { class: "bot-text" }, h("span", { class: "bot-label" }, t("tree.child.active")))));
      }
      return block;
    },
  });
  const treeSlot = h("div", { class: "tree-slot", style: { flex: "1", minHeight: "0", display: "flex", flexDirection: "column" } });

  const menuButton = iconButton({ icon: "menu", label: t("a.menu"), ariaHasPopup: "menu", onClick: (event) => openMainMenu(event.currentTarget) });
  menuButton.id = "main-menu-btn";
  const searchButton = h("button", { type: "button", onclick: () => openSearch() }, icon("search"), h("span", null, t("a.search")), h("kbd", { class: "only-pointer" }, "Ctrl K"));
  const findNode = (list, id) => {
    for (const node of list || []) {
      if (node.id === id) return node;
      const found = findNode(node.children, id);
      if (found) return found;
    }
    return null;
  };
  const newFolderButton = h("button", { type: "button", class: "side-new", onclick: () => {
    const current = router.current;
    const parentId = current.view === "folder" && findNode(treeNodes, current.folder) ? current.folder : "";
    openNewFolder({ services, store, parentId, onCreated: onFolderCreated });
  } }, icon("plus"), h("span", null, t("newfolder.action")));
  const foot = h("nav", { class: "side-foot", "aria-label": t("nav.bottom") });
  for (const [page, iconName, key] of PAGES) {
    foot.append(h("a", { class: "nav-item", href: `#/${page}`, "data-page": page }, icon(iconName), h("span", null, t(key)), h("span", { class: "badge accent num", hidden: true, "data-badge": page })));
  }
  el.append(
    h("header", { class: "hb" }, h("div", { class: "brand" }, icon("quill", "brand-mark"), h("span", null, t("app.title"))), menuButton),
    h("div", { class: "side-search" }, searchButton),
    h("div", { class: "side-new-wrap" }, newFolderButton),
    h("div", { class: "side-label" }, h("span", null, t("nav.folders"))),
    treeSlot,
    foot,
  );

  function paintTree() {
    if (treeState.status === "ready") {
      if (tree.el.parentNode !== treeSlot) treeSlot.replaceChildren(tree.el);
      return;
    }
    treeSlot.replaceChildren();
    if (treeState.status === "loading") treeSlot.append(h("div", { class: "tree-state" }, skeleton({ rows: 6 })));
    else if (treeState.status === "error") treeSlot.append(statusPage({ icon: "offline", title: t("tree.error.title"), text: t("tree.error.text"), action: { label: t("a.retry"), onClick: () => treeState.retry?.() }, compact: true }));
    else if (treeState.status === "empty") treeSlot.append(statusPage({ icon: "folder", title: t("tree.empty.title"), text: t("tree.empty.text"), compact: true }));
  }

  function paintCurrent() {
    for (const link of foot.querySelectorAll("a")) {
      if (route.view === "page" && link.dataset.page === route.page) link.setAttribute("aria-current", "page");
      else link.removeAttribute("aria-current");
    }
    if (treeState.status === "ready") {
      const wanted = route.view === "folder" ? route.folder : null;
      // Re-selecting the same row on a live refresh would scroll it into view and move the tree.
      if (selectedId !== wanted) {
        selectedId = wanted;
        tree.setSelected(wanted);
      }
    }
  }

  paintTree();
  return {
    el,
    tree,
    setTree(state, nodes) {
      const scroll = treeState.status === "ready" && tree.el.parentNode === treeSlot ? tree.el.scrollTop : null;
      treeState = state;
      treeNodes = nodes || [];
      nodeIndex = new Map();
      const indexAll = (list) => { for (const node of list || []) { nodeIndex.set(node.id, node); indexAll(node.children); } };
      indexAll(treeNodes);
      if (state.status === "ready") {
        if (!expandedApplied) {
          tree.setExpanded(store.getJson("expanded", treeNodes.map((node) => node.id)));
          expandedApplied = true;
        }
        tree.setNodes(treeNodes);
      }
      paintTree();
      paintCurrent();
      if (scroll !== null && tree.el.parentNode === treeSlot) tree.el.scrollTop = scroll;
    },
    /** Refresh elapsed times in place without rebuilding the tree (keeps focus and scroll). */
    tick() {
      if (treeState.status !== "ready" || !tree.el.isConnected) return;
      for (const block of tree.el.querySelectorAll('.state-block[data-bot-state="working"]')) {
        const node = nodeIndex.get(block.dataset.id);
        if (!node) continue;
        const fresh = h("div", { class: "state-block", "data-id": node.id, "data-bot-state": "working" });
        const info = botStateText(node, t, i18n.lang, Date.now() / 1000);
        fresh.append(h("span", { class: "bot-line", "data-bot-state": info.state },
          h("span", { class: "dot-wrap", "aria-hidden": "true" }, h("span", { class: `dot ${info.shape}` })),
          h("span", { class: "bot-text" }, h("span", { class: "bot-label" }, info.label), info.detail ? h("span", { class: "bot-detail" }, info.detail) : null)));
        if (node.childActive) {
          fresh.append(h("span", { class: "bot-line", "data-bot-state": "child" },
            h("span", { class: "dot-wrap", "aria-hidden": "true" }, h("span", { class: "dot info" })),
            h("span", { class: "bot-text" }, h("span", { class: "bot-label" }, t("tree.child.active")))));
        }
        block.replaceWith(fresh);
      }
    },
    /** Count next to a global entry (0 or null hides it). The link gets the count in its accessible name. */
    setBadge(page, count) {
      const link = foot.querySelector(`a[data-page="${page}"]`);
      const badge = link?.querySelector("[data-badge]");
      if (!link || !badge) return;
      badge.hidden = !count;
      badge.textContent = count > 99 ? "99+" : String(count || "");
      if (count) link.setAttribute("aria-label", `${t(`nav.${page}`)}, ${t("nav.badge", { n: count })}`);
      else link.removeAttribute("aria-label");
    },
    setRoute(next) {
      route = next;
      paintCurrent();
    },
  };
}
