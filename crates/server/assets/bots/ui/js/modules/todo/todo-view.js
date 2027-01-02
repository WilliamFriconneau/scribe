// SPDX-License-Identifier: AGPL-3.0-only
// The Todo tab. Two sources chosen per folder in Config: native Scribe cards (tickets service,
// /api/bots/v1/spaces/{space}/tickets) and git tickets read through a proxy (contract:
// docs/ui/todo-proxy.md). Same views and card design for both: board and list, side sheet for a card.
import { strings } from "./strings.js";
import { proxyFixture } from "./fixtures.js";
import { plainSummary } from "../../core/text.js";
import { todoTree, stepTag, PLAN_PRIORITY } from "../status/model.js";
import planStrings from "../plan/strings.js";
import { NATIVE_STATES, nativeCard, parseProxy, columnsOf, filterCards, openCount, holderName, refusalOf, needsExtra, neighbour, isDate, addDays, dayOf, mondayOf, todayIso, periodOf, planSpan } from "./model.js";

const enc = encodeURIComponent;
const PREF = "scribe.todo.prefs";

function readPrefs() {
  try {
    return JSON.parse(localStorage.getItem(PREF) || "{}") || {};
  } catch {
    return {};
  }
}
function savePrefs(prefs) {
  try {
    localStorage.setItem(PREF, JSON.stringify(prefs));
  } catch {
    // Storage can be blocked: the choice then lasts until the next load.
  }
}

export function mountTodo(container, ctx) {
  ctx.i18n.add(strings);
  ctx.i18n.add(planStrings);
  ctx.useStyle(new URL("../status/status.css", import.meta.url));
  ctx.useStyle(new URL("../plan/plan.css", import.meta.url));
  ctx.useStyle(new URL("./todo.css", import.meta.url));
  const { h, icon, button, iconButton, banner, statusPage, skeleton, toast, openDialog, openMenu, field, input, textarea } = ctx.ui;
  const tr = (key, params) => ctx.t(key, params);
  const space = ctx.folder.id;
  // Tickets carry the identifier of their folder; a card shows the folder's name.
  const folderNames = new Map();
  (function walk(node) {
    if (!node) return;
    folderNames.set(node.id, node.label);
    for (const child of node.children || []) walk(child);
  })(ctx.folder.node);
  const folderName = (id) => folderNames.get(id) || id;
  const base = `spaces/${enc(space)}`;
  const fixtureName = ctx.route?.query?.fixture || null;
  const prefs = readPrefs();
  const folderPrefs = prefs.folders && typeof prefs.folders === "object" ? prefs.folders[space] || {} : {};
  const savedView = ["board", "list", "hierarchy", "plan"].includes(folderPrefs.view) ? folderPrefs.view : ["board", "list"].includes(prefs.view) ? prefs.view : "board";
  const routeView = ctx.route?.query?.view;
  const root = h("div", { class: "module-root todo-root" });
  container.append(root);
  const live = h("div", { class: "sr-only", "aria-live": "assertive", role: "status" });

  const st = {
    phase: "loading", // loading | choose | none | connect | error | ready
    source: null,
    cards: [],
    proxy: null,
    view: ["board", "list", "hierarchy", "plan"].includes(routeView) ? routeView : savedView,
    by: ["milestone", "priority", "state"].includes(prefs.by) ? prefs.by : "milestone",
    dense: prefs.dense === true,
    includeDone: false,
    text: "",
    kind: "all",
    sheet: null,
    grab: null,
    drag: null,
    error: null,
    planOffset: 0,
  };
  let disposed = false;
  let focusAfter = null;
  const hier = { openFor: new Set(), drafts: new Map(), errors: new Map(), busy: new Set(), refocus: null };
  const pref = () => {
    const all = readPrefs();
    const folders = all.folders && typeof all.folders === "object" ? { ...all.folders } : {};
    folders[space] = { ...(folders[space] || {}), view: st.view };
    savePrefs({ ...all, by: st.by, dense: st.dense, folders });
  };
  const isGit = () => st.source === "git";
  const writable = () => !isGit() || st.proxy?.writable === true;
  const columnMode = () => (isGit() ? st.by : "native");

  // ---- loading --------------------------------------------------------------------------------
  async function get(path) {
    return ctx.api.get(path, { signal: ctx.signal });
  }

  async function load({ silent = false } = {}) {
    if (!silent) {
      st.phase = "loading";
      render();
    }
    try {
      if (fixtureName) {
        st.source = "git";
        const payload = proxyFixture(fixtureName);
        if (!payload) {
          st.phase = "connect";
        } else {
          st.proxy = parseProxy(payload);
          st.cards = st.proxy.tickets;
          st.phase = "ready";
        }
      } else {
        if (!st.source || !silent) st.source = await chosenSource();
        if (st.source === null) st.phase = "choose";
        else if (st.source === "none") st.phase = "none";
        else if (st.source === "native") await loadNative();
        else await loadGit();
      }
    } catch (error) {
      if (error?.name === "AbortError" || disposed) return;
      st.error = error;
      st.phase = "error";
    }
    if (disposed) return;
    // The badge is the folder's own count (subtree included): a screen that shows no list must not erase it.
    if (st.phase === "ready") ctx.setBadge(openCount(st.cards));
    else if (st.phase === "none") ctx.setBadge(0);
    render();
    openFromRoute();
  }

  /** `native`, `git` or `none`. A folder that never chose a source, or a server without the setting route, means native: the cards of the folder and of its subtree are what the badge counts. */
  async function chosenSource() {
    try {
      const answer = await get(`${base}/todo-source`);
      st.repoHint = answer.repo || null;
      return answer.source ?? "native";
    } catch (error) {
      if (error?.status === 404) return "native";
      throw error;
    }
  }

  async function loadNative() {
    const answer = await get(`${base}/tickets?include_done=1`);
    st.cards = (answer.tickets || []).map(nativeCard);
    st.phase = "ready";
  }

  async function loadGit() {
    try {
      const answer = await get(`${base}/todo-proxy`);
      st.proxy = parseProxy(answer);
      st.cards = st.proxy.tickets;
      st.phase = st.proxy.connection.state === "missing" && !st.cards.length ? "connect" : "ready";
    } catch (error) {
      if (error?.status === 404 || error?.status === 501) st.phase = "connect";
      else {
        st.proxy = { repo: st.repoHint || "", repoUrl: null, writable: false, connection: { state: "failing", lastReadAt: null }, milestones: [], tickets: [] };
        st.cards = [];
        st.phase = "ready";
      }
    }
  }

  // ---- render ---------------------------------------------------------------------------------
  function render() {
    closeMenusOnly();
    const old = root.querySelector(".todo-scroll");
    const stacks = (scroller) => [...scroller.querySelectorAll(".todo-col > .todo-stack")].map((stack) => [stack.parentElement.dataset.col, stack]);
    const scroll = old ? { left: old.scrollLeft, top: old.scrollTop, columns: new Map(stacks(old).map(([col, stack]) => [col, stack.scrollTop])) } : null;
    const kids = [];
    if (st.phase === "loading") kids.push(skeleton({ rows: 6, label: tr("todo.loading") }));
    else if (st.phase === "error") kids.push(statusPage({ icon: "warn", title: tr("todo.err.load"), text: st.error?.message, action: { label: tr("todo.retry"), onClick: () => load() } }));
    else if (st.phase === "choose") kids.push(chooseState());
    else if (st.phase === "none") kids.push(statusPage({ icon: "todo", title: tr("todo.none.title"), text: tr("todo.none.text"), action: { label: tr("todo.none.action"), onClick: () => setSource("native") } }));
    else if (st.phase === "connect") kids.push(statusPage({ icon: "branch", title: tr("todo.connect.title"), text: tr("todo.connect.text"), action: { label: tr("todo.connect.action"), href: ctx.router.href({ view: "folder", folder: space, tab: "config" }) } }));
    else kids.push(...readyView());
    kids.push(live);
    root.replaceChildren(...kids);
    if (st.sheet) root.append(sheetEl());
    const fresh = root.querySelector(".todo-scroll");
    if (fresh && scroll) {
      fresh.scrollLeft = scroll.left;
      fresh.scrollTop = scroll.top;
      for (const [col, stack] of stacks(fresh)) stack.scrollTop = scroll.columns.get(col) || 0;
    }
    if (focusAfter) {
      root.querySelector(focusAfter)?.focus();
      focusAfter = null;
    }
    if (hier.refocus) {
      root.querySelector(`input[data-key="${CSS.escape(hier.refocus)}"]`)?.focus({ preventScroll: true });
      hier.refocus = null;
    }
  }

  const closeMenusOnly = () => ctx.ui.closeMenu?.();
  const announce = (text) => {
    live.textContent = "";
    setTimeout(() => {
      live.textContent = text;
    }, 30);
  };

  function chooseState() {
    const link = ctx.router.href({ view: "folder", folder: space, tab: "config" });
    const actions = h("div", { class: "todo-choose" }, button({ label: tr("todo.choose.native"), variant: "suggested", onClick: () => setSource("native") }), st.repoHint ? button({ label: tr("todo.choose.git"), onClick: () => setSource("git") }) : button({ label: tr("todo.choose.link"), href: link }));
    return h("div", { class: "todo-statuswrap" }, statusPage({ icon: "todo", title: tr("todo.choose.title"), text: tr("todo.choose.text") }), actions);
  }

  async function setSource(value) {
    try {
      await ctx.api.post(`${base}/todo-source`, { source: value });
      st.source = null;
      await load();
    } catch (error) {
      toast({ message: tr(refusalOf(error).key, refusalOf(error).params) });
    }
  }

  function readyView() {
    const kids = [];
    if (fixtureName) kids.push(banner({ kind: "info", text: tr("todo.fixture") }));
    if (isGit() && st.proxy) {
      const conn = st.proxy.connection;
      if (conn.state !== "ok") {
        const when = conn.lastReadAt ? ctx.i18n.date(conn.lastReadAt * 1000) : null;
        const text = `${tr("todo.broken.title")} ${when ? tr("todo.broken.text", { repo: st.proxy.repo, when }) : tr("todo.broken.text.none", { repo: st.proxy.repo })}`;
        kids.push(banner({ kind: "danger", text, action: { label: tr("todo.broken.action"), onClick: () => ctx.router.go("#/connections") } }));
      } else if (!st.proxy.writable) kids.push(banner({ kind: "info", text: tr("todo.readonly"), action: { label: tr("todo.readonly.change"), onClick: () => ctx.router.go({ view: "folder", folder: space, tab: "config" }) } }));
    }
    kids.push(toolbar());
    if (isGit() && st.view !== "hierarchy" && st.view !== "plan") kids.push(columnSwitch());
    const allStates = st.view === "hierarchy" || st.view === "plan";
    const visible = filterCards(st.cards, { text: st.text, kind: st.kind, includeDone: allStates ? true : st.includeDone });
    if (st.view === "hierarchy") {
      kids.push(hierarchyView(visible));
      return kids;
    }
    if (st.view === "plan") {
      kids.push(planView(visible));
      return kids;
    }
    const scroll = h("div", { class: "todo-scroll", tabindex: "0", role: "group", "aria-label": tr("todo.board") });
    if (!visible.length) scroll.append(emptyState());
    else scroll.append(st.view === "board" ? board(visible) : list(visible));
    if (visible.length && st.view === "board") kids.push(columnPager(scroll));
    kids.push(scroll);
    return kids;
  }

  // Whole columns only show on a wide screen, so nothing else tells that there are more.
  function columnPager(scroll) {
    const where = h("span", { class: "caption num" });
    const columns = () => [...scroll.querySelectorAll(".todo-col")];
    let first = 0;
    let count = 1;
    const go = (to) => {
      const all = columns();
      const target = all[Math.max(0, Math.min(all.length - 1, to))];
      if (target) scroll.scrollTo({ left: target.offsetLeft - all[0].offsetLeft, behavior: "smooth" });
    };
    const previous = iconButton({ icon: "chevL", label: tr("todo.pager.previous"), size: "sm", onClick: () => go(first - count) });
    const next = iconButton({ icon: "chevR", label: tr("todo.pager.next"), size: "sm", onClick: () => go(first + count) });
    const bar = h("div", { class: "todo-pager" }, where, previous, next);
    bar.hidden = true;
    const update = () => {
      const view = scroll.getBoundingClientRect();
      const all = columns();
      const shown = all.flatMap((el, at) => {
        const box = el.getBoundingClientRect();
        return box.left >= view.left - 1 && box.right <= view.right + 1 ? [at] : [];
      });
      bar.hidden = !shown.length || shown.length === all.length;
      if (bar.hidden) return;
      first = shown[0];
      count = shown.length;
      const params = { from: first + 1, to: first + count, n: all.length };
      where.textContent = tr(count === 1 ? "todo.pager.single" : "todo.pager.range", params);
      previous.disabled = first === 0;
      next.disabled = params.to === all.length;
    };
    scroll.addEventListener("scroll", update, { passive: true });
    new ResizeObserver(update).observe(scroll);
    return bar;
  }

  function emptyState() {
    const filtered = st.text || st.kind !== "all";
    if (filtered) return statusPage({ icon: "filter", title: tr("todo.empty.filtered"), compact: true });
    if (isGit()) {
      return statusPage({ icon: "branch", title: tr("todo.empty.git.title"), text: tr("todo.empty.git.text", { repo: st.proxy?.repo || "" }), action: st.proxy?.repoUrl ? { label: tr("todo.empty.git.open"), href: st.proxy.repoUrl, variant: "default" } : undefined, compact: true });
    }
    // The toolbar already holds the button that adds a task.
    return statusPage({ icon: "todo", title: tr("todo.empty.title"), text: tr("todo.empty.text"), compact: true });
  }

  function toolbar() {
    const sourceChip = isGit()
      ? h(st.proxy?.repoUrl ? "a" : "span", { class: "chip outline todo-source", href: st.proxy?.repoUrl || undefined, target: st.proxy?.repoUrl ? "_blank" : undefined, rel: st.proxy?.repoUrl ? "noopener noreferrer" : undefined, "data-tip": tr("todo.source.tip"), "aria-label": st.proxy?.repoUrl ? tr("todo.source.link", { repo: st.proxy.repo }) : undefined }, icon("branch"), h("span", null, st.proxy?.repo || tr("todo.source.git")))
      : h("span", { class: "chip outline todo-source" }, h("span", null, tr("todo.source.native")));
    const viewButton = (name, iconName, label) => {
      const el = iconButton({ icon: iconName, label, ariaPressed: st.view === name, onClick: () => {
        st.view = name;
        pref();
        focusAfter = `[data-view="${name}"]`;
        render();
      } });
      el.dataset.view = name;
      return el;
    };
    const filterButton = iconButton({ icon: "filter", label: tr("todo.filter"), ariaHasPopup: "menu", onClick: (event) => {
      const choose = (kind) => () => {
        st.kind = kind;
        render();
      };
      openMenu(event.currentTarget, [
        { label: tr("todo.filter.all"), checked: st.kind === "all", onSelect: choose("all") },
        { label: tr("todo.filter.claimed"), checked: st.kind === "claimed", onSelect: choose("claimed") },
        { label: tr("todo.filter.blocked"), checked: st.kind === "blocked", onSelect: choose("blocked") },
        "-",
        { label: tr("todo.filter.done"), icon: st.includeDone ? "check" : undefined, onSelect: () => { st.includeDone = !st.includeDone; render(); } },
        { label: tr("todo.filter.dense"), icon: st.dense ? "check" : undefined, onSelect: () => { st.dense = !st.dense; pref(); render(); } },
      ], { align: "end", label: tr("todo.filter") });
    } });
    if (st.kind !== "all" || st.includeDone) filterButton.classList.add("active");
    const create = button({ label: isGit() ? tr("todo.new.ticket") : tr("todo.new"), icon: "plus", variant: "suggested", disabled: !writable(), onClick: openNew });
    create.classList.add("todo-new");
    const search = input("search", { class: "entry todo-filter", placeholder: tr("todo.filter.text"), "aria-label": tr("todo.filter.text"), value: st.text });
    search.addEventListener("input", () => {
      st.text = search.value;
      focusAfter = ".todo-filter";
      const caret = search.selectionStart;
      render();
      const again = root.querySelector(".todo-filter");
      if (again) again.setSelectionRange?.(caret, caret);
    });
    return h("div", { class: "todo-toolbar" },
      h("div", { class: "todo-toolbar-row" }, sourceChip, h("span", { class: "todo-spacer" }), h("div", { class: "todo-views", role: "group", "aria-label": tr("todo.view") }, viewButton("board", "board", tr("todo.view.board")), viewButton("list", "list", tr("todo.view.list")), viewButton("hierarchy", "tree", tr("todo.view.hierarchy")), viewButton("plan", "calendar", tr("todo.view.plan"))), filterButton, create),
      search);
  }

  function columnSwitch() {
    const options = [["milestone", "todo.cols.milestone"], ["priority", "todo.cols.priority"], ["state", "todo.cols.state"]];
    const group = h("div", { class: "segmented", role: "radiogroup", "aria-label": tr("todo.cols") }, options.map(([value, key]) => {
      const el = h("button", { type: "button", role: "radio", "aria-checked": String(st.by === value), tabindex: st.by === value ? "0" : "-1", "data-value": value }, tr(key));
      el.addEventListener("click", () => {
        st.by = value;
        pref();
        focusAfter = `[data-value="${value}"]`;
        render();
      });
      return el;
    }));
    group.addEventListener("keydown", (event) => {
      const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
      if (!step) return;
      event.preventDefault();
      const at = options.findIndex(([value]) => value === st.by);
      st.by = options[(at + step + options.length) % options.length][0];
      pref();
      focusAfter = `[data-value="${st.by}"]`;
      render();
    });
    return h("div", { class: "todo-cols-switch" }, h("span", { class: "caption" }, tr("todo.cols")), group);
  }

  // ---- hierarchy: the single todo as a tree of tasks and sub-tasks -----------------------------
  function hierarchyView(visible) {
    const plan = todoTree(visible);
    const open = plan.phases.filter((step) => !step.finished);
    const finished = plan.phases.filter((step) => step.finished);
    const head = h("header", { class: "plan-head" },
      h("h3", { class: "live-h" }, tr("plan.title")),
      h("p", { class: "live-dim live-small" }, tr("plan.sub")),
      plan.phases.length ? h("p", { class: "live-summary num" }, tr("plan.summary", { done: plan.finished, n: plan.phases.length, percent: plan.percent })) : null,
      plan.percent !== null ? h("div", { class: "live-bar ok", role: "meter", "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": String(plan.percent), "aria-label": tr("plan.summary", { done: plan.finished, n: plan.phases.length, percent: plan.percent }) }, h("i", { style: { width: `${plan.percent}%` } })) : null);
    const body = plan.phases.length
      ? [
        open.length ? h("ul", { class: "plan-list", "aria-label": tr("plan.list") }, ...open.map((step) => hierarchyNode(step))) : null,
        finished.length ? h("details", { class: "live-finished" }, h("summary", null, tr("plan.finished.show", { n: finished.length })), h("ul", { class: "plan-list", "aria-label": tr("plan.finished", { n: finished.length }) }, ...finished.map((step) => hierarchyNode(step)))) : null,
      ].filter(Boolean)
      : [statusPage({ icon: "list", title: tr("plan.empty.title"), text: tr("plan.empty.text"), compact: true })];
    return h("div", { class: "plan" },
      head,
      ...body,
      h("div", { class: "plan-add" }, h("h4", { class: "sr-only" }, tr("plan.add.step")), hierarchyForm({ key: "step", label: tr("plan.add.step.label"), submitLabel: tr("plan.add.step"), onSubmit: (text) => hierarchyCreate(text, { key: "step" }) })));
  }

  function hierarchyForm({ key, label, onSubmit, onCancel, submitLabel }) {
    const box = h("input", { type: "text", class: "entry", "aria-label": label, placeholder: label, maxlength: "240", autocomplete: "off", "data-key": key, value: hier.drafts.get(key) || "" });
    box.value = hier.drafts.get(key) || "";
    box.addEventListener("input", () => hier.drafts.set(key, box.value));
    const submit = () => onSubmit(box.value);
    box.addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        submit();
      } else if (event.key === "Escape" && onCancel) {
        event.preventDefault();
        onCancel();
      }
    });
    return h("form", { class: "plan-form", onsubmit: (event) => { event.preventDefault(); submit(); } },
      box,
      button({ label: submitLabel, variant: "suggested", size: "sm", type: "submit", pending: hier.busy.has(key), disabled: hier.busy.has(key) }),
      onCancel ? button({ label: tr("plan.add.cancel"), variant: "flat", size: "sm", onClick: onCancel }) : null,
      hier.errors.get(key) ? h("span", { class: "live-err", role: "alert" }, hier.errors.get(key)) : null);
  }

  async function hierarchyCreate(title, { parent = null, space: parentSpace = null, key }) {
    const text = title.trim();
    if (!text) return;
    hier.busy.add(key);
    hier.errors.delete(key);
    render();
    try {
      await ctx.api.post(`${base}/tickets`, { title: text, priority: PLAN_PRIORITY, ...(parent ? { parent, space: parentSpace } : {}) }, { signal: ctx.signal });
      hier.drafts.delete(key);
      if (parent) hier.openFor.delete(parent);
      hier.refocus = key === "step" ? "step" : null;
    } catch (error) {
      if (error?.name === "AbortError") return;
      hier.errors.set(key, tr("plan.add.failed"));
    }
    hier.busy.delete(key);
    await load({ silent: true });
  }

  async function hierarchyToggle(item) {
    const key = `check:${item.id}`;
    hier.busy.add(key);
    hier.errors.delete(item.id);
    render();
    const to = item.state === "done" ? "open" : "done";
    try {
      await ctx.api.post(`spaces/${enc(item.space || space)}/tickets/${enc(item.id)}/transition`, { state: to, expected_version: item.version }, { signal: ctx.signal });
    } catch (error) {
      if (error?.name === "AbortError") return;
      hier.errors.set(item.id, error?.code === "close_guard" ? tr("plan.check.blocked") : tr("plan.check.failed"));
    }
    hier.busy.delete(key);
    await load({ silent: true });
  }

  function hierarchyMark(item) {
    const done = item.state === "done";
    const pending = hier.busy.has(`check:${item.id}`);
    return h("button", { type: "button", class: `plan-check${done ? " done" : ""}`, role: "checkbox", "aria-checked": String(done), "aria-label": tr("plan.check.aria", { title: item.title }), disabled: pending, onclick: () => hierarchyToggle(item) }, done ? icon("check") : "");
  }

  function hierarchyChip(item) {
    const chip = stepTag(item);
    if (!chip) return null;
    if (chip.kind === "state") return h("span", { class: `live-tag ${chip.state === "in_progress" ? "cur" : "wait"}` }, tr(`plan.state.${chip.state}`));
    if (chip.kind === "next") return h("span", { class: "live-tag cur" }, tr("plan.next"));
    return h("span", { class: "live-tag num" }, tr("plan.sub.count", chip));
  }

  function hierarchyNode(item) {
    const adding = hier.openFor.has(item.id);
    const kids = item.children.length
      ? h("ul", { class: "plan-list nested", "aria-label": tr("plan.subs", { title: item.title }) }, ...item.children.map((child) => hierarchyNode(child)))
      : null;
    const addKey = `sub:${item.id}`;
    const from = item.space && item.space !== space ? h("span", { class: "caption plan-from" }, folderName(item.space)) : null;
    return h("li", { class: `plan-item${item.state === "done" ? " done" : ""}`, "data-id": item.id },
      h("div", { class: "plan-row" },
        hierarchyMark(item),
        h("span", { class: "plan-title" }, h("span", { class: "wrap" }, plainSummary(item.title)), from),
        hierarchyChip(item),
        iconButton({ icon: "plus", label: tr("plan.add.sub.aria", { title: item.title }), ariaExpanded: String(adding), onClick: () => { adding ? hier.openFor.delete(item.id) : hier.openFor.add(item.id); hier.refocus = adding ? null : addKey; render(); } })),
      hier.errors.get(item.id) ? h("div", { class: "live-err plan-note", role: "alert" }, hier.errors.get(item.id)) : null,
      kids,
      adding ? hierarchyForm({ key: addKey, label: tr("plan.add.sub.label", { title: item.title }), submitLabel: tr("plan.add.submit"), onSubmit: (text) => hierarchyCreate(text, { parent: item.id, space: item.space, key: addKey }), onCancel: () => { hier.openFor.delete(item.id); render(); } }) : null);
  }

  // ---- plan: the same todo projected on a timeline --------------------------------------------
  const dateAt = (iso) => {
    const [year, month, day] = iso.split("-").map(Number);
    return new Date(year, month - 1, day);
  };
  const formatDay = (iso, options = { day: "numeric", month: "short" }) => ctx.i18n.date(dateAt(iso), options);
  const formatUtcDay = (iso, options) => ctx.i18n.date(new Date(`${iso}T12:00:00Z`), { ...options, timeZone: "UTC" });
  const isFinished = (card) => card.state === "done" || card.state === "closed";

  function periodText(card) {
    const { start, due } = periodOf(card);
    if (!start && !due) return "";
    if (start && !due) return tr("todo.plan.from", { date: formatDay(start) });
    if (!start && due) {
      const milestone = card.source === "git" && card.milestone ? `${card.milestone} · ` : "";
      return `${milestone}${tr("todo.plan.due", { date: formatDay(due) })}`;
    }
    if (start.slice(0, 7) === due.slice(0, 7)) {
      return tr("todo.plan.sameMonth", { from: String(dateAt(start).getDate()), to: formatDay(due) });
    }
    return tr("todo.plan.range", { from: formatDay(start), to: formatDay(due) });
  }

  function planView(visible) {
    const today = todayIso();
    const days = 42;
    const start = addDays(mondayOf(today), st.planOffset * 7);
    const rangeEnd = addDays(start, days - 1);
    const todayOffset = dayOf(today) - dayOf(start);
    const todayVisible = todayOffset >= 0 && todayOffset < days;
    const dated = [];
    const undated = [];
    for (const card of visible) {
      const { start: own, due } = periodOf(card);
      ((own || due) ? dated : undated).push(card);
    }
    const ids = new Set(visible.map((card) => card.key));
    const datedIds = new Set(dated.map((card) => card.key));
    const anchorOf = (card) => {
      const { start: own, due } = periodOf(card);
      return own || due || "9999-12-31";
    };
    const byStart = (a, b) => anchorOf(a).localeCompare(anchorOf(b)) || plainSummary(a.title).localeCompare(plainSummary(b.title), ctx.i18n.lang);
    const childrenOf = (id) => visible.filter((card) => card.parent === id);
    const rows = [];
    const seen = new Set();
    for (const root of dated.filter((card) => !card.parent || !ids.has(card.parent)).sort(byStart)) {
      rows.push({ card: root, depth: 0 });
      seen.add(root.key);
      for (const child of childrenOf(root.key).filter((card) => datedIds.has(card.key) && !seen.has(card.key)).sort(byStart)) {
        rows.push({ card: child, depth: 1 });
        seen.add(child.key);
      }
    }
    for (const card of dated.filter((item) => !seen.has(item.key)).sort(byStart)) {
      rows.push({ card, depth: card.parent && ids.has(card.parent) ? 1 : 0 });
      seen.add(card.key);
    }

    const months = [];
    let cursor = start;
    while (cursor <= rangeEnd) {
      const date = new Date(`${cursor}T00:00:00Z`);
      const nextMonth = new Date(Date.UTC(date.getUTCFullYear(), date.getUTCMonth() + 1, 1)).toISOString().slice(0, 10);
      const segEnd = nextMonth > rangeEnd ? rangeEnd : addDays(nextMonth, -1);
      const segDays = dayOf(segEnd) - dayOf(cursor) + 1;
      const capital = (text) => text.charAt(0).toUpperCase() + text.slice(1);
      const shortLabel = capital(formatUtcDay(cursor, { month: "short" }));
      const longLabel = capital(formatUtcDay(cursor, { month: "long", year: "numeric" }));
      months.push({ shortLabel, longLabel, days: segDays, partial: segDays < 7 });
      cursor = addDays(segEnd, 1);
    }
    const weeks = Array.from({ length: 6 }, (_, at) => {
      const day = addDays(start, at * 7);
      return { label: formatUtcDay(day, { day: "numeric" }), title: formatUtcDay(day, { weekday: "short", day: "numeric", month: "short" }), day };
    });
    const total = visible.length;
    const done = visible.filter(isFinished).length;

    const shift = (amount) => {
      st.planOffset += amount;
      focusAfter = `[data-shift="${amount > 0 ? 1 : -1}"]`;
      render();
    };
    const previous = iconButton({ icon: "chevL", label: tr("todo.plan.prev"), size: "sm", onClick: () => shift(-1) });
    previous.dataset.shift = "-1";
    const next = iconButton({ icon: "chevR", label: tr("todo.plan.next"), size: "sm", onClick: () => shift(1) });
    next.dataset.shift = "1";
    const todayButton = button({ label: tr("todo.plan.today"), variant: "flat", size: "sm", onClick: () => { st.planOffset = 0; focusAfter = "[data-today]"; render(); } });
    todayButton.dataset.today = "";
    const controls = h("div", { class: "todo-plan-controls" },
      h("div", { class: "todo-range" },
        previous,
        todayButton,
        next,
        h("strong", { class: "todo-range-label" }, tr("todo.plan.range", { from: formatDay(start, { day: "numeric", month: "short", year: "numeric" }), to: formatDay(rangeEnd, { day: "numeric", month: "short", year: "numeric" }) })),
        h("span", { class: "todo-today-note caption" }, tr("todo.plan.today.note", { date: formatUtcDay(today, { weekday: "short", day: "numeric", month: "long", year: "numeric" }) }))),
      h("div", { class: "todo-legend", "aria-label": tr("todo.plan.legend") },
        ...NATIVE_STATES.map((state) => h("span", null, h("i", { class: `todo-leg-dot state-${state}`, "aria-hidden": "true" }), tr(`todo.state.${state}`))),
        h("span", null, "◆ ", tr("todo.plan.milestone"))));

    const rowOf = ({ card, depth }) => {
      const kids = childrenOf(card.key);
      const doneKids = kids.filter(isFinished).length;
      const span = planSpan(card, start, days);
      const { due } = periodOf(card);
      const finished = isFinished(card);
      const title = plainSummary(card.title);
      let mark;
      if (!span) mark = h("span", { class: "todo-outside caption" }, tr("todo.plan.outside"));
      else if (span.milestone) {
        const label = tr("todo.plan.milestone.title", { title, date: formatDay(due) });
        mark = h("button", { type: "button", class: `todo-milestone state-${card.state}${finished ? " finished" : ""}`, style: `left:calc(${(span.left + span.width / 2).toFixed(3)}% - 6.5px)`, title: label, "aria-label": label, onclick: () => openSheet(card.key) });
      } else {
        const label = tr("todo.plan.bar.title", { title, range: periodText(card) });
        const progress = kids.length ? Math.round((doneKids / kids.length) * 100) : 0;
        mark = h("button", { type: "button", class: `todo-bar state-${card.state}${kids.length ? " parent" : ""}${finished ? " finished" : ""}`, style: `left:${span.left.toFixed(3)}%;width:${span.width.toFixed(3)}%${kids.length ? `;--p:${progress}%` : ""}`, title: label, "aria-label": label, onclick: () => openSheet(card.key) });
      }
      const check = card.source === "native" && writable()
        ? h("button", { type: "button", class: `todo-plan-check${finished ? " done" : ""}`, role: "checkbox", "aria-checked": String(finished), "aria-label": tr(finished ? "todo.plan.reopen" : "todo.plan.finish", { title }), disabled: hier.busy.has(`check:${card.id}`), onclick: () => planToggle(card) }, finished ? icon("check") : "")
        : null;
      const open = h("button", { type: "button", class: "todo-open", "data-key": card.key, onclick: () => openSheet(card.key) },
        h("span", { class: "todo-row-title wrap" }, title),
        h("span", { class: "todo-row-meta" },
          card.source === "git" ? h("span", { class: `todo-state-pill state-${card.state}` }, tr(`todo.git.${card.state === "closed" ? "closed" : "open"}`)) : h("span", { class: `todo-state-pill state-${card.state}` }, tr(`todo.state.${card.state}`)),
          card.space && card.space !== space ? h("span", { class: "todo-ms wrap" }, folderName(card.space)) : null,
          kids.length ? h("span", { class: "caption num" }, tr("todo.plan.subs", { done: doneKids, n: kids.length })) : null,
          h("span", { class: "caption" }, periodText(card))));
      return h("div", { class: `todo-tl-row${depth ? " child" : ""}${kids.length ? " has-kids" : ""}${finished ? " finished" : ""}` },
        h("div", { class: "todo-tl-label" },
          check,
          open),
        h("div", { class: "todo-tl-track" },
          todayVisible ? h("span", { class: "todo-today-line", style: `left:${((todayOffset / days) * 100).toFixed(3)}%`, title: tr("todo.plan.today"), "aria-hidden": "true" }) : null,
          span ? mark : null));
    };

    const timeline = dated.length
      ? h("div", { class: "todo-timeline", role: "group", "aria-label": tr("todo.plan.aria") },
        h("div", { class: "todo-tl-head" },
          h("div", { class: "todo-tl-corner caption" }, tr("todo.plan.corner", { done, n: done, total })),
          h("div", { class: "todo-tl-axis" },
            h("div", { class: "todo-tl-months" }, months.map((month) => h("div", { class: `todo-tl-month${month.partial ? " partial" : ""}`, style: `width:${((month.days / days) * 100).toFixed(3)}%`, title: month.longLabel },
              h("span", { class: "todo-tl-m-short" }, month.shortLabel),
              h("span", { class: "todo-tl-m-long" }, month.longLabel)))),
            h("div", { class: "todo-tl-weeks" }, weeks.map((week) => h("div", { class: "todo-tl-week", style: `width:${((7 / days) * 100).toFixed(3)}%`, title: week.title }, week.label))))),
        h("div", { class: "todo-tl-body" }, rows.map(rowOf)))
      : statusPage({ icon: "calendar", title: tr("todo.plan.empty.title"), text: tr("todo.plan.empty.text"), compact: true });

    const groups = [];
    for (const row of rows) {
      const anchor = anchorOf(row.card);
      const monday = mondayOf(anchor);
      let group = groups.find((item) => item.monday === monday);
      if (!group) {
        group = { monday, rows: [] };
        groups.push(group);
      }
      group.rows.push(row);
    }
    groups.sort((a, b) => a.monday.localeCompare(b.monday));
    const mobile = groups.length
      ? h("div", { class: "todo-plan-mobile", role: "group", "aria-label": tr("todo.plan.mobile") }, groups.map((group) => h("section", { class: "todo-m-week" },
        h("h3", { class: "caption" }, tr("todo.plan.week", { date: formatDay(group.monday) })),
        group.rows.map(({ card, depth }) => {
          const finished = isFinished(card);
          const title = plainSummary(card.title);
          const check = card.source === "native" && writable()
            ? h("button", { type: "button", class: `todo-plan-check${finished ? " done" : ""}`, role: "checkbox", "aria-checked": String(finished), "aria-label": tr(finished ? "todo.plan.reopen" : "todo.plan.finish", { title }), disabled: hier.busy.has(`check:${card.id}`), onclick: () => planToggle(card) }, finished ? icon("check") : "")
            : null;
          return h("div", { class: `todo-m-row${depth ? " child" : ""}${finished ? " finished" : ""}` },
            check,
            h("button", { type: "button", class: "todo-open", "data-key": card.key, onclick: () => openSheet(card.key) },
              h("span", { class: "todo-row-title wrap" }, title),
              h("span", { class: "todo-row-meta" },
                h("span", { class: `todo-state-pill state-${card.state}` }, card.source === "git" ? tr(`todo.git.${card.state === "closed" ? "closed" : "open"}`) : tr(`todo.state.${card.state}`)),
                card.space && card.space !== space ? h("span", { class: "todo-ms wrap" }, folderName(card.space)) : null),
              h("span", { class: "caption todo-m-range" }, periodText(card) + (periodOf(card).start ? "" : ` · ${tr("todo.plan.milestone")}`))));
        })))) : null;

    const undatedHtml = undated.length
      ? h("section", { class: "todo-undated", "aria-label": tr("todo.plan.undated", { n: undated.length }) },
        h("div", { class: "todo-undated-head" },
          h("h3", { class: "todo-undated-title" }, tr("todo.plan.undated", { n: undated.length })),
          h("p", { class: "caption" }, tr("todo.plan.undated.hint"))),
        h("ul", { class: "todo-undated-list" }, undated.map((card) => {
          const finished = isFinished(card);
          const title = plainSummary(card.title);
          const check = card.source === "native" && writable()
            ? h("button", { type: "button", class: `todo-plan-check${finished ? " done" : ""}`, role: "checkbox", "aria-checked": String(finished), "aria-label": tr(finished ? "todo.plan.reopen" : "todo.plan.finish", { title }), disabled: hier.busy.has(`check:${card.id}`), onclick: () => planToggle(card) }, finished ? icon("check") : "")
            : null;
          return h("li", { class: `todo-undated-row${finished ? " finished" : ""}` },
            check,
            h("button", { type: "button", class: "todo-open", "data-key": card.key, onclick: () => openSheet(card.key) },
              h("span", { class: "todo-row-title wrap" }, title),
              h("span", { class: "todo-row-meta" },
                h("span", { class: `todo-state-pill state-${card.state}` }, card.source === "git" ? tr(`todo.git.${card.state === "closed" ? "closed" : "open"}`) : tr(`todo.state.${card.state}`)),
                card.space && card.space !== space ? h("span", { class: "todo-ms wrap" }, folderName(card.space)) : null)),
            card.source === "native" && writable() ? button({ label: tr("todo.plan.date"), size: "sm", onClick: () => openSheet(card.key, { focusDate: true }) }) : null);
        })))
      : null;

    return h("div", { class: "todo-plan" }, controls, timeline, mobile, undatedHtml);
  }

  async function planToggle(card) {
    const key = `check:${card.id}`;
    hier.busy.add(key);
    render();
    const to = card.state === "done" ? "open" : "done";
    try {
      await ctx.api.post(`${base}/tickets/${enc(card.id)}/transition`, { state: to, expected_version: card.version }, { signal: ctx.signal });
    } catch (error) {
      if (error?.name !== "AbortError") {
        const refusal = refusalOf(error);
        toast({ message: tr(refusal.key, refusal.params), duration: 9000 });
      }
    }
    hier.busy.delete(key);
    await load({ silent: true });
  }

  // ---- cards ----------------------------------------------------------------------------------
  const columnLabel = (column) => column.label || tr(column.labelKey);

  function cardMeta(card) {
    const bits = [];
    if (card.source === "git") {
      bits.push(h("span", { class: "num todo-id" }, `#${card.number}`));
      if (card.priority) bits.push(h("span", { class: "todo-pri", "data-tip": card.priority }, h("span", { class: `pbar p${card.priority.slice(1)}`, "aria-hidden": "true" }), card.priority));
      if (card.milestone && columnMode() !== "milestone") bits.push(h("span", { class: "wrap todo-ms" }, card.milestone));
    } else {
      if (card.claimedBy) bits.push(h("span", { class: "todo-bit", "data-tip": tr("todo.lease.by", { name: holderName(card.claimedBy) }) }, icon("user"), h("span", { class: "wrap" }, holderName(card.claimedBy))));
      if (card.space && card.space !== space) bits.push(h("span", { class: "wrap todo-ms", "data-tip": tr("todo.space.sub", { name: folderName(card.space) }) }, folderName(card.space)));
      if (card.openChildren) bits.push(h("span", { class: "todo-bit num", "data-tip": tr("todo.children.n", { n: card.openChildren }) }, icon("list"), String(card.openChildren)));
    }
    bits.push(h("span", { class: "todo-spacer" }));
    if (card.comments) bits.push(h("span", { class: "todo-bit num", "data-tip": tr("todo.comments.n", { n: card.comments }) }, icon("msg"), String(card.comments)));
    if (card.source === "git" && card.assignee) bits.push(h("span", { class: "todo-avatar", "aria-label": card.assignee, "data-tip": card.assignee }, card.assignee.slice(0, 2)));
    return h("span", { class: "todo-meta" }, bits);
  }

  function cardHit(card) {
    const hit = h("button", { type: "button", class: `todo-hit${card.state === "done" || card.state === "closed" ? " finished" : ""}`, "data-key": card.key, "aria-describedby": "todo-card-hint", draggable: writable() ? "true" : undefined },
      h("span", { class: "todo-title wrap" }, plainSummary(card.title)),
      card.blocked ? h("span", { class: "todo-blocked", "data-tip": plainSummary(card.blocked), "aria-label": tr("todo.blocked.label", { text: plainSummary(card.blocked) }) }, icon("lock"), h("span", { class: "wrap" }, plainSummary(card.blocked))) : null,
      cardMeta(card));
    hit.addEventListener("click", () => openSheet(card.key));
    hit.addEventListener("keydown", (event) => cardKey(event, card));
    hit.addEventListener("dragstart", (event) => {
      st.drag = card.key;
      event.dataTransfer.effectAllowed = "move";
      event.dataTransfer.setData("text/plain", card.key);
      hit.classList.add("dragging");
    });
    hit.addEventListener("dragend", () => {
      st.drag = null;
      root.querySelectorAll(".dragging,.over").forEach((el) => el.classList.remove("dragging", "over"));
    });
    return hit;
  }

  function moreButton(card, columns) {
    const more = iconButton({ icon: "more", label: tr("todo.move.label"), size: "sm", ariaHasPopup: "menu", onClick: (event) => openMoveMenu(event.currentTarget, card, columns) });
    more.classList.add("todo-more");
    return more;
  }

  function board(visible) {
    const columns = currentColumns(visible);
    const lanes = h("div", { class: `todo-board${st.dense ? " dense" : ""}` }, columns.map((column) => {
      const name = columnLabel(column);
      const stack = h("div", { class: "todo-stack", role: "list" }, column.cards.map((card) => h("div", { class: "todo-card", role: "listitem" }, cardHit(card), moreButton(card, columns))));
      const lane = h("div", { class: `todo-col${st.grab?.over === column.key ? " over" : ""}`, role: "group", "data-col": column.key, "aria-label": tr("todo.column", { name, n: column.cards.length }) },
        h("header", null, h("h3", { class: "wrap" }, name), h("span", { class: "badge num" }, String(column.cards.length))), stack);
      lane.addEventListener("dragover", (event) => {
        if (!st.drag || !writable()) return;
        event.preventDefault();
        lane.classList.add("over");
      });
      lane.addEventListener("dragleave", (event) => {
        if (!lane.contains(event.relatedTarget)) lane.classList.remove("over");
      });
      lane.addEventListener("drop", (event) => {
        event.preventDefault();
        lane.classList.remove("over");
        const card = st.cards.find((item) => item.key === st.drag);
        st.drag = null;
        if (card) moveTo(card, column.key, columns);
      });
      return lane;
    }));
    lanes.append(h("span", { class: "sr-only", id: "todo-card-hint" }, tr("todo.card.hint")));
    return lanes;
  }

  function list(visible) {
    const columns = currentColumns(visible);
    const sorted = visible.slice().sort((a, b) => b.updatedAt - a.updatedAt);
    const rows = sorted.map((card) => {
      const column = columns.find((item) => item.cards.includes(card));
      const stateButton = h("button", { type: "button", class: "todo-state", "aria-haspopup": "menu", "aria-label": `${tr("todo.move.label")}: ${column ? columnLabel(column) : ""}`, "data-tip": tr("todo.move.label") },
        h("span", { class: `dot ${card.state === "done" || card.state === "closed" ? "ok" : card.blocked ? "warn" : ""}`, "aria-hidden": "true" }), h("span", { class: "wrap" }, column ? columnLabel(column) : ""));
      stateButton.addEventListener("click", (event) => openMoveMenu(event.currentTarget, card, columns));
      return h("li", { class: "todo-row" }, stateButton, cardHit(card));
    });
    return h("ul", { class: `boxed todo-list${st.dense ? " dense" : ""}` }, rows, h("li", { class: "sr-only", id: "todo-card-hint" }, tr("todo.card.hint")));
  }

  function currentColumns(visible) {
    const cards = visible || st.cards;
    return columnsOf(cards, columnMode(), { includeDone: st.includeDone, milestones: st.proxy?.milestones || [] });
  }

  function openMoveMenu(anchor, card, columns) {
    const items = [];
    if (writable()) {
      for (const column of columns) items.push({ label: columnLabel(column), checked: card.column === column.key || (columnMode() === "milestone" && (card.milestone || "") === column.key) || (columnMode() === "priority" && (card.priority || "") === column.key), onSelect: () => moveTo(card, column.key, columns) });
    } else items.push({ label: tr("todo.readonly"), disabled: true });
    items.push("-", { label: tr("todo.card.open"), icon: "eye", onSelect: () => openSheet(card.key) });
    openMenu(anchor, items, { label: tr("todo.move"), align: "end" });
  }

  // ---- keyboard alternative to dragging -------------------------------------------------------
  function cardKey(event, card) {
    const columns = currentColumns(filterCards(st.cards, { text: st.text, kind: st.kind, includeDone: st.includeDone }));
    const own = columns.find((column) => column.cards.includes(card));
    if (st.grab) {
      if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
        event.preventDefault();
        const next = neighbour(columns, st.grab.over, event.key === "ArrowLeft" ? -1 : 1);
        if (next !== null) {
          st.grab.over = next;
          announce(tr("todo.drag.over", { name: columnLabel(columns.find((column) => column.key === next)) }));
          paintOver();
        }
      } else if (event.key === " " || event.key === "Enter") {
        event.preventDefault();
        const target = st.grab.over;
        const from = st.grab.from;
        st.grab = null;
        paintOver();
        if (target !== from) {
          announce(tr("todo.drag.drop", { name: columnLabel(columns.find((column) => column.key === target)) }));
          moveTo(card, target, columns, { keepFocus: true });
        }
      } else if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        st.grab = null;
        paintOver();
        announce(tr("todo.drag.cancel"));
      }
      return;
    }
    if (event.key === " " && writable() && own) {
      event.preventDefault();
      st.grab = { key: card.key, from: own.key, over: own.key };
      announce(tr("todo.drag.grab", { name: columnLabel(own) }));
      paintOver();
    } else if ((event.key === "ArrowDown" || event.key === "ArrowUp") && st.view === "board") {
      const stack = [...event.currentTarget.closest(".todo-stack").querySelectorAll(".todo-hit")];
      const at = stack.indexOf(event.currentTarget) + (event.key === "ArrowDown" ? 1 : -1);
      if (stack[at]) {
        event.preventDefault();
        stack[at].focus();
      }
    }
  }

  function paintOver() {
    root.querySelectorAll(".todo-col").forEach((lane) => lane.classList.toggle("over", Boolean(st.grab) && lane.dataset.col === st.grab.over));
    root.querySelectorAll(".todo-hit").forEach((hit) => hit.classList.toggle("grabbed", Boolean(st.grab) && hit.dataset.key === st.grab.key));
  }

  // ---- moving ---------------------------------------------------------------------------------
  async function moveTo(card, key, columns, { keepFocus = false } = {}) {
    if (!writable()) {
      toast({ message: tr("todo.readonly") });
      return;
    }
    const column = columns.find((item) => item.key === key);
    if (!column) return;
    if (isGit()) return moveGit(card, key, column);
    if (card.state === key) return;
    let extra = {};
    const need = needsExtra(key);
    if (need) {
      extra = await askExtra(card, need);
      if (!extra) return;
    }
    const before = { state: card.state, column: card.column, version: card.version, blocked: card.blocked };
    card.state = card.column = key;
    if (keepFocus) focusAfter = `[data-key="${CSS.escape(card.key)}"]`;
    render();
    try {
      const answer = await ctx.api.post(`${base}/tickets/${enc(card.id)}/transition`, { state: key, expected_version: before.version, ...extra });
      Object.assign(card, nativeCard(answer.ticket));
      ctx.setBadge(openCount(st.cards));
      render();
      toast({ message: tr("todo.moved", { name: columnLabel(column) }), undo: () => undoMove(card, before, columns) });
    } catch (error) {
      Object.assign(card, { state: before.state, column: before.column, version: before.version, blocked: before.blocked });
      render();
      const refusal = refusalOf(error);
      toast({ message: tr(refusal.key, refusal.params), duration: 9000 });
      if (error?.code === "stale_version" || error?.code === "not_found") await load({ silent: true });
    }
  }

  async function undoMove(card, before, columns) {
    try {
      const answer = await ctx.api.post(`${base}/tickets/${enc(card.id)}/transition`, { state: before.state, expected_version: card.version });
      Object.assign(card, nativeCard(answer.ticket));
      ctx.setBadge(openCount(st.cards));
      render();
      toast({ message: tr("todo.moved.undo", { name: columnLabel(columns.find((column) => column.key === before.state) || { label: before.state }) }) });
    } catch (error) {
      const refusal = refusalOf(error);
      toast({ message: tr(refusal.key, refusal.params), duration: 9000 });
      await load({ silent: true });
    }
  }

  async function moveGit(card, key, column) {
    const patch = st.by === "milestone" ? { milestone: key || null } : st.by === "priority" ? { priority: key || null } : { state: key };
    const before = { milestone: card.milestone, priority: card.priority, state: card.state, column: card.column };
    if (st.by === "milestone") card.milestone = key || null;
    else if (st.by === "priority") card.priority = key || null;
    else card.state = card.column = key;
    render();
    if (fixtureName) {
      toast({ message: tr("todo.moved", { name: columnLabel(column) }) });
      return;
    }
    try {
      const answer = await ctx.api.post(`${base}/todo-proxy/issues/${enc(card.number)}`, { expected_updated_at: card.updatedAt, ...patch });
      if (answer?.ticket) Object.assign(card, parseProxy({ source: {}, connection: { state: "ok" }, tickets: [answer.ticket] }).tickets[0]);
      render();
      toast({ message: tr("todo.moved", { name: columnLabel(column) }) });
    } catch (error) {
      Object.assign(card, before);
      render();
      const refusal = refusalOf(error);
      toast({ message: tr(refusal.key, refusal.params), duration: 9000 });
      if (error?.code === "stale_version") await load({ silent: true });
    }
  }

  /** Waiting needs the tasks waited on; needs you needs the question. Resolves to the extra fields or null. */
  function askExtra(card, need) {
    return new Promise((resolve) => {
      let answered = false;
      const finish = (value) => {
        answered = true;
        dialog.close();
        resolve(value);
      };
      let body;
      let confirm;
      let collect;
      if (need === "question") {
        const box = textarea({ rows: 3, maxlength: "1000" });
        const err = h("span", { class: "err", role: "alert" });
        body = [field({ label: tr("todo.question.label"), control: box }), err];
        collect = () => {
          if (!box.value.trim()) {
            err.textContent = tr("todo.question.required");
            box.setAttribute("aria-invalid", "true");
            box.focus();
            return null;
          }
          return { question: box.value.trim() };
        };
        confirm = tr("todo.question.confirm");
      } else {
        const others = st.cards.filter((item) => item.key !== card.key && item.state !== "done");
        const checks = others.map((item) => {
          const box = h("input", { type: "checkbox", value: item.id, id: `todo-w-${item.key}` });
          return h("li", { class: "todo-check" }, box, h("label", { for: box.id, class: "wrap" }, plainSummary(item.title)));
        });
        body = [h("p", { class: "caption" }, tr("todo.waiting.text")), checks.length ? h("ul", { class: "boxed todo-checks" }, checks) : h("p", { class: "caption" }, tr("todo.waiting.none"))];
        collect = () => {
          const ids = checks.map((li) => li.querySelector("input")).filter((box) => box.checked).map((box) => box.value);
          return ids.length ? { waiting_on: ids } : null;
        };
        confirm = tr("todo.waiting.confirm");
      }
      const ok = button({ label: confirm, variant: "suggested", onClick: () => {
        const value = collect();
        if (value) finish(value);
      } });
      const dialog = openDialog({
        title: need === "question" ? tr("todo.question.title") : tr("todo.waiting.title"),
        body,
        footer: [button({ label: tr("a.cancel"), onClick: () => finish(null) }), ok],
        onClose: () => {
          if (!answered) resolve(null);
        },
      });
    });
  }

  // ---- create ---------------------------------------------------------------------------------
  function openNew() {
    if (!writable()) {
      toast({ message: tr("todo.readonly") });
      return;
    }
    const title = input("text", { maxlength: "240" });
    const body = textarea({ rows: 4, maxlength: "4000" });
    const startBox = input("date", {});
    const dueBox = input("date", {});
    const err = h("span", { class: "err", role: "alert" });
    const create = button({ label: tr("todo.new.create"), variant: "suggested", onClick: async () => {
      if (!title.value.trim()) {
        err.textContent = tr("todo.new.required");
        title.setAttribute("aria-invalid", "true");
        title.focus();
        return;
      }
      const start = startBox.value || null;
      const due = dueBox.value || null;
      if (start && due && due < start) {
        err.textContent = tr("todo.plan.inverted");
        dueBox.setAttribute("aria-invalid", "true");
        dueBox.focus();
        return;
      }
      create.disabled = true;
      try {
        if (fixtureName) {
          st.cards.unshift({ source: "git", key: `new-${Date.now()}`, id: "0", number: 999, title: title.value.trim(), body: body.value, state: "open", column: "open", milestone: null, priority: null, labels: [], assignee: null, blocked: null, comments: 0, url: null, updatedAt: Math.floor(Date.now() / 1000), startDate: null, dueDate: null });
        } else if (isGit()) await ctx.api.post(`${base}/todo-proxy/issues`, { title: title.value.trim(), body: body.value });
        else await ctx.api.post(`${base}/tickets`, { title: title.value.trim(), body: body.value, start_date: start, due_date: due });
        dialog.close();
        toast({ message: tr("todo.new.done") });
        if (fixtureName) render();
        else await load({ silent: true });
      } catch (error) {
        create.disabled = false;
        const refusal = refusalOf(error);
        err.textContent = tr(refusal.key, refusal.params);
      }
    } });
    const periodFields = isGit() ? [] : [
      h("p", { class: "caption" }, tr("todo.plan.period.hint")),
      h("div", { class: "todo-field-row" }, field({ label: tr("todo.plan.start"), control: startBox }), field({ label: tr("todo.plan.end"), control: dueBox })),
    ];
    const dialog = openDialog({ title: isGit() ? tr("todo.new.ticket") : tr("todo.new"), body: [field({ label: tr("todo.new.title"), control: title }), field({ label: tr("todo.new.body"), control: body }), ...periodFields, err], footer: [button({ label: tr("a.cancel"), onClick: () => dialog.close() }), create] });
  }

  // ---- side sheet -----------------------------------------------------------------------------
  function openFromRoute() {
    const key = ctx.route?.rest?.[0];
    if (key && !st.sheet && st.cards.some((card) => card.key === key)) openSheet(key, { focus: false });
  }

  function openSheet(key, { focus = true, focusDate = false } = {}) {
    const card = st.cards.find((item) => item.key === key);
    if (!card) return;
    st.sheet = { key, detail: null, opener: focus ? document.activeElement : null, focusDate };
    render();
    (focusDate ? root.querySelector(".todo-period input") : root.querySelector(".todo-sheet"))?.focus();
    st.sheet.focusDate = false;
    if (card.source === "native") {
      get(`${base}/tickets/${enc(card.id)}`).then((answer) => {
        if (disposed || st.sheet?.key !== key) return;
        st.sheet.detail = answer.ticket;
        Object.assign(card, nativeCard(answer.ticket));
        const sheet = root.querySelector(".todo-sheet");
        const wasFocus = sheet?.contains(document.activeElement);
        // Same element, new content: an opening animation still running goes on.
        sheet?.replaceChildren(...sheetEl().childNodes);
        if (wasFocus || !document.activeElement || document.activeElement === document.body) root.querySelector(".todo-sheet")?.focus();
      }).catch((error) => {
        if (error?.name === "AbortError" || disposed) return;
        const refusal = refusalOf(error);
        toast({ message: tr(refusal.key, refusal.params) });
      });
    }
  }

  function closeSheet() {
    const opener = st.sheet?.opener;
    const key = st.sheet?.key;
    st.sheet = null;
    render();
    const target = (opener && document.contains(opener) ? opener : root.querySelector(`[data-key="${CSS.escape(key || "")}"]`));
    target?.focus();
  }

  function sheetEl() {
    const card = st.cards.find((item) => item.key === st.sheet.key);
    // It slides in when it opens, not each time it is drawn again (a fade in progress also hides the text from reading).
    const sheet = h("aside", { class: st.sheet.drawn ? "todo-sheet" : "todo-sheet enter", role: "dialog", "aria-label": plainSummary(card?.title), tabindex: "-1" });
    st.sheet.drawn = true;
    if (!card) return sheet;
    const columns = currentColumns();
    const column = columns.find((item) => item.cards.includes(card));
    const head = h("header", { class: "todo-sheet-head" },
      h("div", { class: "todo-sheet-id caption" }, card.source === "git" ? tr("todo.sheet.number", { n: card.number }) : card.space && card.space !== space ? tr("todo.space.sub", { name: folderName(card.space) }) : tr("todo.source.native")),
      iconButton({ icon: "x", label: tr("todo.sheet.close"), onClick: closeSheet }));
    const body = h("div", { class: "todo-sheet-body" });
    body.append(h("h3", { class: "todo-sheet-title wrap" }, plainSummary(card.title)));
    if (card.blocked) body.append(h("div", { class: "banner inline warn todo-sheet-blocked", role: "note" }, icon("lock"), h("span", { class: "msg wrap" }, plainSummary(card.blocked))));
    // State
    const facts = h("dl", { class: "todo-facts" });
    const fact = (label, node) => facts.append(h("dt", null, label), h("dd", null, node));
    if (card.source === "native") {
      const select = ctx.ui.select(NATIVE_STATES.map((value) => ({ value, label: tr(`todo.state.${value}`) })), { value: card.state, "aria-label": tr("todo.sheet.state"), disabled: !writable() });
      select.addEventListener("change", () => moveTo(card, select.value, stateColumns(NATIVE_STATES)));
      fact(tr("todo.sheet.state"), select);
      fact(tr("todo.sheet.lease"), leaseBlock(card));
    } else {
      fact(tr("todo.sheet.state"), column ? columnLabel(column) : card.state);
      if (card.milestone) fact(tr("todo.sheet.milestone"), h("span", { class: "wrap" }, card.milestone));
      if (card.priority) fact(tr("todo.sheet.priority"), card.priority);
      if (card.assignee) fact(tr("todo.sheet.assignee"), h("span", { class: "wrap" }, card.assignee));
      if (card.dueDate) fact(tr("todo.plan.end"), h("span", { class: "wrap" }, formatDay(card.dueDate)));
    }
    if (card.updatedAt) fact("", h("span", { class: "caption" }, tr("todo.sheet.updated", { when: ctx.i18n.date(card.updatedAt * 1000) })));
    body.append(facts);
    if (card.source === "native") body.append(periodEditor(card));
    body.append(h("h4", { class: "todo-sheet-sub" }, tr("todo.sheet.body")), card.body ? h("p", { class: "todo-sheet-text wrap" }, card.body) : h("p", { class: "caption" }, tr("todo.sheet.nobody")));
    if (card.source === "native") body.append(commentsBlock(card));
    else if (card.url) body.append(button({ label: tr("todo.sheet.github"), icon: "branch", href: card.url, variant: "default" }));
    sheet.append(head, body);
    if (card.url) sheet.querySelector("a.btn")?.setAttribute("target", "_blank");
    sheet.addEventListener("keydown", (event) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        closeSheet();
      }
    });
    return sheet;
  }

  function periodEditor(card) {
    const startBox = input("date", { value: card.startDate || "" });
    const dueBox = input("date", { value: card.dueDate || "" });
    const err = h("p", { class: "todo-form-err", role: "alert" });
    const save = button({ label: tr("todo.plan.save"), variant: "suggested", size: "sm", disabled: !writable(), onClick: () => submit(false) });
    const clear = button({ label: tr("todo.plan.clear"), variant: "flat", size: "sm", disabled: !writable() || !(card.startDate || card.dueDate), onClick: () => submit(true) });
    async function submit(clearDates) {
      const start = clearDates ? "" : startBox.value || "";
      const due = clearDates ? "" : dueBox.value || "";
      if (start && due && due < start) {
        err.textContent = tr("todo.plan.inverted");
        dueBox.setAttribute("aria-invalid", "true");
        dueBox.focus();
        return;
      }
      save.disabled = true;
      clear.disabled = true;
      err.textContent = "";
      try {
        const answer = await ctx.api.patch(`${base}/tickets/${enc(card.id)}`, { start_date: start || null, due_date: due || null, expected_version: card.version }, { signal: ctx.signal });
        Object.assign(card, nativeCard(answer.ticket));
        if (st.sheet?.detail) st.sheet.detail = answer.ticket;
        toast({ message: tr("todo.plan.saved") });
        render();
        root.querySelector(".todo-sheet")?.focus();
      } catch (error) {
        if (error?.name === "AbortError") return;
        save.disabled = false;
        clear.disabled = false;
        const refusal = refusalOf(error);
        err.textContent = tr(refusal.key, refusal.params);
        if (error?.code === "stale_version" || error?.code === "not_found") await load({ silent: true });
      }
    }
    return h("fieldset", { class: "todo-period" },
      h("legend", null, `${tr("todo.plan.period")} `, h("span", { class: "caption" }, tr("todo.plan.period.optional"))),
      h("div", { class: "todo-field-row" }, field({ label: tr("todo.plan.start"), control: startBox }), field({ label: tr("todo.plan.end"), control: dueBox })),
      h("p", { class: "caption" }, tr("todo.plan.period.hint")),
      err,
      h("div", { class: "todo-period-actions" }, clear, save));
  }

  function stateColumns(states) {
    return states.map((key) => ({ key, labelKey: `todo.state.${key}`, cards: [] }));
  }

  function leaseBlock(card) {
    const wrap = h("div", { class: "todo-lease" });
    if (card.claimedBy) {
      const until = card.leaseExpires ? ` ${tr("todo.lease.until", { time: ctx.i18n.date(card.leaseExpires * 1000, { timeStyle: "short" }) })}` : "";
      wrap.append(h("span", { class: "wrap" }, icon("user"), ` ${tr("todo.lease.by", { name: holderName(card.claimedBy) })}${until}`), button({ label: tr("todo.release"), size: "sm", onClick: () => lease(card, "release") }));
    } else wrap.append(h("span", { class: "caption" }, tr("todo.lease.none")), button({ label: tr("todo.claim"), size: "sm", onClick: () => lease(card, "claim") }));
    return wrap;
  }

  async function lease(card, what) {
    try {
      const answer = await ctx.api.post(`${base}/tickets/${enc(card.id)}/${what}`, { expected_version: card.version });
      Object.assign(card, nativeCard(answer.ticket));
      toast({ message: tr(what === "claim" ? "todo.claimed" : "todo.released") });
    } catch (error) {
      const refusal = refusalOf(error);
      toast({ message: tr(refusal.key, refusal.params), duration: 9000 });
      if (error?.code === "stale_version") await load({ silent: true });
    }
    render();
    root.querySelector(".todo-sheet")?.focus();
  }

  function commentsBlock(card) {
    const wrap = h("div", { class: "todo-comments" });
    const detail = st.sheet?.detail;
    wrap.append(h("h4", { class: "todo-sheet-sub" }, tr("todo.sheet.comments")));
    if (!detail) wrap.append(h("p", { class: "caption" }, tr("todo.sheet.loading")));
    else if (!detail.comments?.length) wrap.append(h("p", { class: "caption" }, tr("todo.sheet.comment.none")));
    else wrap.append(h("ul", { class: "boxed" }, detail.comments.map((comment) => h("li", { class: "todo-comment" }, h("span", { class: "caption" }, `${holderName(comment.author)} · ${ctx.i18n.date(comment.at * 1000)}`), h("span", { class: "wrap" }, comment.text)))));
    const box = textarea({ rows: 2, maxlength: "2000" });
    const send = button({ label: tr("todo.sheet.comment.send"), variant: "default", disabled: true, onClick: async () => {
      send.disabled = true;
      try {
        const answer = await ctx.api.post(`${base}/tickets/${enc(card.id)}/comments`, { text: box.value.trim() });
        st.sheet.detail = answer.ticket;
        Object.assign(card, nativeCard(answer.ticket));
        render();
        root.querySelector(".todo-sheet textarea")?.focus();
      } catch (error) {
        send.disabled = false;
        const refusal = refusalOf(error);
        toast({ message: tr(refusal.key, refusal.params) });
      }
    } });
    box.addEventListener("input", () => {
      send.disabled = !box.value.trim();
    });
    wrap.append(field({ label: tr("todo.sheet.comment"), control: box }), h("div", { class: "todo-sheet-actions" }, send));
    return wrap;
  }

  // ---- go -------------------------------------------------------------------------------------
  load();
  return () => {
    disposed = true;
    ctx.ui.closeMenu?.();
  };
}
