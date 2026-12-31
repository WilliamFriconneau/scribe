// SPDX-License-Identifier: AGPL-3.0-only
// Global page "tree" (the start page): the whole organisation as a zoomable diagram, or as a
// Plan (outline), with the assistant of each branch, inheritance, and assignment by drag and drop
// or by menu. The data model is in tree/model.js, the live and fixture sources in tree/.

import { modelName } from "../core/text.js";
import strings from "./tree/strings.js";
import { resolveBinding, resolveMode, resolveRoles, MODES, descendants, layout, search, defaultCollapsed, ancestors, setOwn, setMode, setRoles, isWorkerId, shorten, WORKER_PREFIX } from "./tree/model.js";
import { groupByCreator, workerInfo, openWorkersDialog } from "./tree/workers.js";
import { poolInfo, openBudgetDialog } from "./tree/budgets.js";
import { createDiagram, nodeElement, cardSize, ASSISTANT_TYPE, READABLE_ZOOM } from "./tree/diagram.js";
import { createOutline } from "./tree/outline.js";
import { openAssign, openPickBranch } from "./tree/assign.js";
import { liveSource, loadStates, loadBudgets } from "./tree/source.js";
import { fixtureSource } from "./tree/fixture.js";
import { botStateText, childStateText } from "../frame/bot-state.js";

const STORE_KEY = "scribe.tree.collapsed";
const STATE_KEYS = { idle: "tree.state.idle", running: "tree.state.running", waiting: "tree.state.waiting", stuck: "tree.state.stuck", paused: "tree.state.paused" };

function readCollapsed(model) {
  try {
    const stored = JSON.parse(localStorage.getItem(STORE_KEY) || "null");
    if (Array.isArray(stored)) return new Set(stored.filter((id) => model.byId.has(id)));
  } catch {
    /* storage can be blocked: use the default */
  }
  return defaultCollapsed(model);
}

function saveCollapsed(set) {
  try {
    localStorage.setItem(STORE_KEY, JSON.stringify([...set]));
  } catch {
    /* ignore */
  }
}

export default {
  id: "tree",
  kind: "page",
  icon: "tree",
  titleKey: "nav.tree",
  async mount(container, ctx) {
    ctx.i18n.add(strings);
    ctx.useStyle(new URL("./tree/tree.css", import.meta.url));
    const { ui } = ctx;
    const { h } = ui;
    const L = (key, params) => ctx.t(key, params);
    const fixtureCount = Number.parseInt(ctx.route.query?.fixture, 10);
    const source = Number.isFinite(fixtureCount) && fixtureCount > 0 ? fixtureSource(Math.min(fixtureCount, 2000)) : liveSource(ctx.api, ctx.signal);

    const root = h("div", { class: "module-root tv-root" });
    container.append(root);
    root.append(ui.skeleton({ rows: 6 }));
    let data;
    try {
      data = await source.load();
    } catch (error) {
      if (error?.name === "AbortError") return undefined;
      root.replaceChildren(ui.statusPage({ icon: "offline", title: L("tree.error.title"), text: L("tree.error.text"), action: { label: L("a.retry"), onClick: () => ctx.router.go(ctx.router.current ? `#/tree${source.kind === "fixture" ? `?fixture=${fixtureCount}` : ""}` : "#/") } }));
      return undefined;
    }
    const { model, providers, kinds, states } = data;
    const rolesLibrary = data.rolesLibrary || [];
    const roleLabel = (id) => rolesLibrary.find((r) => r.id === id)?.label || id;
    const workerState = { list: data.workers || [], fetchedAt: Date.now() / 1000 };
    const budgetState = { value: data.budgets || null };
    if (!model.roots.length) {
      root.replaceChildren(ui.statusPage({ icon: "folder", title: L("tree.empty.title"), text: L("tree.empty.text") }));
      return undefined;
    }
    const providerById = new Map(providers.map((p) => [p.id, p]));
    const providerLabel = (id) => providerById.get(id)?.label || id;

    // ---- state -----------------------------------------------------------------------------
    const S = {
      collapsed: readCollapsed(model),
      focus: null,
      selected: model.roots[0],
      query: "",
      matches: [],
      matchAt: -1,
      view: matchMedia("(max-width: 720px)").matches ? "plan" : "diagram",
      lay: null,
      modeFilter: "",
      roleFilter: "",
      overlay: false,
    };
    const dispatcherId = data.dispatcher && model.byId.has(data.dispatcher) ? data.dispatcher : null;
    const money = (value) => (value === null || value === undefined ? "–" : ctx.i18n.number(value, { style: "currency", currency: "EUR" }));
    const narrow = matchMedia("(max-width: 720px)");
    const relayout = () => {
      const options = { collapsed: S.collapsed, focus: S.focus, workers: groupByCreator(workerState.list) };
      // A first pass says which cards are shown; they are measured, then laid out at their real size.
      S.lay = layout(model, options);
      const cards = S.lay.order.map((id) => nodeElement(nodeInfo(id), L, {}, money));
      const deepest = narrow.matches ? Math.max(0, ...[...S.lay.nodes.values()].map((node) => node.depth)) : null;
      S.lay = layout(model, { ...options, size: cardSize(cards, deepest) });
      return S.lay;
    };
    relayout();

    function nodeInfo(id) {
      if (isWorkerId(id)) return workerNodeInfo(id);
      const folder = model.byId.get(id);
      const siblings = folder.parent ? model.byId.get(folder.parent).children : S.lay.roots;
      const binding = resolveBinding(model, id);
      const rich = folder.botState ? botStateText(folder, L, ctx.i18n.lang, Date.now() / 1000) : null;
      const child = childStateText(folder, L);
      const ownState = rich ? rich.state : (states.get(id) || "idle");
      // A card shows the strongest state of its subtree: error, then waiting, then working.
      const state = ownState === "idle" && child ? child.state : ownState;
      const collapsed = S.collapsed.has(id);
      let detail = rich ? rich.detail : "";
      if (rich?.state === "idle" && !Number.isFinite(folder.lastActivityAt)) detail = "";
      if (child) detail = [detail, child.label].filter(Boolean).join(" · ");
      const stateLabel = [rich ? rich.label : L(STATE_KEYS[state]), detail].filter(Boolean).join(" · ");
      let engineLabel = L("tree.engine.none");
      let engineTip = L("tree.engine.none.tip");
      if (binding) {
        engineLabel = providerLabel(binding.provider) + (binding.model ? ` · ${modelName(binding.model)}` : "");
        engineTip = binding.explicit ? L("tree.engine.here", { name: engineLabel }) : L("tree.engine.from", { name: model.byId.get(binding.from).label });
      }
      const mode = resolveMode(model, id);
      const modeLabel = L(`tree.mode.${mode.mode}`);
      const roles = resolveRoles(model, id);
      const roleNames = roles ? roles.roles.map(roleLabel) : [];
      const todo = folder.ticketsTotal;
      const laws = folder.laws;
      return {
        id,
        domId: id.replace(/[^\w-]/g, "_"),
        label: folder.label,
        level: (S.lay.nodes.get(id)?.depth ?? folder.depth) + 1,
        posinset: siblings.indexOf(id) + 1,
        setsize: siblings.length,
        hasKids: folder.children.length > 0,
        collapsed,
        descendants: descendants(model, id).length,
        state,
        stateLabel,
        engine: binding,
        engineLabel,
        engineTip,
        mode,
        modeLabel,
        modeTip: L(mode.explicit ? "tree.mode.tip.here" : "tree.mode.tip.default", { mode: modeLabel }),
        modeHit: Boolean(S.modeFilter) && mode.mode === S.modeFilter,
        roles,
        rolesLabel: roles ? roleNames[0] + (roleNames.length > 1 ? ` ${L("tree.roles.more", { n: roleNames.length - 1 })}` : "") : "",
        rolesTip: roles ? (roles.explicit ? L("tree.roles.tip.here", { roles: roleNames.join(", ") }) : L("tree.roles.tip.from", { name: model.byId.get(roles.from).label, roles: roleNames.join(", ") })) : "",
        roleHit: Boolean(S.roleFilter) && Boolean(roles) && roles.roles.includes(S.roleFilter),
        todo,
        laws,
        cost: data.costs.get(id) === null || data.costs.get(id) === undefined ? null : money(data.costs.get(id)),
        dispatcher: id === dispatcherId,
        budget: poolInfo(budgetState.value?.pools?.[id]),
        overlay: S.overlay,
        workerCount: (groupByCreator(workerState.list).get(id) || []).length,
        selected: id === S.selected,
        hit: S.matches.includes(id),
        href: ctx.router.href({ view: "folder", folder: id, tab: "chat" }),
        summary: `${folder.label}. ${stateLabel}. ${modeLabel}. ${roleNames.length ? `${roleNames.join(", ")}. ` : ""}${engineLabel}. ${L("tree.node.counts", { todo: todo ?? 0, laws: laws ?? 0 })}`,
      };
    }

    function workerNodeInfo(id) {
      const worker = workerState.list.find((w) => WORKER_PREFIX + w.id === id);
      const info = workerInfo(worker, Date.now() / 1000, workerState.fetchedAt);
      const siblings = (groupByCreator(workerState.list).get(worker.creator) || []);
      return {
        ...info,
        domId: id.replace(/[^\w-]/g, "_"),
        level: (S.lay.nodes.get(id)?.depth ?? 1) + 1,
        posinset: siblings.findIndex((w) => w.id === worker.id) + 1 + model.byId.get(worker.creator).children.length,
        setsize: siblings.length + model.byId.get(worker.creator).children.length,
        selected: id === S.selected,
        href: ctx.router.href({ view: "folder", folder: worker.creator, tab: "chat", query: { worker: worker.id } }),
      };
    }

    // ---- views ---------------------------------------------------------------------------------
    const handlers = {
      open: (id) => (isWorkerId(id) ? workerOpen(id) : ctx.router.go({ view: "folder", folder: id, tab: "chat" })),
      menu: (id, anchor) => openNodeMenu(id, anchor),
      toggle: (id) => toggle(id),
      select: (id, opts = {}) => select(id, opts),
      drop: (id, assistant) => startAssign(id, assistant),
      key: (event, id) => onKey(event, id),
      stopWorker: (workerId) => stopWorker(workerId),
    };
    const diagram = createDiagram({
      L,
      getLayout: () => S.lay,
      info: nodeInfo,
      money,
      edgeKind: (id) => (isWorkerId(id) ? "worker" : model.byId.get(id).own ? "own" : resolveBinding(model, model.byId.get(id).parent) ? "inherit" : "none"),
      isOverride: (id) => Boolean(model.byId.get(id)?.own),
      on: handlers,
    });
    const outline = createOutline({ L, getLayout: () => S.lay, info: nodeInfo, on: handlers, money });

    function workerOpen(id) {
      const worker = workerState.list.find((w) => WORKER_PREFIX + w.id === id);
      if (worker) ctx.router.go({ view: "folder", folder: worker.creator, tab: "chat", query: { worker: worker.id } });
    }
    function select(id, { focus = false } = {}) {
      if (!model.byId.has(id) && !isWorkerId(id)) return;
      S.selected = id;
      diagram.setSelected(id);
      outline.setSelected(id);
      if (focus) focusSelected();
    }
    function focusSelected() {
      if (S.view === "plan") outline.focusNode(S.selected);
      else diagram.focusNode(S.selected);
    }
    function redrawAll({ keepView = true } = {}) {
      relayout();
      diagram.setLayout(S.lay);
      if (S.view === "plan") outline.refresh();
      if (!keepView) diagram.fit(READABLE_ZOOM);
    }
    // What a card holds decides its size, so new content means a new layout.
    function refreshNodes() {
      redrawAll();
    }
    function toggle(id, { fromKey = false } = {}) {
      if (S.collapsed.has(id)) S.collapsed.delete(id);
      else S.collapsed.add(id);
      saveCollapsed(S.collapsed);
      redrawAll();
      select(id, { focus: false });
      if (fromKey) {
        focusSelected();
        return;
      }
      (S.view === "plan" ? root.querySelector(`.prow[data-id="${CSS.escape(id)}"] .pfold`) : diagram.nodeEl(id)?.querySelector(".tog"))?.focus({ preventScroll: true });
    }
    function reveal(id) {
      let changed = false;
      for (const parent of ancestors(model, id)) if (S.collapsed.delete(parent)) changed = true;
      if (S.focus && S.focus !== id && !descendants(model, S.focus).includes(id)) {
        S.focus = null;
        changed = true;
      }
      if (changed) {
        saveCollapsed(S.collapsed);
        redrawAll();
      }
    }

    // ---- assignment -------------------------------------------------------------------------------
    async function applyBinding(id, own) {
      const folder = model.byId.get(id);
      const previous = { own: folder.own, mode: folder.mode, roles: folder.roles };
      await source.bind(id, own);
      setOwn(model, id, own);
      setMode(model, id, own.mode);
      setRoles(model, id, own.roles);
      refreshNodes();
      const name = folder.label;
      ctx.toast({ message: L("tree.done.assign", { name: shorten(name), assistant: providerLabel(own.provider) }), undo: async () => {
        try {
          if (previous.own) await source.bind(id, { ...previous.own, mode: previous.mode, roles: previous.roles });
          else await source.clear(id);
          setOwn(model, id, previous.own);
          setMode(model, id, previous.mode);
          setRoles(model, id, previous.roles);
          refreshNodes();
          ctx.toast({ message: L("tree.done.undo") });
        } catch (error) {
          ctx.toast({ message: error?.message || L("tree.error.apply") });
        }
      } });
    }
    async function revertBinding(id) {
      const previous = model.byId.get(id).own;
      if (!previous) return;
      try {
        await source.clear(id);
      } catch (error) {
        ctx.toast({ message: error?.message || L("tree.error.apply") });
        return;
      }
      setOwn(model, id, null);
      refreshNodes();
      ctx.toast({ message: L("tree.done.revert", { name: shorten(model.byId.get(id).label) }), undo: async () => {
        try {
          await source.bind(id, { ...previous, mode: model.byId.get(id).mode, roles: model.byId.get(id).roles });
          setOwn(model, id, previous);
          refreshNodes();
        } catch (error) {
          ctx.toast({ message: error?.message || L("tree.error.apply") });
        }
      } });
    }
    function startAssign(id, assistantId) {
      select(id);
      openAssign({ ctx, L, model, id, providers, kinds, assistantId, modeEditable: model.modeSupported || source.kind === "fixture", rolesLibrary, rolesEditable: model.rolesSupported || source.kind === "fixture", onApply: applyBinding });
    }
    function openNodeMenu(id, anchor) {
      if (isWorkerId(id)) {
        const worker = workerState.list.find((w) => WORKER_PREFIX + w.id === id);
        ui.openMenu(anchor, [
          { label: L("tree.worker.stop"), icon: "x", disabled: worker.state === "reported", onSelect: () => stopWorker(worker.id) },
          { label: L("tree.worker.transcript"), icon: "chat", onSelect: () => ctx.router.go({ view: "folder", folder: worker.creator, tab: "chat", query: { worker: worker.id } }) },
        ], { align: "end" });
        return;
      }
      const folder = model.byId.get(id);
      const hasPool = Boolean(budgetState.value?.pools?.[id]);
      const items = [
        { label: L("tree.menu.assign"), icon: "bot", kbd: "A", onSelect: () => startAssign(id) },
        folder.own ? { label: L("tree.menu.revert"), icon: "tree", onSelect: () => revertBinding(id) } : null,
        "-",
        S.focus === id ? { label: L("tree.menu.unfocus"), icon: "collapse", onSelect: () => setFocus(null) } : { label: L("tree.menu.focus"), icon: "expand", kbd: "F", onSelect: () => setFocus(id) },
        folder.children.length ? { label: L(S.collapsed.has(id) ? "tree.menu.expand" : "tree.menu.collapse"), icon: S.collapsed.has(id) ? "plus" : "minus", onSelect: () => toggle(id) } : null,
        workerState.list.some((w) => w.creator === id) ? { label: L("tree.menu.workers", { n: workerState.list.filter((w) => w.creator === id).length }), icon: "bot", onSelect: () => openWorkers(id) } : null,
        hasPool && folder.children.length ? { label: L("tree.menu.budget"), icon: "sliders", onSelect: () => openBudget(id) } : null,
        { label: L("tree.menu.open"), icon: "chat", kbd: "↵", onSelect: () => handlers.open(id) },
      ].filter(Boolean);
      ui.openMenu(anchor, items, { align: "end", label: L("tree.node.menu", { name: folder.label }) });
    }
    function openWorkers(id) {
      openWorkersDialog({ ctx, L, money, folder: model.byId.get(id), getWorkers: () => workerState.list, stop: stopWorker });
    }
    async function stopWorker(workerId) {
      try {
        await source.stopWorker(workerId);
        await reloadWorkers();
        ctx.toast({ message: L("tree.worker.stopped") });
      } catch (error) {
        ctx.toast({ message: error?.message || L("tree.error.apply") });
      }
    }
    async function reloadWorkers() {
      workerState.list = await source.workers();
      workerState.fetchedAt = Date.now() / 1000;
      S.selected = isWorkerId(S.selected) && !workerState.list.some((w) => WORKER_PREFIX + w.id === S.selected && w.state !== "disposed") ? model.roots[0] : S.selected;
      redrawAll();
    }
    function openBudget(id) {
      openBudgetDialog({ ctx, L, money, model, id, getBudgets: () => budgetState.value, allocate: async (parent, shares) => {
        await source.allocate(parent, shares);
        budgetState.value = await source.budgets();
        refreshNodes();
      }, setPace: async (child, pace) => {
        await source.setPace(child, pace);
        budgetState.value = await source.budgets();
        refreshNodes();
      } });
    }
    function setFocus(id) {
      S.focus = id;
      if (id) S.collapsed.delete(id);
      redrawAll();
      if (id) select(id);
      else if (!S.lay.nodes.has(S.selected)) select(model.roots[0]);
      diagram.fit(READABLE_ZOOM);
      renderFocusChip();
    }

    // ---- keyboard -------------------------------------------------------------------------------
    function onKey(event, id) {
      if (event.altKey || event.ctrlKey || event.metaKey) return;
      const order = S.lay.order;
      const at = id ? order.indexOf(id) : -1;
      const go = (target) => {
        if (!target) return;
        event.preventDefault();
        select(target, { focus: true });
      };
      if (isWorkerId(id) && ["a", "A", "f", "F", "ArrowRight"].includes(event.key)) return;
      if (isWorkerId(id) && event.key === "Delete") {
        event.preventDefault();
        stopWorker(id.slice(WORKER_PREFIX.length));
        return;
      }
      switch (event.key) {
        case "ArrowDown": return go(order[at + 1]);
        case "ArrowUp": return go(order[at - 1]);
        case "Home": return go(order[0]);
        case "End": return go(order[order.length - 1]);
        case "ArrowRight": {
          if (!id) return;
          const folder = model.byId.get(id);
          if (folder.children.length && S.collapsed.has(id)) {
            event.preventDefault();
            toggle(id, { fromKey: true });
            return;
          }
          return go(folder.children.length ? folder.children[0] : null);
        }
        case "ArrowLeft": {
          if (!id) return;
          if (isWorkerId(id)) return go(workerState.list.find((w) => WORKER_PREFIX + w.id === id)?.creator);
          const folder = model.byId.get(id);
          if (folder.children.length && !S.collapsed.has(id)) {
            event.preventDefault();
            toggle(id, { fromKey: true });
            return;
          }
          return go(folder.parent && S.lay.nodes.has(folder.parent) ? folder.parent : null);
        }
        case "Enter":
          if (id) {
            event.preventDefault();
            handlers.open(id);
          }
          return;
        case "a": case "A":
          if (id) {
            event.preventDefault();
            startAssign(id);
          }
          return;
        case "f": case "F":
          if (id) {
            event.preventDefault();
            setFocus(S.focus === id ? null : id);
          }
          return;
        case "ContextMenu":
          if (id) {
            event.preventDefault();
            openNodeMenu(id, (S.view === "plan" ? root.querySelector(`.prow[data-id="${CSS.escape(id)}"]`) : diagram.nodeEl(id)));
          }
          return;
        case "F10":
          if (event.shiftKey && id) {
            event.preventDefault();
            openNodeMenu(id, (S.view === "plan" ? root.querySelector(`.prow[data-id="${CSS.escape(id)}"]`) : diagram.nodeEl(id)));
          }
          return;
        case "+": case "=":
          if (S.view === "diagram") { event.preventDefault(); diagram.zoomBy(1.25); }
          return;
        case "-":
          if (S.view === "diagram") { event.preventDefault(); diagram.zoomBy(0.8); }
          return;
        case "0":
          if (S.view === "diagram") { event.preventDefault(); diagram.fit(); }
          return;
        default:
      }
    }

    // ---- toolbar: search, view, palette -------------------------------------------------------------
    const found = h("span", { class: "caption tv-found", role: "status" });
    const searchInput = ui.input("search", { class: "entry", autocomplete: "off", placeholder: L("tree.search"), "aria-label": L("tree.search") });
    const searchBox = h("div", { class: "search-entry tv-search" }, ui.icon("search"), searchInput);
    const focusSlot = h("span", { class: "tv-focus" });
    function renderFocusChip() {
      focusSlot.replaceChildren();
      if (!S.focus) return;
      focusSlot.append(ui.chip({ label: L("tree.focus", { name: model.byId.get(S.focus).label }), icon: "tree" }), ui.button({ label: L("tree.unfocus"), variant: "flat", size: "sm", onClick: () => setFocus(null) }));
    }
    function runSearch(step = 0) {
      if (!searchInput.value.trim()) {
        S.query = "";
        S.matches = [];
        S.matchAt = -1;
        found.textContent = "";
        refreshNodes();
        return;
      }
      if (searchInput.value !== S.query || !S.matches.length) {
        S.query = searchInput.value;
        S.matches = search(model, S.query);
        S.matchAt = S.matches.length ? 0 : -1;
      } else if (S.matches.length) {
        S.matchAt = (S.matchAt + step + S.matches.length) % S.matches.length;
      }
      found.textContent = S.matches.length ? L("tree.found", { n: S.matches.length }) : L("tree.found.none");
      const target = S.matches[S.matchAt];
      if (target) reveal(target);
      refreshNodes();
      if (target) {
        select(target);
        if (S.view === "diagram") diagram.centerOn(target, 1);
        else outline.el.querySelector(`[data-id="${CSS.escape(target)}"]`)?.scrollIntoView({ block: "center" });
      }
    }
    searchInput.addEventListener("input", () => runSearch(0));
    searchInput.addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        if (searchInput.value !== S.query) runSearch(0);
        else runSearch(event.shiftKey ? -1 : 1);
      } else if (event.key === "ArrowDown" && S.matches.length) {
        event.preventDefault();
        focusSelected();
      } else if (event.key === "Escape" && searchInput.value) {
        searchInput.value = "";
        runSearch(0);
      }
    });

    const modeSelect = ui.select([{ value: "", label: L("tree.mode.filter.all") }, ...MODES.map((value) => ({ value, label: L(`tree.mode.${value}`) }))], { value: "", "aria-label": L("tree.mode.filter") });
    const modeBox = h("label", { class: "tv-mode-filter" }, h("span", { class: "caption" }, L("tree.mode.filter")), modeSelect);
    modeSelect.addEventListener("change", () => {
      S.modeFilter = modeSelect.value;
      const n = S.modeFilter ? [...model.byId.keys()].filter((id) => resolveMode(model, id).mode === S.modeFilter).length : 0;
      found.textContent = S.modeFilter ? L("tree.mode.found", { n, mode: L(`tree.mode.${S.modeFilter}`) }) : "";
      refreshNodes();
    });
    const roleSelect = ui.select([{ value: "", label: L("tree.roles.filter.all") }, ...rolesLibrary.map((r) => ({ value: r.id, label: r.label }))], { value: "", "aria-label": L("tree.roles.filter") });
    const roleBox = h("label", { class: "tv-mode-filter" }, h("span", { class: "caption" }, L("tree.roles.filter")), roleSelect);
    roleBox.hidden = !rolesLibrary.length;
    roleSelect.addEventListener("change", () => {
      S.roleFilter = roleSelect.value;
      const n = S.roleFilter ? [...model.byId.keys()].filter((id) => resolveRoles(model, id)?.roles.includes(S.roleFilter)).length : 0;
      found.textContent = S.roleFilter ? L("tree.roles.found", { n, role: roleLabel(S.roleFilter) }) : "";
      refreshNodes();
    });
    const overlaySwitch = ui.toggleSwitch({ label: L("tree.budget.overlay"), checked: false, onChange: (on) => {
      S.overlay = on;
      refreshNodes();
    } });
    const overlayBox = h("label", { class: "tv-overlay" }, h("span", { class: "caption" }, L("tree.budget.overlay")), overlaySwitch);
    overlayBox.hidden = !budgetState.value;
    const rootPool = h("span", { class: "caption tv-rootpool" });
    if (budgetState.value?.root) {
      const info = poolInfo(budgetState.value.root);
      rootPool.textContent = L("tree.budget.root", { day: `${money(info.day.spent ?? 0)} / ${money(info.day.allocated ?? 0)}`, week: `${money(info.week.spent ?? 0)} / ${money(info.week.allocated ?? 0)}` });
    }
    const viewSwitch = ui.segmented({
      label: L("tree.view"),
      value: S.view,
      options: [{ value: "diagram", label: L("tree.view.diagram") }, { value: "plan", label: L("tree.view.plan") }],
      onChange: (value) => showView(value),
    });

    // On a phone the filters and the assistants stay folded, so the tree keeps the screen.
    root.classList.remove("tv-open");
    const optionsButton = ui.button({ label: L("tree.options"), icon: "sliders", ariaExpanded: false, onClick: () => {
      optionsButton.setAttribute("aria-expanded", String(root.classList.toggle("tv-open")));
    } });
    optionsButton.classList.add("tv-optbtn");

    const palette = h("div", { class: "tv-pal", role: "group", "aria-label": L("tree.palette") });
    const paletteHead = h("span", { class: "caption" }, L("tree.palette.title"));
    palette.append(paletteHead);
    if (!providers.length) palette.append(h("span", { class: "caption" }, L(data.providersFailed ? "tree.palette.failed" : "tree.palette.none")));
    for (const provider of providers) {
      const pill = h("button", { type: "button", class: "pal", draggable: "true", "data-as": provider.id, "aria-label": L("tree.palette.pick", { name: provider.label }), "data-tip": `${provider.label}${provider.default_model ? ` · ${modelName(provider.default_model)}` : ""}`, onclick: () => {
        openPickBranch({ ctx, L, model, order: layout(model, { collapsed: new Set() }).order, provider, onPick: (id) => startAssign(id, provider.id) });
      } }, ui.icon("bot"), h("span", null, provider.label));
      pill.addEventListener("dragstart", (event) => {
        event.dataTransfer.setData(ASSISTANT_TYPE, provider.id);
        event.dataTransfer.setData("text/plain", provider.label);
        event.dataTransfer.effectAllowed = "copy";
      });
      palette.append(pill);
    }
    palette.append(h("a", { class: "btn flat sm", href: "#/settings/harnesses" }, h("span", null, L("tree.palette.manage"))), h("a", { class: "btn flat sm", href: "#/settings/import" }, h("span", null, L("tree.palette.import"))));

    const body = h("div", { class: "tv-wrap" }, diagram.el, outline.el);
    const legend = diagram.legend;
    const notice = source.kind === "fixture" ? ui.banner({ kind: "info", text: L("tree.fixture", { n: model.byId.size }), inline: true }) : null;
    root.replaceChildren(
      ...(notice ? [notice] : []),
      h("div", { class: "tv-bar" }, searchBox, modeBox, roleBox, overlayBox, focusSlot, h("span", { class: "sp" }), h("span", { class: "caption tv-count" }, L("tree.count", { n: model.byId.size })), viewSwitch.el, optionsButton),
      h("div", { class: "tv-line" }, found, rootPool),
      palette,
      body,
      legend,
    );
    function showView(view) {
      S.view = view;
      viewSwitch.set(view);
      const plan = view === "plan";
      diagram.el.hidden = plan;
      outline.el.hidden = !plan;
      legend.hidden = plan;
      if (plan) {
        outline.refresh();
        outline.setSelected(S.selected);
      } else {
        diagram.refresh();
        diagram.setSelected(S.selected);
        if (!showView.fitted) {
          diagram.fit(READABLE_ZOOM);
          showView.fitted = true;
        }
      }
    }
    showView(S.view);
    if (S.view === "diagram") requestAnimationFrame(() => diagram.fit(READABLE_ZOOM));

    // The states of the bots change while the page is open.
    let timer = 0;
    let workerTimer = 0;
    if (data.workers && data.workers.length >= 0 && (source.kind === "fixture" || data.autonomyLive)) {
      workerTimer = setInterval(async () => {
        if (document.hidden) return;
        try {
          await reloadWorkers();
          if (source.kind === "live") {
            budgetState.value = (await loadBudgets(ctx.api, ctx.signal)) || budgetState.value;
            refreshNodes();
          }
        } catch {
          /* the next tick tries again */
        }
      }, 10000);
    }
    const onBots = (event) => {
      const list = event?.detail?.nodes;
      if (!Array.isArray(list)) return;
      const walk = (nodes) => {
        for (const node of nodes) {
          const entry = model.byId.get(node.id);
          if (entry) {
            entry.botState = node.botState || null;
            entry.stateSince = node.stateSince ?? null;
            entry.taskTitle = node.taskTitle || "";
            entry.waitingFor = node.waitingFor || "";
            entry.waitingDetail = node.waitingDetail || "";
            entry.lastActivityAt = node.lastActivityAt ?? null;
            entry.childActive = Boolean(node.childActive);
            entry.childState = ["working", "waiting", "error"].includes(node.childState) ? node.childState : null;
          }
          walk(node.children || []);
        }
      };
      walk(list);
      refreshNodes();
    };
    const target = root.ownerDocument?.defaultView || globalThis;
    target.addEventListener("scribe:tree-bots", onBots);
    const clockTimer = setInterval(() => {
      if (document.hidden) return;
      if ([...model.byId.values()].some((entry) => entry.botState === "working")) refreshNodes();
    }, 1000);
    if (source.kind === "live" && data.autonomyLive) {
      timer = setInterval(async () => {
        if (document.hidden) return;
        try {
          const next = await loadStates(ctx.api, ctx.signal);
          states.clear();
          for (const [key, value] of next.states) states.set(key, value);
          refreshNodes();
        } catch {
          /* the next tick tries again */
        }
      }, 15000);
    }
    // Crossing the phone width (a rotation, a resized window) changes the shape of the diagram.
    const reshape = () => redrawAll({ keepView: false });
    narrow.addEventListener("change", reshape);
    return () => {
      narrow.removeEventListener("change", reshape);
      target.removeEventListener("scribe:tree-bots", onBots);
      clearInterval(timer);
      clearInterval(workerTimer);
      clearInterval(clockTimer);
      diagram.destroy();
    };
  },
};
