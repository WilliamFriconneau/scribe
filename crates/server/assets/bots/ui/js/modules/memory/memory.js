// SPDX-License-Identifier: AGPL-3.0-only
// Memory tab: the notes of the folder and its sub-folders as a windowed list (a folder can hold
// thousands), with filters, sort and an accent-insensitive filter; a reader and editor; the tables.
import { createReader, describeError } from "./reader.js";
import { notesApi, subtreeCount } from "./data.js";
import { plainSummary, shortDate } from "../../core/text.js";
import { debounce } from "../shared/http.js";

const PAGE = 100;
const ROW_PX = 96; // smallest height of a note row at the default text size; longer text makes it taller
const SORTS = [
  ["updated", "desc", "memory.sort.recent"],
  ["updated", "asc", "memory.sort.oldest"],
  ["created", "desc", "memory.sort.created"],
  ["title", "asc", "memory.sort.title"],
];
const DATES = [[0, "memory.date.any"], [7, "memory.date.week"], [30, "memory.date.month"], [365, "memory.date.year"]];

export function mountMemory(container, ctx, tx) {
  const { ui } = ctx;
  const ROW = Math.round((ROW_PX * parseFloat(getComputedStyle(document.documentElement).fontSize)) / 16);
  const { h, icon } = ui;
  ctx.useStyle(new URL("./memory.css", import.meta.url));
  const folder = ctx.folder;
  const data = notesApi(ctx.api, folder.id);
  const lang = () => ctx.i18n.lang;
  const filters = { q: "", tags: [], pinned: false, since: 0, sort: "updated", dir: "desc", status: "active" };
  const view = { mode: "notes", table: null };
  const model = { total: 0, pages: new Map(), loading: new Set(), tags: [], counts: {}, pinnedTotal: 0, retiredTotal: 0, error: null, generation: 0, loaded: false };
  let controller = new AbortController();
  let tables = [];
  let focusIndex = 0;
  let wantFocus = null;
  const rows = new Map();
  const tall = new Map(); // row index -> measured height above ROW
  // A row can grow after it was placed (a web font arrives, a style loads): place them again then.
  const resized = typeof ResizeObserver === "function" ? new ResizeObserver(() => placeRows()) : null;

  // ---- skeleton of the screen -----------------------------------------------------------------
  const root = h("div", { class: "mem-root", "data-view": "list" });
  const listPane = h("div", { class: "mem-list-pane" });
  const readerSlot = h("div", { class: "mem-reader-pane" });
  root.append(listPane, readerSlot);
  container.append(h("div", { class: "module-root memory" }, root));
  const reader = createReader({
    ctx,
    tx,
    data,
    suggestions: () => model.tags.map(([tag]) => tag),
    onChanged: () => reload(),
    onClose: () => ctx.router.go({ view: "folder", folder: folder.id, tab: "memory" }),
    onOpen: (id) => ctx.router.go({ view: "folder", folder: folder.id, tab: "memory", rest: [id] }),
  });
  readerSlot.append(reader.el);

  const search = ui.input("search", { placeholder: tx("memory.filter"), "aria-label": tx("memory.filter"), autocomplete: "off", enterkeyhint: "search" });
  const searchBox = h("div", { class: "search-entry grow" }, icon("search"), search);
  const newButton = ui.button({ label: tx("memory.new"), icon: "plus", variant: "suggested", ariaLabel: tx("memory.new"), onClick: () => startNew() });
  const modes = ui.segmented({ label: tx("memory.mode"), options: [{ value: "notes", label: tx("memory.mode.notes") }, { value: "tables", label: tx("memory.mode.tables") }], value: "notes", onChange: (value) => ctx.router.go({ view: "folder", folder: folder.id, tab: "memory", rest: value === "tables" ? ["table"] : [] }) });
  const modeWrap = h("div", { class: "mem-modes", hidden: true }, modes.el);
  const chips = h("div", { class: "mem-chips", role: "group", "aria-label": tx("memory.filters") });
  const summary = h("div", { class: "mem-summary caption", role: "status", "aria-live": "polite" });
  const toolbar = h("div", { class: "mem-toolbar" }, h("div", { class: "mem-top" }, searchBox, newButton), modeWrap, chips, summary);
  const scroll = h("div", { class: "mem-scroll", tabindex: "-1" });
  const banner = h("div", { class: "mem-banner" });
  const sub = h("div", { class: "mem-sub" });
  const list = h("div", { class: "mem-list", role: "list", "aria-label": tx("memory.list") });
  const empty = h("div", { class: "mem-empty" });
  scroll.append(sub, list, empty);
  const tablesPane = h("div", { class: "mem-tables", hidden: true });
  listPane.append(toolbar, banner, scroll, tablesPane);

  // ---- query ----------------------------------------------------------------------------------
  const filtering = () => Boolean(filters.q || filters.tags.length || filters.pinned || filters.since || filters.status !== "active");
  const params = (offset) => ({
    q: filters.q.trim(),
    tags: filters.tags.join(","),
    pinned: filters.pinned,
    since: filters.since ? Math.floor(Date.now() / 1000) - filters.since * 86400 : "",
    sort: filters.sort,
    dir: filters.dir,
    status: filters.status === "retired" ? "retired" : "",
    offset,
    limit: PAGE,
  });

  async function fetchPage(index, generation) {
    if (model.pages.has(index) || model.loading.has(index)) return;
    model.loading.add(index);
    try {
      const answer = await data.list(params(index * PAGE), { signal: controller.signal });
      if (generation !== model.generation) return;
      model.pages.set(index, answer.items);
      if (index === 0 || !model.loaded) {
        model.total = answer.total;
        model.tags = answer.tags;
        model.counts = answer.counts;
        model.pinnedTotal = answer.pinned_total;
        model.retiredTotal = answer.retired_total;
        model.loaded = true;
      }
      model.error = null;
    } catch (error) {
      if (error?.name === "AbortError" || generation !== model.generation) return;
      model.error = error;
    } finally {
      model.loading.delete(index);
    }
    if (generation === model.generation) paint();
  }

  async function reload() {
    stale = false;
    controller.abort();
    controller = new AbortController();
    model.generation += 1;
    const generation = model.generation;
    model.pages.clear();
    model.loading.clear();
    tall.clear();
    model.loaded = false;
    model.error = null;
    paint();
    await fetchPage(0, generation);
    scroll.scrollTop = 0;
    if (stale) refresh();
  }

  // ---- notes written elsewhere -----------------------------------------------------------------
  // The list is read again in place, without emptying it; nothing is repainted when the answer is
  // the one on screen.
  let stale = false;
  let refreshing = false;
  async function refresh() {
    stale = true;
    if (refreshing) return;
    refreshing = true;
    try {
      while (stale && model.loaded && !ctx.signal?.aborted) {
        stale = false;
        const generation = model.generation;
        const wanted = [...new Set([0, ...[...rows.keys()].map((index) => Math.floor(index / PAGE))])];
        let answers;
        try {
          answers = await Promise.all(wanted.map((page) => data.list(params(page * PAGE), { signal: controller.signal })));
        } catch {
          return; // the list on screen stays; the next change or return to the tab reads again
        }
        if (generation === model.generation) replace(wanted, answers);
      }
    } finally {
      refreshing = false;
    }
  }

  function replace(wanted, answers) {
    const first = answers[0];
    const shown = JSON.stringify([model.total, model.tags, model.counts, model.pinnedTotal, model.retiredTotal, wanted.map((page) => model.pages.get(page))]);
    const read = JSON.stringify([first.total, first.tags, first.counts, first.pinned_total, first.retired_total, answers.map((answer) => answer.items)]);
    if (shown === read) return;
    const itemAt = (index) => model.pages.get(Math.floor(index / PAGE))?.[index % PAGE];
    const indexOf = (id) => {
      for (const [page, items] of model.pages) {
        const at = items.findIndex((item) => item.id === id);
        if (at >= 0) return page * PAGE + at;
      }
      return -1;
    };
    // Keep what is being read where it is; at the very top, let the new notes show.
    const top = scroll.scrollTop - list.offsetTop;
    const anchor = top > 0 && model.total ? indexAt(top) : null;
    const anchorId = anchor === null ? null : itemAt(anchor)?.id;
    const inside = anchor === null ? 0 : top - offsetOf(anchor);
    const focused = list.contains(document.activeElement) ? document.activeElement.dataset.id : null;
    const picked = itemAt(focusIndex)?.id;
    model.pages = new Map(wanted.map((page, at) => [page, answers[at].items]));
    model.total = first.total;
    model.tags = first.tags;
    model.counts = first.counts;
    model.pinnedTotal = first.pinned_total;
    model.retiredTotal = first.retired_total;
    const moved = picked ? indexOf(picked) : -1;
    focusIndex = moved >= 0 ? moved : Math.max(0, Math.min(focusIndex, model.total - 1));
    if (focused) wantFocus = indexOf(focused) >= 0 ? indexOf(focused) : focusIndex;
    for (const el of rows.values()) {
      resized?.unobserve(el);
      el.remove();
    }
    rows.clear();
    tall.clear();
    paint();
    const next = anchorId ? indexOf(anchorId) : -1;
    if (next >= 0) {
      scroll.scrollTop = list.offsetTop + offsetOf(next) + inside;
      paintRows();
    }
  }

  // ---- painting --------------------------------------------------------------------------------
  function chipsRow() {
    const items = [];
    const tagLabel = filters.tags.length ? tx("memory.tags.count", { n: filters.tags.length }) : tx("memory.tags");
    items.push(chipButton({ label: tagLabel, icon: "tag", active: filters.tags.length > 0, menu: true, onClick: (event) => tagMenu(event.currentTarget) }));
    const dateLabel = DATES.find(([days]) => days === filters.since)?.[1];
    items.push(chipButton({ label: filters.since ? tx(dateLabel) : tx("memory.date"), icon: "calendar", active: filters.since > 0, menu: true, onClick: (event) => dateMenu(event.currentTarget) }));
    items.push(chipButton({ label: tx("memory.pinned.only"), icon: "pin", active: filters.pinned, pressed: filters.pinned, onClick: () => {
      filters.pinned = !filters.pinned;
      reload();
    } }));
    const sortLabel = SORTS.find(([sort, dir]) => sort === filters.sort && dir === filters.dir)?.[2];
    items.push(chipButton({ label: tx(sortLabel), icon: "sort", menu: true, onClick: (event) => sortMenu(event.currentTarget), cls: "sort" }));
    for (const tag of filters.tags) {
      items.push(h("button", { type: "button", class: "chip active", "aria-label": tx("memory.tag.remove", { name: tag }), "data-tip": tag, onclick: () => {
        filters.tags = filters.tags.filter((other) => other !== tag);
        reload();
      } }, h("span", null, tag), icon("x")));
    }
    chips.replaceChildren(...items);
  }

  function chipButton({ label, icon: iconName, active, pressed, menu, onClick, cls = "" }) {
    const el = h("button", { type: "button", class: `chip filter${active ? " active" : ""} ${cls}`, "aria-pressed": pressed === undefined ? undefined : String(pressed), "aria-haspopup": menu ? "menu" : undefined, "data-tip": label, onclick: onClick }, icon(iconName), h("span", null, label));
    if (menu) el.append(icon("chevD"));
    return el;
  }

  function tagMenu(anchor) {
    const items = model.tags.length ? model.tags.map(([tag, count]) => ({ label: `${tag}  ·  ${ctx.i18n.number(count)}`, checked: filters.tags.includes(tag), onSelect: () => {
      filters.tags = filters.tags.includes(tag) ? filters.tags.filter((other) => other !== tag) : [...filters.tags, tag];
      reload();
    } })) : [{ label: tx("memory.tags.none"), disabled: true }];
    const menu = ui.openMenu(anchor, items, { label: tx("memory.tags") });
    menu.el.classList.add("menu-scroll");
  }

  function dateMenu(anchor) {
    ui.openMenu(anchor, DATES.map(([days, key]) => ({ label: tx(key), checked: filters.since === days, onSelect: () => {
      filters.since = days;
      reload();
    } })), { label: tx("memory.date") });
  }

  function sortMenu(anchor) {
    const sorts = SORTS.map(([sort, dir, key]) => ({ label: tx(key), checked: filters.sort === sort && filters.dir === dir, onSelect: () => {
      filters.sort = sort;
      filters.dir = dir;
      reload();
    } }));
    const retired = model.retiredTotal > 0 || filters.status === "retired";
    ui.openMenu(anchor, [...sorts, ...(retired ? ["-", { label: tx("memory.show.retired", { n: model.retiredTotal }), checked: filters.status === "retired", onSelect: () => {
      filters.status = filters.status === "retired" ? "active" : "retired";
      reload();
    } }] : [])], { label: tx("memory.sort") });
  }

  function clearFilters() {
    Object.assign(filters, { q: "", tags: [], pinned: false, since: 0, status: "active" });
    search.value = "";
    reload();
  }

  function subfolders() {
    const children = folder.node.children || [];
    if (!children.length || filtering()) {
      sub.replaceChildren();
      return;
    }
    const rowsList = children.map((child) => ui.row({
      icon: "folder",
      title: child.label,
      suffix: [h("span", { class: "num" }, ctx.i18n.number(subtreeCount(child, model.counts))), icon("chevR")],
      label: child.label,
      onActivate: () => ctx.router.go({ view: "folder", folder: child.id, tab: "memory" }),
    }));
    sub.replaceChildren(ui.group({ title: tx("memory.subfolders"), content: ui.boxedList(rowsList, { label: tx("memory.subfolders") }) }));
  }

  function rowFor(index) {
    const item = model.pages.get(Math.floor(index / PAGE))?.[index % PAGE];
    const el = h("div", { class: "nrow", role: "listitem", "data-i": index, "aria-posinset": index + 1, "aria-setsize": model.total });
    if (!item) {
      el.append(h("div", { class: "nrow-hit skeleton-row", "aria-hidden": "true" }, h("div", { class: "skeleton", style: { width: "55%" } }), h("div", { class: "skeleton", style: { width: "80%", height: "10px" } })));
      el.dataset.pending = "1";
      return el;
    }
    const tags = h("span", { class: "nm-tags", "data-total": item.tags.length }, item.tags.slice(0, 2).map((tag) => h("span", { class: "chip" }, h("span", null, tag))), h("span", { class: "caption nm-more", hidden: item.tags.length <= 2 }, `+${item.tags.length - 2}`));
    const where = item.space !== folder.id ? h("span", { class: "nm-where wrap" }, item.space_label) : null;
    const button = h("button", { type: "button", class: "nrow-hit", tabindex: index === focusIndex ? "0" : "-1", "data-id": item.id, "data-tip": item.title.length > 70 ? plainSummary(item.title) : undefined, onclick: () => {
      focusIndex = index;
      ctx.router.go({ view: "folder", folder: folder.id, tab: "memory", rest: [item.id] });
    } },
    h("span", { class: "nt" }, item.pinned ? h("span", { class: "pin", role: "img", "aria-label": tx("memory.pinned.mark") }, icon("pin")) : null, h("span", { class: "wrap" }, plainSummary(item.title) || tx("memory.untitled"))),
    item.excerpt ? h("span", { class: "ns clamp-1" }, plainSummary(item.excerpt)) : null,
    h("span", { class: "nm" }, where, tags, h("span", { class: "nd num caption", title: undefined }, shortDate(item.updated_at, lang()))));
    el.append(button);
    return el;
  }

  const offsetOf = (index) => {
    let y = index * ROW;
    for (const [at, extra] of tall) if (at < index) y += extra;
    return y;
  };
  function indexAt(y) {
    let low = 0;
    let high = model.total - 1;
    while (low < high) {
      const mid = Math.ceil((low + high) / 2);
      if (offsetOf(mid) <= y) low = mid;
      else high = mid - 1;
    }
    return low;
  }

  // Rows grow with their text, so each one is placed from the measured heights of those above it.
  function placeRows() {
    const top = scroll.scrollTop - list.offsetTop;
    let shift = 0;
    for (const [index, el] of rows) {
      const height = el.getBoundingClientRect().height;
      if (!height) continue; // the list is hidden
      const before = ROW + (tall.get(index) || 0);
      if (Math.abs(height - before) < 0.5) continue;
      if (offsetOf(index) + before <= top) shift += height - before; // keep what is on screen still
      tall.set(index, height - ROW);
    }
    for (const [index, el] of rows) el.style.top = `${offsetOf(index)}px`;
    list.style.height = `${offsetOf(model.total)}px`;
    if (shift) scroll.scrollTop += shift;
  }

  function paintRows() {
    if (!model.total) {
      list.style.height = "0";
      list.replaceChildren();
      resized?.disconnect();
      rows.clear();
      return;
    }
    list.style.setProperty("--row", `${ROW}px`);
    const top = Math.max(0, scroll.scrollTop - list.offsetTop);
    const first = Math.max(0, indexAt(top) - 4);
    const last = Math.min(model.total - 1, indexAt(top + scroll.clientHeight) + 5);
    for (const [index, el] of rows) {
      const stale = index < first || index > last || Boolean(el.dataset.pending) === model.pages.has(Math.floor(index / PAGE));
      if (stale && !el.contains(document.activeElement)) {
        el.remove();
        resized?.unobserve(el);
        rows.delete(index);
      }
    }
    for (let index = first; index <= last; index += 1) {
      if (rows.has(index)) continue;
      const el = rowFor(index);
      rows.set(index, el);
      list.append(el);
      resized?.observe(el);
      const page = Math.floor(index / PAGE);
      if (!model.pages.has(page)) fetchPage(page, model.generation);
    }
    placeRows();
    list.setAttribute("aria-busy", String(model.loading.size > 0));
    if (wantFocus !== null) {
      const hit = rows.get(wantFocus)?.querySelector(".nrow-hit[data-id]");
      if (hit) {
        for (const button of list.querySelectorAll(".nrow-hit[data-id]")) button.tabIndex = -1;
        hit.tabIndex = 0;
        hit.focus({ preventScroll: true });
        wantFocus = null;
      }
    }
    // keep one tab stop even when the focused row left the window
    if (!list.querySelector('[tabindex="0"]')) list.querySelector(".nrow-hit[data-id]")?.setAttribute("tabindex", "0");
  }

  function paintEmpty() {
    empty.replaceChildren();
    banner.replaceChildren();
    if (model.error && !model.loaded) {
      banner.append(ui.banner({ kind: "danger", text: describeError(tx, model.error), action: { label: ctx.t("a.retry"), onClick: () => reload() } }));
      return;
    }
    if (!model.loaded) {
      empty.append(ui.skeleton({ rows: 6 }));
      return;
    }
    if (model.total) return;
    if (filtering()) {
      empty.append(ui.statusPage({ icon: "search", title: tx("memory.nomatch.title"), text: tx("memory.nomatch.text"), action: { label: tx("memory.clear"), onClick: clearFilters, variant: "default" }, compact: true }));
    } else if (!(folder.node.children || []).length) {
      empty.append(ui.statusPage({ icon: "notes", title: tx("memory.empty.title"), text: tx("memory.empty.text"), action: { label: tx("memory.new"), onClick: startNew } }));
    }
  }

  function paintSummary() {
    if (!model.loaded) {
      summary.textContent = "";
      return;
    }
    const text = model.total ? tx("memory.count", { n: model.total }) : "";
    summary.replaceChildren(text);
    if (filtering()) {
      summary.append(" ", h("button", { type: "button", class: "link", onclick: clearFilters }, tx("memory.clear")));
    }
  }

  function paint() {
    chipsRow();
    subfolders();
    paintEmpty();
    paintSummary();
    paintRows();
    modeWrap.hidden = tables.length === 0 && view.mode === "notes";
    toolbar.classList.toggle("has-error", Boolean(model.error && model.loaded));
  }

  // ---- keyboard on the list --------------------------------------------------------------------
  list.addEventListener("keydown", (event) => {
    const at = Number(event.target.closest(".nrow")?.dataset.i);
    if (Number.isNaN(at)) return;
    const step = { ArrowDown: 1, ArrowUp: -1, PageDown: 8, PageUp: -8 }[event.key];
    let target = at;
    if (step) target = Math.max(0, Math.min(model.total - 1, at + step));
    else if (event.key === "Home") target = 0;
    else if (event.key === "End") target = model.total - 1;
    else return;
    event.preventDefault();
    focusIndex = target;
    const reveal = () => {
      const y = list.offsetTop + offsetOf(target);
      const height = ROW + (tall.get(target) || 0);
      if (y < scroll.scrollTop) scroll.scrollTop = y - 8;
      else if (y + height > scroll.scrollTop + scroll.clientHeight) scroll.scrollTop = y + height - scroll.clientHeight + 8;
    };
    reveal();
    paintRows();
    reveal(); // again, now that the row has been measured
    wantFocus = target;
    paintRows();
  });
  let raf = 0;
  scroll.addEventListener("scroll", () => {
    if (raf) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      paintRows();
    });
  }, { passive: true });

  const applySearch = debounce(() => {
    filters.q = search.value;
    reload();
  }, 220);
  search.addEventListener("input", applySearch);
  search.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && search.value) {
      search.value = "";
      applySearch();
      event.stopPropagation();
    }
  });

  // ---- tables ------------------------------------------------------------------------------------
  async function loadTables() {
    try {
      tables = (await data.bases({ signal: ctx.signal })).items;
    } catch {
      tables = [];
    }
    modeWrap.hidden = tables.length === 0;
    if (view.mode === "tables") paintTables();
  }

  async function paintTables() {
    tablesPane.replaceChildren();
    if (!view.table) {
      const rowsList = tables.map((table) => ui.row({
        icon: "table",
        title: table.name,
        subtitle: `${table.space === folder.id ? "" : `${table.space_label} · `}${tx("memory.table.meta", { cols: table.columns.length, n: table.rows })}`,
        suffix: icon("chevR"),
        label: table.name,
        onActivate: () => ctx.router.go({ view: "folder", folder: folder.id, tab: "memory", rest: ["table", table.id] }),
      }));
      tablesPane.append(tables.length ? h("div", { class: "mem-pad" }, ui.group({ title: tx("memory.mode.tables"), content: ui.boxedList(rowsList, { label: tx("memory.mode.tables") }) })) : ui.statusPage({ icon: "table", title: tx("memory.tables.empty.title"), text: tx("memory.tables.empty.text"), compact: true }));
      return;
    }
    const meta = tables.find((table) => table.id === view.table);
    const back = ui.button({ label: tx("memory.tables.all"), icon: "arrowL", variant: "flat", onClick: () => ctx.router.go({ view: "folder", folder: folder.id, tab: "memory", rest: ["table"] }) });
    const body = h("div", { class: "grid-wrap", tabindex: "0", role: "region", "aria-label": meta?.name || tx("memory.mode.tables") }, ui.skeleton({ rows: 4 }));
    tablesPane.append(h("div", { class: "mem-pad" }, back, h("h3", { class: "title-4 wrap" }, meta?.name || ""), body));
    let offset = 0;
    const table = h("table", { class: "grid" });
    const loadMore = ui.button({ label: tx("memory.table.more"), variant: "default" });
    async function load() {
      try {
        const answer = await data.baseRows(view.table, offset, { signal: controller.signal });
        if (!offset) table.replaceChildren(h("thead", null, h("tr", null, answer.columns.map((column) => h("th", { scope: "col" }, column.name)))), h("tbody"));
        const bodyEl = table.querySelector("tbody");
        for (const cells of answer.rows) bodyEl.append(h("tr", null, cells.map((cell) => h("td", null, cell))));
        offset += answer.rows.length;
        body.replaceChildren(table);
        loadMore.hidden = offset >= answer.total;
        if (!answer.total) body.replaceChildren(ui.statusPage({ icon: "table", title: tx("memory.table.empty"), compact: true }));
      } catch (error) {
        if (error?.name !== "AbortError") body.replaceChildren(ui.banner({ kind: "danger", text: describeError(tx, error) }));
      }
    }
    loadMore.addEventListener("click", load);
    tablesPane.firstChild.append(loadMore);
    loadMore.hidden = true;
    load();
  }

  // ---- route -------------------------------------------------------------------------------------
  function startNew() {
    reader.openNew();
    delete readerSlot.dataset.empty;
    root.dataset.view = "reader";
    root.dataset.editing = "1";
  }

  async function sync(rest = []) {
    const [first, second] = rest;
    delete root.dataset.editing;
    if (first === "table") {
      view.mode = "tables";
      view.table = second || null;
      modes.set("tables");
      scroll.hidden = true;
      chips.hidden = true;
      summary.hidden = true;
      tablesPane.hidden = false;
      root.dataset.view = "list";
      reader.close();
      await paintTables();
      return;
    }
    if (view.mode === "tables") {
      view.mode = "notes";
      modes.set("notes");
      scroll.hidden = false;
      chips.hidden = false;
      summary.hidden = false;
      tablesPane.hidden = true;
      paintRows();
    }
    if (first) {
      root.dataset.view = "reader";
      await reader.open(first);
    } else {
      reader.close();
      root.dataset.view = "list";
      readerSlot.dataset.empty = "1";
      paintRows();
      rows.get(focusIndex)?.querySelector(".nrow-hit")?.focus({ preventScroll: true });
    }
    if (first) delete readerSlot.dataset.empty;
  }

  const off = ctx.router.onChange((route) => {
    if (route.view === "folder" && route.folder === folder.id && route.tab === "memory") sync(route.rest || []);
  });
  // wide panel: list and reader side by side
  const observer = new ResizeObserver(([entry]) => {
    root.classList.toggle("split", entry.contentRect.width >= 820);
    tall.clear(); // another width, other heights
    paintRows();
  });
  observer.observe(root);
  const onKey = (event) => {
    if (event.key === "n" && !event.ctrlKey && !event.metaKey && !event.altKey && !/input|textarea|select/i.test(event.target.tagName) && !event.target.isContentEditable && root.dataset.view === "list" && !document.querySelector(".scrim")) {
      event.preventDefault();
      startNew();
    }
  };
  container.addEventListener("keydown", onKey);

  readerSlot.dataset.empty = "1";
  readerSlot.append(h("div", { class: "reader-hint" }, ui.statusPage({ icon: "notes", title: tx("memory.pick.title"), text: tx("memory.pick.text"), compact: true })));
  const offNotes = ctx.onNotesChanged(() => refresh());
  paint();
  loadTables();
  reload();
  if (ctx.route.rest?.length) sync(ctx.route.rest);
  return () => {
    off();
    offNotes();
    observer.disconnect();
    resized?.disconnect();
    controller.abort();
    container.removeEventListener("keydown", onKey);
    reader.close();
  };
}
