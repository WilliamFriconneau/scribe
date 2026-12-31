// SPDX-License-Identifier: AGPL-3.0-only
// The diagram: a zoomable, pannable canvas of folder nodes joined by branch lines. Only the nodes
// and lines that meet the visible window exist in the DOM, so 400 folders stay fast. Nodes are
// positioned in world units; one transform on the canvas does the pan and the zoom.

import { h, svg } from "../../core/dom.js";
import { icon } from "../../icons.js";
import { SIZE, visibleIds, edgePath } from "./model.js";
import { workerElement } from "./workers.js";
import { budgetElement } from "./budgets.js";

export const ASSISTANT_TYPE = "application/x-scribe-assistant";
const MIN_ZOOM = 0.3;
/** Cards at full size: text of 13 px and targets of 24 px. The views opened by the page never go below it; zooming out is the reader's choice. */
export const READABLE_ZOOM = 1;
const MAX_ZOOM = 1.6;
const MARGIN = 320;
const STATE_DOT = { idle: "", working: "busy", error: "danger", running: "busy", waiting: "warn", stuck: "danger", paused: "info" };

const clamp = (value, low, high) => Math.max(low, Math.min(high, value));

/** The DOM of one node. `info` comes from the page (see `nodeInfo` in page-tree.js). */
export function nodeElement(info, L, on, money) {
  if (info.kind === "worker") return workerElement(info, L, money, on);
  const el = h("div", {
    class: `tnode${info.overlay && info.budget ? ` use-${info.budget.day.level}` : ""}${info.selected ? " sel" : ""}${info.hit || info.modeHit || info.roleHit ? " hit" : ""}`,
    role: "treeitem",
    id: `tn-${info.domId}`,
    "data-id": info.id,
    tabindex: info.selected ? "0" : "-1",
    "aria-level": String(info.level),
    "aria-posinset": String(info.posinset),
    "aria-setsize": String(info.setsize),
    "aria-expanded": info.hasKids ? String(!info.collapsed) : undefined,
    "aria-label": info.summary,
  });
  const menu = h("button", { type: "button", class: "tnm", "aria-haspopup": "menu", "aria-label": L("tree.node.menu", { name: info.label }), "data-tip": L("tree.node.menu", { name: info.label }), onclick: (event) => {
    event.stopPropagation();
    on.menu(info.id, event.currentTarget);
  } }, icon("more"));
  const name = h("span", { class: "tname", "data-tip": info.label }, info.label);
  const chipLink = info.dispatcher ? h("a", { class: "chip", href: "#/veilleur", "aria-label": L("tree.veilleur"), "data-tip": L("tree.veilleur") }, icon("eye")) : null;
  const dot = h("span", { class: `dot ${STATE_DOT[info.state] || ""}`, "aria-hidden": "true" });
  const engine = h("span", { class: `eng ${info.engine ? (info.engine.explicit ? "solid" : "faded") : "none"}`, "data-tip": info.engineTip }, h("span", null, info.engineLabel));
  const mode = h("span", { class: `mode ${info.mode.explicit ? "solid" : "faded"}`, "data-tip": info.modeTip }, h("span", null, info.modeLabel));
  const roles = info.roles ? h("span", { class: `rolebadge ${info.roles.explicit ? "solid" : "faded"}`, "data-tip": info.rolesTip }, h("span", null, info.rolesLabel)) : null;
  const row3 = h("div", { class: "tn3" },
    h("span", { "data-tip": L("tree.todo") }, h("span", { class: "num" }, info.todo === null ? "–" : String(info.todo)), h("span", null, L("tree.todo.word", { n: info.todo ?? 0 }))),
    h("span", { "data-tip": L("tree.laws") }, h("span", { class: "num" }, info.laws === null ? "–" : String(info.laws)), h("span", null, L("tree.laws.word", { n: info.laws ?? 0 }))),
    info.cost ? h("span", { class: "cost", "data-tip": L("tree.cost") }, h("span", { class: "num" }, info.cost)) : null,
  );
  if (info.hasKids) {
    row3.append(h("button", { type: "button", class: "tog", "aria-label": L(info.collapsed ? "tree.expand" : "tree.collapse", { name: info.label }), "data-tip": L(info.collapsed ? "tree.expand" : "tree.collapse", { name: info.label }), onclick: (event) => {
      event.stopPropagation();
      on.toggle(info.id);
    } }, icon(info.collapsed ? "plus" : "minus"), h("span", { class: "num" }, String(info.descendants))));
  }
  el.append(...[
    h("div", { class: "tn1" }, icon("folder", "ficon"), name, chipLink, menu),
    h("div", { class: "tn2" }, h("span", { class: "status" }, dot, info.stateLabel), mode),
    h("div", { class: "tn2b" }, engine, roles),
    info.budget ? budgetElement(info.budget, L, money) : null,
    row3,
  ].filter(Boolean));
  return el;
}

/**
 * The size of the cards, measured on the very cards to show (`cards`, not yet in the page): as tall
 * as the fullest one needs, so that no name and no row is cut and no card is padded with blank room.
 * It follows the text size. `deepest` is null for the left to right diagram; on a narrow screen it
 * is the depth of the deepest card, and the size then describes a stacked layout that fits the width.
 */
export function cardSize(cards, deepest = null) {
  const k = parseFloat(getComputedStyle(document.documentElement).fontSize) / 16 || 1;
  const indent = deepest === null ? 0 : Math.round(16 * k);
  const full = Math.round(SIZE.w * k);
  const w = indent ? Math.min(full, Math.max(Math.round(200 * k), innerWidth - 32 - indent * deepest)) : full;
  for (const card of cards) {
    card.classList.add("probe");
    card.removeAttribute("id");
    card.style.width = `${w}px`;
  }
  const box = h("div", { "aria-hidden": "true" }, ...cards);
  document.body.append(box);
  const height = cards.reduce((most, card) => Math.max(most, card.offsetHeight), 0);
  box.remove();
  return { w, h: height, colW: Math.round(SIZE.colW * k), rowH: height + Math.round((SIZE.rowH - SIZE.h) * k), indent };
}

export function createDiagram({ L, getLayout, info, edgeKind, on, isOverride, money }) {
  const canvas = h("div", { class: "tv-canvas", role: "tree", "aria-label": L("tree.label") });
  const edgeLayer = svg("svg", { class: "tv-edges", width: "1", height: "1", "aria-hidden": "true" });
  const pathIn = svg("path", { class: "in" });
  const pathArrow = svg("path", { class: "ar" });
  const pathOver = svg("path", { class: "ov" });
  const pathWork = svg("path", { class: "wk" });
  edgeLayer.append(pathIn, pathArrow, pathOver, pathWork);
  canvas.append(edgeLayer);
  const viewport = h("div", { class: "tv", tabindex: "-1" }, canvas);
  const els = new Map();
  let lay = getLayout();
  let selected = null;
  let view = { tx: 40, ty: 24, s: 0.9 };
  let frame = 0;
  let controls = null;
  let mini = null;

  const size = () => ({ w: viewport.clientWidth || 800, h: viewport.clientHeight || 500 });
  const worldRect = (margin) => {
    const { w, h: height } = size();
    return { x: -view.tx / view.s - margin, y: -view.ty / view.s - margin, w: w / view.s + margin * 2, h: height / view.s + margin * 2 };
  };

  function paintEdges(rect) {
    let inD = "";
    let arrowD = "";
    let overD = "";
    let workD = "";
    for (const [from, to] of lay.edges) {
      const a = lay.nodes.get(from);
      const b = lay.nodes.get(to);
      const path = edgePath(a, b, lay.size);
      const top = Math.min(path.y1, path.y2);
      const bottom = Math.max(path.y1, path.y2);
      if (path.x2 < rect.x || path.x1 > rect.x + rect.w || bottom < rect.y || top > rect.y + rect.h) continue;
      const kind = edgeKind(to);
      if (kind === "worker") workD += path.d;
      else if (kind === "own") overD += path.d;
      else {
        inD += path.d;
        if (kind === "inherit") arrowD += path.arrow;
      }
    }
    pathIn.setAttribute("d", inD);
    pathArrow.setAttribute("d", arrowD);
    pathOver.setAttribute("d", overD);
    pathWork.setAttribute("d", workD);
  }

  function render() {
    frame = 0;
    canvas.style.transform = `translate(${view.tx}px,${view.ty}px) scale(${view.s})`;
    const rect = worldRect(MARGIN);
    const want = new Set(visibleIds(lay, rect));
    if (selected && lay.nodes.has(selected)) want.add(selected);
    for (const [id, el] of [...els]) {
      if (want.has(id) || el.contains(document.activeElement)) continue;
      el.remove();
      els.delete(id);
    }
    for (const id of want) {
      if (els.has(id)) continue;
      const el = nodeElement(info(id), L, on, money);
      const at = lay.nodes.get(id);
      el.style.width = `${lay.size.w}px`;
      el.style.height = `${lay.size.h}px`;
      el.style.transform = `translate(${at.x}px,${at.y}px)`;
      canvas.append(el);
      els.set(id, el);
    }
    paintEdges(rect);
    mini?.paintView();
  }
  const schedule = () => {
    if (!frame) frame = requestAnimationFrame(render);
  };

  function animate() {
    canvas.classList.add("anim");
    clearTimeout(animate.timer);
    animate.timer = setTimeout(() => canvas.classList.remove("anim"), 320);
  }

  function zoomAt(factor, px, py) {
    const s = clamp(view.s * factor, MIN_ZOOM, MAX_ZOOM);
    const ratio = s / view.s;
    view = { tx: px - (px - view.tx) * ratio, ty: py - (py - view.ty) * ratio, s };
    schedule();
  }

  function centerOn(id, zoom, { smooth = true } = {}) {
    const at = lay.nodes.get(id);
    if (!at) return;
    const { w, h: height } = size();
    const s = zoom ? clamp(zoom, MIN_ZOOM, MAX_ZOOM) : view.s;
    if (smooth) animate();
    view = { s, tx: w / 2 - (at.x + lay.size.w / 2) * s, ty: height / 2 - (at.y + lay.size.h / 2) * s };
    render();
  }

  /**
   * Scale the diagram to the window, never below `least`. When the tree is too big to fit at that scale
   * the view opens on the selected folder (or the top left) instead of shrinking the text. A diagram
   * narrower than the window is centred. On a phone the stacked layout fits the width.
   */
  function fit(least = MIN_ZOOM) {
    const { w, h: height } = size();
    const narrow = matchMedia("(max-width: 720px)").matches;
    const floor = typeof least === "number" ? least : MIN_ZOOM;
    const raw = narrow ? (w - 32) / lay.w : Math.min(w / (lay.w + 80), height / (lay.h + 60));
    const s = clamp(raw, floor, 1);
    animate();
    const at = raw < s && selected ? lay.nodes.get(selected) : null;
    // Centring on the selected folder must not leave a blank band on a side where the diagram has
    // nothing more to show: the offset stays between the near edge and the far edge of the diagram.
    const along = (wanted, span, room) => Math.max(Math.min(24, wanted), Math.min(24, room - span * s - 24));
    const edge = narrow ? 16 : 24;
    const spare = w - lay.w * s;
    let tx = edge;
    // Stacked (phone): the left edge, or further left when the selected card would be cut on the right.
    if (narrow) tx = at ? Math.min(edge, w - (at.x + lay.size.w) * s - edge) : edge;
    else if (spare > 96) tx = spare / 2;
    else if (at) tx = along(w / 2 - (at.x + lay.size.w / 2) * s, lay.w, w);
    view = { s, tx, ty: at ? along(height / 2 - (at.y + lay.size.h / 2) * s, lay.h, height) : edge };
    render();
  }

  function reveal(id) {
    const at = lay.nodes.get(id);
    if (!at) return;
    const { w, h: height } = size();
    const sx = view.tx + at.x * view.s;
    const sy = view.ty + at.y * view.s;
    if (sx < 0 || sy < 0 || sx > w - lay.size.w * view.s || sy > height - lay.size.h * view.s) centerOn(id);
  }

  // ---- pan, pinch, wheel ----------------------------------------------------------------
  const pointers = new Map();
  let gesture = null;
  viewport.addEventListener("pointerdown", (event) => {
    if (event.target.closest(".tnode, .tv-tools, .tv-mini")) return;
    if (event.button !== 0 && event.pointerType === "mouse") return;
    pointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
    viewport.setPointerCapture(event.pointerId);
    viewport.classList.add("pan");
    gesture = { ...view, points: [...pointers.values()].map((p) => ({ ...p })) };
  });
  viewport.addEventListener("pointermove", (event) => {
    if (!pointers.has(event.pointerId) || !gesture) return;
    pointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
    const now = [...pointers.values()];
    if (now.length >= 2 && gesture.points.length >= 2) {
      const [a0, b0] = gesture.points;
      const [a1, b1] = now;
      const d0 = Math.hypot(a0.x - b0.x, a0.y - b0.y) || 1;
      const d1 = Math.hypot(a1.x - b1.x, a1.y - b1.y);
      const box = viewport.getBoundingClientRect();
      const s = clamp(gesture.s * (d1 / d0), MIN_ZOOM, MAX_ZOOM);
      const cx0 = (a0.x + b0.x) / 2 - box.left;
      const cy0 = (a0.y + b0.y) / 2 - box.top;
      const cx1 = (a1.x + b1.x) / 2 - box.left;
      const cy1 = (a1.y + b1.y) / 2 - box.top;
      view = { s, tx: cx1 - (cx0 - gesture.tx) * (s / gesture.s), ty: cy1 - (cy0 - gesture.ty) * (s / gesture.s) };
    } else {
      const start = gesture.points[0];
      view = { s: gesture.s, tx: gesture.tx + event.clientX - start.x, ty: gesture.ty + event.clientY - start.y };
    }
    schedule();
  });
  const endPointer = (event) => {
    pointers.delete(event.pointerId);
    if (pointers.size === 0) {
      gesture = null;
      viewport.classList.remove("pan");
    } else gesture = { ...view, points: [...pointers.values()].map((p) => ({ ...p })) };
  };
  viewport.addEventListener("pointerup", endPointer);
  viewport.addEventListener("pointercancel", endPointer);
  viewport.addEventListener("wheel", (event) => {
    event.preventDefault();
    const box = viewport.getBoundingClientRect();
    const factor = Math.exp(-event.deltaY * (event.ctrlKey ? 0.01 : 0.0015));
    zoomAt(factor, event.clientX - box.left, event.clientY - box.top);
  }, { passive: false });

  // ---- drops of an assistant from the palette ---------------------------------------------
  let over = null;
  const clearOver = () => {
    over?.classList.remove("over");
    over = null;
  };
  viewport.addEventListener("dragover", (event) => {
    if (!event.dataTransfer?.types?.includes(ASSISTANT_TYPE)) return;
    const node = event.target.closest(".tnode");
    if (!node) return clearOver();
    event.preventDefault();
    event.dataTransfer.dropEffect = "copy";
    if (over !== node) {
      clearOver();
      over = node;
      node.classList.add("over");
    }
  });
  viewport.addEventListener("dragleave", (event) => {
    if (!viewport.contains(event.relatedTarget)) clearOver();
  });
  viewport.addEventListener("drop", (event) => {
    const node = event.target.closest(".tnode");
    const assistant = event.dataTransfer?.getData(ASSISTANT_TYPE);
    clearOver();
    if (!node || !assistant) return;
    event.preventDefault();
    on.drop(node.dataset.id, assistant);
  });

  // ---- clicks and keys on nodes (the page decides what they do) ----------------------------------
  viewport.addEventListener("click", (event) => {
    const node = event.target.closest(".tnode");
    if (node && !event.target.closest("button, a")) on.select(node.dataset.id, { focus: true });
  });
  viewport.addEventListener("dblclick", (event) => {
    const node = event.target.closest(".tnode");
    if (node && !event.target.closest("button, a")) on.open(node.dataset.id);
  });
  viewport.addEventListener("keydown", (event) => {
    const node = event.target.closest(".tnode");
    if (node && event.target === node) on.key(event, node.dataset.id);
    else if (!node) on.key(event, null);
  });

  // ---- tools, legend, mini map -----------------------------------------------------------------
  const button = (iconName, label, handler) => h("button", { type: "button", class: "btn icon", "aria-label": label, "data-tip": label, onclick: handler }, icon(iconName));
  controls = h("div", { class: "tv-tools" },
    button("plus", L("tree.zoom.in"), () => zoomAt(1.25, size().w / 2, size().h / 2)),
    button("minus", L("tree.zoom.out"), () => zoomAt(0.8, size().w / 2, size().h / 2)),
    button("expand", L("tree.fit"), () => fit()));
  const legend = h("div", { class: "tv-legend", "aria-label": L("tree.legend") },
    h("span", null, h("i", { class: "lg" }), L("tree.legend.inherit")),
    h("span", null, h("i", { class: "lg ov" }), L("tree.legend.own")),
    h("span", null, h("span", { class: "eng solid" }, h("span", null, "A")), " ", h("span", { class: "eng faded" }, h("span", null, "A")), " ", L("tree.legend.badge")));
  const miniSvg = svg("svg", { role: "img", "aria-label": L("tree.mini") });
  const miniRest = svg("path", { class: "mr" });
  const miniOwn = svg("path", { class: "mo" });
  const miniView = svg("rect", { class: "mv" });
  miniSvg.append(miniRest, miniOwn, miniView);
  const miniBox = h("div", { class: "tv-mini" }, miniSvg);
  // Closed until asked for: an open map covers the cards under it.
  miniBox.hidden = true;
  const miniToggle = button("grid", L("tree.mini"), () => {
    miniBox.hidden = !miniBox.hidden;
    miniToggle.setAttribute("aria-pressed", String(!miniBox.hidden));
  });
  miniToggle.classList.add("tv-minibtn");
  miniToggle.setAttribute("aria-pressed", "false");
  controls.append(miniToggle);
  const MW = 170;
  // One scale per axis: a long, narrow tree drawn at a single scale would be a thin line.
  let mh = 110;
  let msx = 1;
  let msy = 1;
  let mx = 0;
  let my = 0;
  mini = {
    paintNodes() {
      const bw = lay.w + 40;
      const bh = lay.h + 40;
      msx = Math.min(MW / bw, 0.2);
      mh = Math.round(clamp(bh * msx, 60, 200));
      msy = Math.min(mh / bh, msx);
      mx = (MW - bw * msx) / 2 + 20 * msx;
      my = (mh - bh * msy) / 2 + 20 * msy;
      miniSvg.setAttribute("width", String(MW));
      miniSvg.setAttribute("height", String(mh));
      let rest = "";
      let own = "";
      for (const [id, at] of lay.nodes) {
        const width = (lay.size.w * msx).toFixed(1);
        const rect = `M${(mx + at.x * msx).toFixed(1)} ${(my + at.y * msy).toFixed(1)}h${width}v${Math.max(1, lay.size.h * msy).toFixed(1)}h-${width}z`;
        if (isOverride(id)) own += rect;
        else rest += rect;
      }
      miniRest.setAttribute("d", rest);
      miniOwn.setAttribute("d", own);
    },
    paintView() {
      const { w, h: height } = size();
      // Kept inside the map, so that its outline shows when the window holds more than the tree.
      const x = clamp(mx - (view.tx / view.s) * msx, 1, MW - 1);
      const y = clamp(my - (view.ty / view.s) * msy, 1, mh - 1);
      const right = clamp(mx + ((w - view.tx) / view.s) * msx, 1, MW - 1);
      const bottom = clamp(my + ((height - view.ty) / view.s) * msy, 1, mh - 1);
      miniView.setAttribute("x", x.toFixed(1));
      miniView.setAttribute("y", y.toFixed(1));
      miniView.setAttribute("width", Math.max(0, right - x).toFixed(1));
      miniView.setAttribute("height", Math.max(0, bottom - y).toFixed(1));
    },
  };
  const fromMini = (event) => {
    const box = miniSvg.getBoundingClientRect();
    const wx = (event.clientX - box.left - mx) / msx;
    const wy = (event.clientY - box.top - my) / msy;
    const { w, h: height } = size();
    view = { s: view.s, tx: w / 2 - wx * view.s, ty: height / 2 - wy * view.s };
    schedule();
  };
  miniBox.addEventListener("pointerdown", (event) => {
    miniBox.setPointerCapture(event.pointerId);
    fromMini(event);
    const move = (e) => fromMini(e);
    const up = () => {
      miniBox.removeEventListener("pointermove", move);
      miniBox.removeEventListener("pointerup", up);
    };
    miniBox.addEventListener("pointermove", move);
    miniBox.addEventListener("pointerup", up);
  });
  viewport.append(controls, miniBox);

  const resizeObserver = typeof ResizeObserver === "function" ? new ResizeObserver(() => schedule()) : null;
  resizeObserver?.observe(viewport);

  return {
    el: viewport,
    legend,
    render,
    fit,
    centerOn,
    reveal,
    zoomBy: (factor) => zoomAt(factor, size().w / 2, size().h / 2),
    get view() {
      return { ...view };
    },
    renderedIds: () => [...els.keys()],
    nodeEl: (id) => els.get(id) || null,
    /** A new layout (fold, focus): redraw everything, keep the focus where it was. */
    setLayout(next) {
      const hadFocus = els.get(selected)?.contains(document.activeElement);
      lay = next;
      for (const el of els.values()) el.remove();
      els.clear();
      mini.paintNodes();
      render();
      if (hadFocus) els.get(selected)?.focus({ preventScroll: true });
    },
    /** The content of nodes changed (binding, state, search): rebuild them in place. */
    refresh() {
      const hadFocus = els.get(selected)?.contains(document.activeElement);
      for (const el of els.values()) el.remove();
      els.clear();
      mini.paintNodes();
      render();
      if (hadFocus) els.get(selected)?.focus({ preventScroll: true });
    },
    setSelected(id) {
      selected = id;
      for (const [key, el] of els) {
        el.classList.toggle("sel", key === id);
        el.tabIndex = key === id ? 0 : -1;
      }
      if (id && !els.has(id)) render();
    },
    focusNode(id) {
      selected = id;
      reveal(id);
      render();
      for (const [key, el] of els) {
        el.classList.toggle("sel", key === id);
        el.tabIndex = key === id ? 0 : -1;
      }
      els.get(id)?.focus({ preventScroll: true });
    },
    destroy() {
      cancelAnimationFrame(frame);
      resizeObserver?.disconnect();
    },
  };
}
