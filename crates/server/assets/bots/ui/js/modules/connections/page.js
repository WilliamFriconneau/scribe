// SPDX-License-Identifier: AGPL-3.0-only
// Global page "Connections": Scribe in the centre, "Sources and tools" on the left, "Clients" on the
// right, one add button on each side for the add flows, and a detail panel for the selected node. The map is
// two real lists (so a screen reader and a phone get lists); a drawn layer only adds the edges.

import { whyFailed } from "../../core/errors.js";
import harnessStrings from "../harness/strings.js";
import { harnessApi } from "../harness/data.js";
import { openAddClient } from "./add-client.js";
import { openAddSource } from "./add-source.js";
import { KIND_ICON, STATUS_DOT, buildNodes, isStale, sideOf, statusKey } from "./model.js";
import { renderPanel } from "./panel.js";
import strings from "./strings.js";

const CAP = 8;
// A line to Scribe means "in use": nothing is drawn for what is not there yet or no longer works by choice.
const LINKED = new Set(["connected", "idle", "error"]);

export default {
  id: "connections",
  kind: "page",
  icon: "plug",
  titleKey: "page.connections.title",
  async mount(container, ctx) {
    try {
      return await mountPage(container, ctx);
    } catch (error) {
      if (error?.name === "AbortError") return undefined;
      throw error;
    }
  },
};

async function mountPage(container, ctx) {
  const { ui } = ctx;
  const { h, icon, button, status, skeleton, statusPage } = ui;
  ctx.i18n.add(harnessStrings);
  ctx.i18n.add(strings);
  ctx.useStyle(new URL("./connections.css", import.meta.url));
  const tr = ctx.t;
  const page = h("div", { class: "module-root page wide conn-page" });
  container.append(page);
  page.append(h("div", { "aria-label": tr("conn.loading") }, skeleton({ rows: 4 })));

  const state = { nodes: [], selected: null, expanded: { sources: false, clients: false } };
  let stopEdges = () => {};

  async function load() {
    const [connections, overview] = await Promise.all([
      ctx.api.get(`connections?lang=${ctx.i18n.lang}`, { signal: ctx.signal }).catch((e) => (e?.name === "AbortError" ? Promise.reject(e) : { error: e })),
      harnessApi(ctx.api).overview({ signal: ctx.signal }).catch((e) => (e?.name === "AbortError" ? Promise.reject(e) : null)),
    ]);
    if (ctx.signal.aborted) return false;
    if (connections.error) {
      page.replaceChildren(statusPage({ icon: connections.error.offline ? "offline" : "warn", title: tr("conn.error.title"), text: whyFailed(connections.error, tr("conn.error.text"), tr("err.failed")), action: { label: tr("a.retry"), onClick: () => load().then((ok) => ok && draw()) } }));
      return false;
    }
    state.nodes = buildNodes({ connections, overview });
    state.overview = overview;
    return true;
  }

  const nodeLabel = (node) => node.label || tr(`conn.kind.${node.kind}`);
  const statusLabel = (node) => tr(statusKey(node));

  function nodeButton(node) {
    const selected = state.selected === node.id;
    const el = h("button", {
      type: "button", class: "conn-node", "data-node": node.id, "data-status": node.status, "data-side": node.side,
      "aria-pressed": String(selected), "aria-controls": "conn-detail",
      "aria-label": tr("conn.node.label", { name: nodeLabel(node), kind: tr(`conn.kind.${node.kind}`), status: statusLabel(node) }),
      onclick: () => select(selected ? null : node.id, true),
    },
      h("span", { class: "prefix" }, icon(KIND_ICON[node.kind] || "plug")),
      h("span", { class: "conn-text" },
        h("span", { class: "conn-name", "data-tip": nodeLabel(node) }, nodeLabel(node)),
        h("span", { class: "conn-sub" }, tr(`conn.kind.${node.kind}`))),
      status({ kind: STATUS_DOT[node.status] || "neutral", label: statusLabel(node) }));
    return h("li", null, el);
  }

  function column(side, titleKey, textKey, addKey, onAdd) {
    const all = sideOf(state.nodes, side);
    const open = state.expanded[side];
    // A long list folds its expired and revoked accesses away; a short one shows everything.
    const current = all.filter((node) => !isStale(node));
    const shown = open || all.length <= CAP ? all : current.slice(0, CAP);
    const folded = all.length - shown.length;
    const heading = `conn-h-${side}`;
    const list = h("ul", { class: "conn-list", "aria-labelledby": heading });
    for (const node of shown) list.append(nodeButton(node));
    if (!all.length) list.append(h("li", { class: "conn-empty" }, tr(side === "sources" ? "conn.empty.sources" : "conn.empty.clients")));
    if (all.length > CAP) {
      const label = open ? tr("conn.less") : current.length > CAP ? tr(`conn.more.${side}`, { n: folded }) : tr("conn.stale.show", { n: folded });
      list.append(h("li", null, button({ label, variant: "flat", size: "sm", ariaExpanded: open, onClick: () => { state.expanded[side] = !open; draw(); } })));
    }
    return h("section", { class: `conn-col ${side}`, "aria-labelledby": heading },
      h("header", null,
        h("div", null, h("h3", { id: heading }, tr(titleKey)), h("p", null, tr(textKey))),
        button({ label: tr(addKey), icon: "plus", size: "sm", onClick: onAdd })),
      list);
  }

  function drawEdges(map, svg) {
    const paint = () => {
      const box = map.getBoundingClientRect();
      const centre = map.querySelector(".conn-centre")?.getBoundingClientRect();
      svg.replaceChildren();
      if (!centre || getComputedStyle(svg).display === "none") return;
      svg.setAttribute("viewBox", `0 0 ${box.width} ${box.height}`);
      for (const el of map.querySelectorAll(".conn-node")) {
        const r = el.getBoundingClientRect();
        if (!LINKED.has(el.dataset.status)) continue;
        const left = el.dataset.side === "sources";
        const x1 = (left ? r.right : r.left) - box.left;
        const y1 = r.top + r.height / 2 - box.top;
        const x2 = (left ? centre.left : centre.right) - box.left;
        const y2 = centre.top + centre.height / 2 - box.top;
        const mid = (x1 + x2) / 2;
        const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
        path.setAttribute("d", `M${x1} ${y1} C${mid} ${y1} ${mid} ${y2} ${x2} ${y2}`);
        path.setAttribute("class", `conn-edge${el.getAttribute("aria-pressed") === "true" ? " on" : ""}${el.dataset.status === "error" ? " bad" : ""}`);
        svg.append(path);
      }
    };
    const observer = new ResizeObserver(paint);
    observer.observe(map);
    paint();
    return () => observer.disconnect();
  }

  const detail = h("section", { class: "conn-detail", id: "conn-detail", tabindex: "-1", hidden: true });

  function select(id, focus) {
    state.selected = id;
    draw(focus);
  }

  function draw(focus = false) {
    stopEdges();
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("class", "conn-edges");
    svg.setAttribute("aria-hidden", "true");
    svg.setAttribute("focusable", "false");
    const centre = h("div", { class: "conn-centre" }, h("span", { class: "conn-logo" }, icon("quill")), h("strong", null, tr("conn.centre")), h("span", null, tr("conn.centre.text")));
    const map = h("div", { class: "conn-map", role: "group", "aria-label": tr("conn.map") },
      svg,
      column("sources", "conn.sources", "conn.sources.text", "conn.add.source", addSource),
      centre,
      column("clients", "conn.clients", "conn.clients.text", "conn.add.client", addClient));
    const head = h("header", { class: "conn-head" }, h("p", null, tr("conn.intro")));
    page.replaceChildren(head, map, detail);
    const node = state.nodes.find((n) => n.id === state.selected);
    detail.hidden = !node;
    if (node) {
      renderPanel({ ctx, node, nodes: state.nodes, container: detail, reload, close: () => select(null), overview: state.overview });
      if (focus) {
        detail.scrollIntoView({ block: "nearest" });
        detail.focus({ preventScroll: true });
      }
    } else detail.replaceChildren();
    stopEdges = drawEdges(map, svg);
  }

  async function reload() {
    if (await load()) draw();
  }
  const addSource = () => openAddSource(ctx, { nodes: state.nodes, done: reload });
  const addClient = () => openAddClient(ctx, { nodes: state.nodes, done: reload });

  if (await load()) {
    draw();
    if (ctx.route.query?.add === "source") addSource();
    else if (ctx.route.query?.add === "client") addClient();
  }
  return () => stopEdges();
}
