// SPDX-License-Identifier: AGPL-3.0-only
// The Laws tab: the effective list of laws of the folder. Own lines come first and are editable in
// place; inherited lines are collapsed, grouped by source folder and read only except for a reasoned
// exception. Legacy notes are kept for sorting. Backend: /api/bots/v1/spaces/{space}/laws.
import { strings } from "./strings.js";
import { plainSummary } from "../../core/text.js";
import { WORD_LIMIT, SOFT_LIMIT, countWords, looksDated, lineOf, shortTitle, arrange, budgetOf, legacyNotes, moved, placed, selectedPassage } from "./text.js";

const enc = encodeURIComponent;
const UNDO_MS = 6000;

export function mountLaws(container, ctx) {
  ctx.i18n.add(strings);
  ctx.useStyle(new URL("./laws.css", import.meta.url));
  const { h, icon, button, iconButton, chip, banner, statusPage, skeleton, toast, openDialog, openMenu, field, textarea, input, keepFocusOnPress } = ctx.ui;
  // `tr` is `t` under another name: the module strings are added at runtime, not in the frame table.
  const tr = (key, params) => ctx.t(key, params);
  const kk = (base) => tr(`${base}.law`);
  const space = ctx.folder.id;
  const base = `spaces/${enc(space)}/laws`;
  const root = h("div", { class: "module-root laws-root", "data-kind": "law" });
  container.append(root);

  let data = null;
  let loadError = null;
  const open = { children: false, inherited: false, legacy: false };
  const pending = new Map();
  let editing = null;
  let grabbed = null;
  let dragId = null;
  let disposed = false;
  let focusAfter = null;
  let popover = null;
  const live = h("div", { class: "sr-only", "aria-live": "assertive", role: "status" });
  const handleHint = h("span", { class: "sr-only", id: "law-handle-hint" }, tr("laws.handle.hint"));

  const labelOf = (id) => (data?.labels && data.labels[id]) || id;
  const folderHref = (id) => ctx.router.href({ view: "folder", folder: id, tab: "laws" });
  const messageOf = (error) => (error?.offline ? tr("laws.error.offline") : tr("laws.error.write", { message: error?.message || "" }));

  async function load({ silent = false } = {}) {
    if (!silent && !data) root.replaceChildren(skeleton({ rows: 5, label: tr("laws.loading") }));
    try {
      data = await ctx.api.get(base, { signal: ctx.signal });
      loadError = null;
    } catch (error) {
      if (error?.name === "AbortError" || disposed) return;
      if (!data) loadError = error;
      else toast({ message: messageOf(error) });
    }
    if (!disposed) render();
  }

  /** Run a write; show a refusal as a toast and return null. */
  async function write(path, body) {
    try {
      return await ctx.api.post(`${base}${path}`, body);
    } catch (error) {
      toast({ message: error?.status === 409 ? tr("laws.error.refused", { message: error.message }) : messageOf(error) });
      return null;
    }
  }

  const entriesOf = () => (data.effective.laws || []).filter((entry) => !pending.has(entry.id));

  // ---- render -------------------------------------------------------------------------------
  function render() {
    closePopover();
    if (loadError) {
      root.replaceChildren(statusPage({ icon: "warn", title: tr("laws.error.load"), text: loadError.message, action: { label: tr("laws.error.retry"), onClick: () => { loadError = null; load(); } } }));
      return;
    }
    const effective = data.effective;
    const arranged = arrange(entriesOf(), { chain: effective.chain, general: data.general, space });
    const notes = legacyNotes(effective);
    const kids = [];
    kids.push(headBlock(arranged, effective));
    const nothing = !arranged.own.length && !arranged.linked.length && !arranged.children.length && !arranged.groups.length && !arranged.general;
    if (nothing && !notes.length && !hasExcepted()) {
      kids.push(emptyState());
    } else {
      kids.push(ownGroup(arranged));
      if (arranged.linked.length) kids.push(linkedGroup(arranged.linked));
      if (arranged.children.length) {
        const count = arranged.children.reduce((n, g) => n + g.items.length, 0);
        kids.push(collapsible("children", tr("laws.children"), count, h("div", { class: "law-stack" }, arranged.children.map((g) => childrenGroup(g)))));
      }
      const inherited = [...(arranged.general ? [arranged.general] : []), ...arranged.groups];
      if (inherited.length) {
        const count = inherited.reduce((n, g) => n + g.items.length, 0);
        kids.push(collapsible("inherited", tr("laws.inherited"), count, h("div", { class: "law-stack" }, inherited.map((g) => inheritedGroup(g, g.general)))));
      }
      if (hasExcepted()) kids.push(exceptedGroup());
    }
    if (notes.length) kids.push(legacyGroup(notes));
    kids.push(live, handleHint);
    root.replaceChildren(...kids);
    if (focusAfter) {
      root.querySelector(focusAfter)?.focus();
      focusAfter = null;
    }
  }

  const hasExcepted = () => (data.effective.excepted || []).length > 0;

  function headBlock(arranged, effective) {
    const wrap = h("div", { class: "law-head" });
    wrap.append(h("p", { class: "law-def" }, kk("laws.def")));
    if (data.is_general) wrap.append(h("p", { class: "caption law-general-note" }, icon("globe"), kk("laws.general.here")));
    const size = budgetOf(effective.size);
    const here = arranged.own.length + arranged.linked.length;
    const inherited = [...arranged.groups, arranged.general].flatMap((group) => group?.items || []).length;
    const child = arranged.children.flatMap((group) => group.items).length;
    const counter = tr(child ? "laws.count.child" : "laws.count", { n: inherited + child, here, inherited, child });
    const text = tr("laws.size", { n: size.lines, lines: size.lines, percent: size.budget ? Math.round((size.tokens / size.budget) * 100) : 0 });
    wrap.append(h("div", { class: "law-size" },
      h("p", { class: "num law-counter", "data-role": "counter" }, counter),
      h("div", { class: "law-size-line" }, h("span", { class: "num", "data-tip": tr("laws.size.estimate", { tokens: size.tokens, budget: size.budget }) }, text)),
      h("div", { class: `law-meter${size.over ? " over" : ""}`, role: "img", "aria-label": `${tr("laws.size.label")}: ${text}` }, h("span", { style: { width: `${Math.round(size.ratio * 100)}%` } })),
    ));
    if (arranged.omitted.length) wrap.append(omittedBanner(arranged.omitted));
    for (const notice of effective.notices || []) {
      if (notice.code === "over_budget" || notice.code === "note_truncated") continue;
      const item = notice.item && effective.laws.find((entry) => entry.id === notice.item);
      if (item && item.kind !== "law") continue;
      const key = `laws.notice.${notice.code}`;
      const action = notice.code === "multiple_todo"
        ? { label: tr(`${key}.open`), onClick: () => { location.hash = ctx.router.href({ view: "folder", folder: notice.space, tab: "memory" }); } }
        : undefined;
      wrap.append(banner({ kind: "warn", inline: true, text: ctx.i18n.has(key) ? tr(key, { space: labelOf(notice.space) }) : notice.message, action }));
    }
    if (arranged.own.length >= SOFT_LIMIT) wrap.append(h("p", { class: "caption law-soft" }, icon("info"), tr("laws.soft", { n: arranged.own.length })));
    return wrap;
  }

  function omittedBanner(omitted) {
    const names = omitted.slice(0, 3).map((entry) => `« ${shortTitle(plainSummary(lineOf(entry)), 40)} »`).join(", ");
    const rest = omitted.length - 3;
    const detail = tr("laws.omitted.names", { names }) + (rest > 0 ? ` ${tr("laws.omitted.more", { n: rest })}` : "");
    return banner({ kind: "warn", inline: true, text: `${tr("laws.omitted.title", { n: omitted.length })} ${detail}` });
  }

  function emptyState() {
    const parent = data.parent_label || data.parent;
    const text = kk("laws.empty.text") + (parent && !data.is_general ? ` ${tr("laws.own.follows", { parent })}` : "");
    return h("div", { class: "law-empty" }, statusPage({ icon: "law", title: kk("laws.empty.title"), text, action: { label: kk("laws.empty.action"), onClick: () => addField.input.focus() }, compact: true }), addBlock());
  }

  // ---- own lines ------------------------------------------------------------------------------
  function ownGroup(arranged) {
    const list = h("ul", { class: "boxed law-list", "aria-label": tr("laws.here.law", { name: data.label || labelOf(space) }) });
    const ids = arranged.own.map((entry) => entry.id);
    const shown = grabbed ? grabbed.ids.map((id) => arranged.own.find((entry) => entry.id === id)).filter(Boolean) : arranged.own;
    if (!shown.length) {
      const parent = data.parent_label || data.parent;
      list.append(h("li", { class: "law-row muted-row" }, h("span", { class: "caption" }, kk("laws.own.empty") + (parent && !data.is_general ? ` ${tr("laws.own.follows", { parent })}` : ""))));
    }
    shown.forEach((entry, index) => list.append(editing === entry.id ? editRow(entry) : ownRow(entry, index, shown.length, ids)));
    list.append(h("li", { class: "law-row law-add-row" }, addBlock()));
    list.addEventListener("dragover", (event) => {
      if (!dragId) return;
      event.preventDefault();
      markDrop(list, event);
    });
    list.addEventListener("drop", (event) => {
      if (!dragId) return;
      event.preventDefault();
      const target = dropTarget(list, event);
      const id = dragId;
      endDrag();
      if (target) reorder(placed(ids, id, target.index));
    });
    const title = tr("laws.here.law", { name: data.label || labelOf(space) });
    return h("section", { class: "group law-group" },
      h("header", null, h("div", null, h("h3", null, title))),
      list,
      h("div", { class: "law-tools" }, button({ label: tr("laws.link.add"), icon: "link", variant: "flat", size: "sm", onClick: openLinkDialog })));
  }

  function ownRow(entry, index, total, ids) {
    const row = h("li", { class: `law-row${grabbed?.id === entry.id ? " grabbed" : ""}`, "data-id": entry.id });
    const handle = h("button", { type: "button", class: "law-handle", draggable: "true", "aria-label": tr("laws.handle"), "aria-describedby": "law-handle-hint", "aria-pressed": grabbed?.id === entry.id ? "true" : "false", "data-tip": tr("laws.handle") }, icon("grip"));
    handle.addEventListener("keydown", (event) => handleKey(event, entry, ids));
    handle.addEventListener("dragstart", (event) => {
      dragId = entry.id;
      event.dataTransfer.effectAllowed = "move";
      event.dataTransfer.setData("text/plain", entry.id);
      event.dataTransfer.setDragImage?.(row, 12, 12);
      row.classList.add("dragging");
    });
    handle.addEventListener("dragend", endDrag);
    row.append(handle, lineBody(entry), rowActions(entry, index, total, ids));
    return row;
  }

  function lineBody(entry) {
    const body = h("div", { class: "law-body" }, h("span", { class: "law-text wrap" }, plainSummary(lineOf(entry))));
    const notes = [];
    if (entry.included === false) notes.push(h("span", { class: "law-flag", "data-tip": tr("laws.notsent.tip") }, icon("warn"), tr("laws.notsent")));
    if (entry.via === "own" && looksDated(lineOf(entry))) notes.push(h("span", { class: "law-flag dated" }, icon("clock"), tr("laws.dated.row")));
    if (notes.length) body.append(h("span", { class: "law-flags" }, notes));
    return body;
  }

  function rowActions(entry, index, total, ids) {
    const info = iconButton({ icon: "info", label: tr("laws.why"), size: "sm", ariaHasPopup: "dialog", onClick: (event) => showWhy(entry, event.currentTarget) });
    const edit = iconButton({ icon: "edit", label: tr("laws.edit.label"), size: "sm", onClick: () => startEdit(entry) });
    edit.classList.add("act-edit");
    const more = iconButton({ icon: "more", label: tr("laws.more"), size: "sm", ariaHasPopup: "menu", onClick: (event) => {
      openMenu(event.currentTarget, [
        { label: tr("laws.edit"), icon: "edit", onSelect: () => startEdit(entry) },
        { label: tr("laws.up"), icon: "arrowUp", disabled: index === 0, onSelect: () => reorder(moved(ids, entry.id, -1), entry.id) },
        { label: tr("laws.down"), icon: "arrowDown", disabled: index === total - 1, onSelect: () => reorder(moved(ids, entry.id, 1), entry.id) },
        { label: tr("laws.to.todo"), icon: "todo", onSelect: () => convertToTodo(entry) },
        "-",
        { label: tr("laws.retire"), icon: "trash", danger: true, onSelect: () => retire(entry) },
      ], { label: tr("laws.more"), align: "end" });
    } });
    return h("div", { class: "law-actions" }, info, edit, more);
  }

  // ---- adding ---------------------------------------------------------------------------------
  const addField = buildAddField();
  function addBlock() {
    return addField.el;
  }

  function buildAddField() {
    const box = textarea({ rows: 1, placeholder: kk("laws.add.ph"), maxlength: "1200", "aria-label": kk("laws.add.label"), "aria-describedby": "law-add-hint" });
    box.classList.add("law-input");
    const counter = h("span", { class: "num law-count" }, tr("laws.words", { n: 0, max: WORD_LIMIT }));
    const message = h("span", { class: "law-msg", id: "law-add-hint" });
    const taskButton = button({ label: tr("laws.dated.action"), variant: "flat", size: "sm", onClick: () => createTaskFrom(box.value.trim(), () => { box.value = ""; check(); }) });
    taskButton.hidden = true;
    const add = keepFocusOnPress(button({ label: tr("laws.add.button"), variant: "suggested", disabled: true, onClick: submit }));
    function check() {
      const words = countWords(box.value);
      const long = words > WORD_LIMIT;
      const dated = words > 0 && looksDated(box.value);
      counter.textContent = tr("laws.words", { n: words, max: WORD_LIMIT });
      counter.classList.toggle("over", long);
      message.textContent = long ? tr("laws.long") : dated ? tr("laws.dated") : "";
      message.classList.toggle("warn", !long && dated);
      message.classList.toggle("bad", long);
      taskButton.hidden = !dated || long;
      add.disabled = !words || long;
      box.setAttribute("aria-invalid", long ? "true" : "false");
      box.rows = words > 8 ? 3 : words > 3 ? 2 : 1;
    }
    async function submit() {
      const text = box.value.trim();
      if (!text || countWords(text) > WORD_LIMIT) return;
      add.disabled = true;
      const result = await write("/items", { kind: "law", text });
      if (result) {
        box.value = "";
        check();
        toast({ message: kk("laws.added") });
        focusAfter = ".law-input";
        await load({ silent: true });
      } else check();
    }
    box.addEventListener("input", check);
    box.addEventListener("keydown", (event) => {
      if (event.key === "Enter" && !event.shiftKey) {
        event.preventDefault();
        if (!add.disabled) submit();
      }
    });
    const el = h("div", { class: "law-add" },
      h("div", { class: "law-add-main" }, box, h("div", { class: "law-add-foot" }, message, counter)),
      h("div", { class: "law-add-buttons" }, taskButton, add));
    return { el, input: box };
  }

  // ---- editing --------------------------------------------------------------------------------
  function startEdit(entry) {
    editing = entry.id;
    focusAfter = ".law-edit textarea";
    render();
  }

  function editRow(entry) {
    const box = textarea({ rows: 2, maxlength: "1200", "aria-label": tr("laws.edit.label") });
    box.value = lineOf(entry);
    const counter = h("span", { class: "num law-count" });
    const message = h("span", { class: "law-msg" });
    const save = button({ label: tr("laws.save"), variant: "suggested" });
    const check = () => {
      const words = countWords(box.value);
      counter.textContent = tr("laws.words", { n: words, max: WORD_LIMIT });
      counter.classList.toggle("over", words > WORD_LIMIT);
      message.textContent = words > WORD_LIMIT ? tr("laws.long") : "";
      message.className = `law-msg${words > WORD_LIMIT ? " bad" : ""}`;
      save.disabled = !words || words > WORD_LIMIT;
      box.setAttribute("aria-invalid", words > WORD_LIMIT ? "true" : "false");
    };
    const cancel = () => {
      editing = null;
      focusAfter = `[data-id="${CSS.escape(entry.id)}"] .act-edit`;
      render();
    };
    save.addEventListener("click", async () => {
      save.disabled = true;
      const result = await write(`/items/${enc(entry.id)}`, { text: box.value.trim() });
      if (!result) return check();
      editing = null;
      toast({ message: tr("laws.saved") });
      focusAfter = `[data-id="${CSS.escape(entry.id)}"] .act-edit`;
      await load({ silent: true });
    });
    box.addEventListener("input", check);
    box.addEventListener("keydown", (event) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        cancel();
      } else if (event.key === "Enter" && !event.shiftKey) {
        event.preventDefault();
        if (!save.disabled) save.click();
      }
    });
    check();
    return h("li", { class: "law-row law-edit", "data-id": entry.id }, h("div", { class: "law-edit-main" }, box, h("div", { class: "law-add-foot" }, message, counter)), h("div", { class: "law-add-buttons" }, button({ label: tr("laws.cancel"), onClick: cancel }), save));
  }

  // ---- retire with undo -----------------------------------------------------------------------
  function retire(entry) {
    const record = { entry, done: false, timer: 0 };
    pending.set(entry.id, record);
    record.commit = async () => {
      clearTimeout(record.timer);
      if (record.done || record.cancelled) return;
      record.done = true;
      try {
        await ctx.api.post(`${base}/items/${enc(entry.id)}/retire`, {});
      } catch (error) {
        pending.delete(entry.id);
        if (!disposed) toast({ message: messageOf(error) });
      }
      pending.delete(entry.id);
      if (!disposed) load({ silent: true });
    };
    record.timer = setTimeout(record.commit, UNDO_MS + 300);
    toast({
      message: tr("laws.retired"),
      duration: UNDO_MS,
      undo: async () => {
        if (!record.done) {
          record.cancelled = true;
          clearTimeout(record.timer);
          pending.delete(entry.id);
          toast({ message: tr("laws.restored") });
          if (!disposed) render();
          return;
        }
        // Already committed (the toast was held open): write the line again at the end of the list.
        const again = await write("/items", { kind: "law", title: entry.title || undefined, text: entry.text, source: entry.source || undefined });
        if (again) {
          toast({ message: tr("laws.restored") });
          load({ silent: true });
        }
      },
    });
    render();
  }

  // ---- reorder --------------------------------------------------------------------------------
  async function reorder(ids, focusId) {
    const result = await write("/order", { kind: "law", ids });
    if (!result) {
      toast({ message: tr("laws.reorder.failed") });
    }
    if (focusId) focusAfter = `[data-id="${CSS.escape(focusId)}"] .law-handle`;
    await load({ silent: true });
  }

  function handleKey(event, entry, ids) {
    const total = ids.length;
    if (event.key === " " || event.key === "Enter") {
      event.preventDefault();
      if (!grabbed) {
        grabbed = { id: entry.id, ids: ids.slice(), origin: ids.slice() };
        announce(tr("laws.drag.grab", { pos: ids.indexOf(entry.id) + 1, total }));
        focusAfter = `[data-id="${CSS.escape(entry.id)}"] .law-handle`;
        render();
      } else {
        const final = grabbed.ids;
        const changed = final.join() !== grabbed.origin.join();
        announce(tr("laws.drag.drop", { pos: final.indexOf(entry.id) + 1 }));
        grabbed = null;
        if (changed) reorder(final, entry.id);
        else {
          focusAfter = `[data-id="${CSS.escape(entry.id)}"] .law-handle`;
          render();
        }
      }
    } else if (grabbed && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
      event.preventDefault();
      grabbed.ids = moved(grabbed.ids, entry.id, event.key === "ArrowUp" ? -1 : 1);
      announce(tr("laws.drag.move", { pos: grabbed.ids.indexOf(entry.id) + 1, total }));
      focusAfter = `[data-id="${CSS.escape(entry.id)}"] .law-handle`;
      render();
    } else if (grabbed && event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      grabbed = null;
      announce(tr("laws.drag.cancel"));
      focusAfter = `[data-id="${CSS.escape(entry.id)}"] .law-handle`;
      render();
    }
  }

  function announce(text) {
    live.textContent = "";
    setTimeout(() => {
      live.textContent = text;
    }, 30);
  }

  function dropTarget(list, event) {
    const rows = [...list.querySelectorAll(".law-row[data-id]")].filter((row) => row.dataset.id !== dragId);
    let index = rows.length;
    let before = null;
    for (let at = 0; at < rows.length; at += 1) {
      const box = rows[at].getBoundingClientRect();
      if (event.clientY < box.top + box.height / 2) {
        index = at;
        before = rows[at];
        break;
      }
    }
    return { index, before };
  }

  function markDrop(list, event) {
    list.querySelectorAll(".drop-before,.drop-end").forEach((el) => el.classList.remove("drop-before", "drop-end"));
    const { before } = dropTarget(list, event);
    if (before) before.classList.add("drop-before");
    else list.querySelector(".law-add-row")?.classList.add("drop-end");
  }

  function endDrag() {
    dragId = null;
    root.querySelectorAll(".dragging,.drop-before,.drop-end").forEach((el) => el.classList.remove("dragging", "drop-before", "drop-end"));
  }

  // ---- convert to todo ------------------------------------------------------------------------
  async function postTicket(title, body) {
    try {
      return await ctx.api.post(`spaces/${enc(space)}/tickets`, { title: shortTitle(title, 200), body });
    } catch (error) {
      toast({ message: messageOf(error) });
      return null;
    }
  }

  async function createTaskFrom(text, done) {
    if (!text) return;
    const made = await postTicket(text, text);
    if (made) {
      done?.();
      toast({ message: tr("laws.promote.done.todo") });
    }
  }

  async function convertToTodo(entry) {
    const text = lineOf(entry);
    const body = `${text}\n\n${tr("laws.to.todo.body", { kind: tr("laws.kind.law"), name: data.label || labelOf(space), id: entry.id })}`;
    const made = await postTicket(text, body);
    if (!made) return;
    try {
      await ctx.api.post(`${base}/items/${enc(entry.id)}/retire`, { reason: "converted to a todo" });
      toast({ message: tr("laws.to.todo.done") });
    } catch {
      toast({ message: tr("laws.to.todo.partial") });
    }
    await load({ silent: true });
  }

  // ---- inherited, linked, excepted ------------------------------------------------------------
  function collapsible(key, label, count, content) {
    const body = h("div", { class: "law-collapse-body", id: `law-${key}` }, content);
    body.hidden = !open[key];
    const head = h("button", { type: "button", class: "law-collapse-head", "aria-expanded": String(open[key]), "aria-controls": `law-${key}` }, icon("chevR"), h("span", { class: "heading" }, label), h("span", { class: "badge num" }, String(count)));
    head.addEventListener("click", () => {
      open[key] = !open[key];
      head.setAttribute("aria-expanded", String(open[key]));
      body.hidden = !open[key];
    });
    return h("section", { class: "group law-group" }, head, body);
  }

  function readOnlyRow(entry, { general = false } = {}) {
    const row = h("li", { class: "law-row locked", "data-id": entry.id }, h("span", { class: "law-lock", "data-tip": tr("laws.locked") }, icon("lock")), lineBody(entry));
    const actions = h("div", { class: "law-actions" }, iconButton({ icon: "info", label: tr("laws.why"), size: "sm", ariaHasPopup: "dialog", onClick: (event) => showWhy(entry, event.currentTarget) }));
    if (entry.via === "inherited") {
      actions.append(iconButton({ icon: "more", label: tr("laws.more"), size: "sm", ariaHasPopup: "menu", onClick: (event) => {
        openMenu(event.currentTarget, [
          { label: tr("laws.except.menu"), icon: "x", onSelect: () => openExceptionDialog(entry) },
        ], { label: tr("laws.more"), align: "end" });
      } }));
    }
    row.append(actions);
    return row;
  }

  function inheritedGroup(group, general = false) {
    const name = labelOf(group.owner);
    const head = h("header", { class: "law-subhead" },
      h("h4", { class: "wrap" }, general ? tr("laws.general.from", { name }) : tr("laws.from", { name })),
      h("a", { class: "caption", href: folderHref(group.owner), "aria-label": tr("laws.modify.label", { name }) }, tr("laws.modify")));
    return h("div", { class: "law-source" }, head, h("ul", { class: "boxed law-list" }, group.items.map((entry) => readOnlyRow(entry))));
  }

  function childrenGroup(group) {
    const name = labelOf(group.owner);
    const head = h("header", { class: "law-subhead" },
      h("h4", { class: "wrap" }, tr("laws.child.from", { name })),
      h("a", { class: "caption", href: folderHref(group.owner), "aria-label": tr("laws.modify.label", { name }) }, tr("laws.modify")));
    return h("div", { class: "law-source" }, head, h("ul", { class: "boxed law-list" }, group.items.map((entry) => readOnlyRow(entry))));
  }

  function linkedGroup(items) {
    const list = h("ul", { class: "boxed law-list" }, items.map((entry) => {
      const row = readOnlyRow(entry);
      row.querySelector(".law-body").append(h("span", { class: "caption law-from" }, tr("laws.linked.from", { name: labelOf(entry.owner) })));
      row.querySelector(".law-actions").append(iconButton({ icon: "x", label: tr("laws.unlink"), size: "sm", onClick: async () => {
        if (await write(`/links/${enc(entry.link)}/remove`, {})) {
          toast({ message: tr("laws.link.removed") });
          await load({ silent: true });
        }
      } }));
      return row;
    }));
    return h("section", { class: "group law-group" }, h("header", null, h("div", null, h("h3", null, tr("laws.linked")))), list);
  }

  function exceptedGroup() {
    const items = (data.effective.excepted || []).filter((item) => item.entry.kind === "law");
    const list = h("ul", { class: "boxed law-list" }, items.map((item) => {
      const mine = item.declared_in === space;
      const body = h("div", { class: "law-body" }, h("span", { class: "law-text wrap law-struck" }, plainSummary(lineOf(item.entry))), h("span", { class: "caption wrap" }, tr("laws.excepted.reason", { reason: item.reason })));
      const row = h("li", { class: "law-row", "data-id": item.entry.id }, h("span", { class: "law-lock" }, icon("lock")), body);
      if (mine) {
        row.append(h("div", { class: "law-actions" }, button({ label: tr("laws.except.undo"), variant: "flat", size: "sm", onClick: async () => {
          if (await write(`/exceptions/${enc(item.exception)}/remove`, {})) {
            toast({ message: tr("laws.except.removed") });
            await load({ silent: true });
          }
        } })));
      } else body.append(h("a", { class: "caption", href: folderHref(item.declared_in) }, labelOf(item.declared_in)));
      return row;
    }));
    return h("section", { class: "group law-group" }, h("header", null, h("div", null, h("h3", null, tr("laws.excepted")))), list);
  }

  function openExceptionDialog(entry) {
    const reason = textarea({ rows: 3, maxlength: "400" });
    const err = h("span", { class: "err", role: "alert" });
    const confirm = button({ label: tr("laws.except.confirm"), variant: "suggested", onClick: async () => {
      if (!reason.value.trim()) {
        err.textContent = tr("laws.except.required");
        reason.setAttribute("aria-invalid", "true");
        reason.focus();
        return;
      }
      confirm.disabled = true;
      const result = await write("/exceptions", { target_space: entry.owner, target_item: entry.id, reason: reason.value.trim() });
      confirm.disabled = false;
      if (!result) return;
      dialog.close();
      toast({ message: tr("laws.except.done") });
      await load({ silent: true });
    } });
    const dialog = openDialog({
      title: tr("laws.except.title"),
      body: [h("p", { class: "law-quote wrap" }, plainSummary(lineOf(entry))), h("p", { class: "caption" }, tr("laws.except.text", { name: labelOf(entry.owner) })), field({ label: tr("laws.except.reason"), control: reason }), err],
      footer: [button({ label: tr("laws.cancel"), onClick: () => dialog.close() }), confirm],
    });
  }

  // ---- link from another folder ---------------------------------------------------------------
  async function openLinkDialog() {
    let items;
    try {
      items = (await ctx.api.get(`${base}/catalogue`, { signal: ctx.signal })).items.filter((item) => item.kind === "law");
    } catch (error) {
      toast({ message: messageOf(error) });
      return;
    }
    const filter = input("search", { "aria-label": tr("laws.link.filter"), placeholder: tr("laws.link.filter") });
    const list = h("ul", { class: "boxed law-list law-catalogue" });
    const paint = () => {
      const needle = filter.value.trim().toLowerCase();
      const shown = items.filter((item) => !needle || `${item.text} ${item.space_label}`.toLowerCase().includes(needle)).slice(0, 100);
      list.replaceChildren(...(shown.length ? shown.map((item) => h("li", { class: "law-row activatable" }, h("button", { type: "button", class: "law-pick", onclick: async () => {
        if (await write("/links", { target_space: item.space, target_item: item.id })) {
          dialog.close();
          toast({ message: tr("laws.link.done") });
          await load({ silent: true });
        }
      } }, h("span", { class: "law-text wrap clamp-3" }, shortTitle(plainSummary(item.text), 400)), h("span", { class: "caption wrap" }, item.space_label)))) : [h("li", { class: "law-row muted-row" }, h("span", { class: "caption" }, tr("laws.link.empty")))]));
    };
    filter.addEventListener("input", paint);
    paint();
    const dialog = openDialog({ title: tr("laws.link.title"), body: [h("p", { class: "caption" }, tr("laws.link.text")), filter, list] });
  }

  // ---- why is this here -----------------------------------------------------------------------
  function closePopover() {
    if (!popover) return;
    popover.el.remove();
    document.removeEventListener("pointerdown", popover.outside, true);
    popover = null;
  }

  function showWhy(entry, anchor) {
    const same = popover?.anchor === anchor;
    closePopover();
    if (same) return;
    const src = entry.source ? data.sources?.[entry.source] : null;
    const via = entry.owner === data.general && !data.is_general ? "general" : entry.via === "own" ? "own" : entry.via === "linked" ? "linked" : entry.via === "child" ? "child" : "inherited";
    const el = h("div", { class: "law-pop", role: "dialog", "aria-label": tr("laws.why.title"), tabindex: "-1" },
      h("h4", null, tr("laws.why.title")),
      h("p", { class: "wrap" }, tr("laws.why.owner", { name: labelOf(entry.owner) })),
      h("p", { class: "caption" }, tr(`laws.why.${via}`)),
      src ? h("p", { class: "caption wrap" }, `${tr("laws.why.source")} `, h("a", { href: ctx.router.href({ view: "folder", folder: src.space, tab: "memory", rest: [src.note_id] }) }, tr("laws.why.source.open", { id: String(src.note_id).slice(0, 12) }))) : h("p", { class: "caption" }, entry.source ? entry.source : tr("laws.why.nosource")),
      entry.changed_at ? h("p", { class: "caption" }, tr("laws.why.changed", { date: ctx.i18n.date(entry.changed_at * 1000) })) : null,
      entry.owner !== space ? h("a", { class: "caption", href: folderHref(entry.owner) }, tr("laws.why.folder")) : null);
    document.body.append(el);
    const box = anchor.getBoundingClientRect();
    const width = Math.min(320, innerWidth - 16);
    el.style.width = `${width}px`;
    el.style.left = `${Math.max(8, Math.min(innerWidth - width - 8, box.right - width))}px`;
    const below = box.bottom + 6;
    el.style.top = `${below + el.offsetHeight > innerHeight - 8 ? Math.max(8, box.top - el.offsetHeight - 6) : below}px`;
    const outside = (event) => {
      if (!el.contains(event.target) && !anchor.contains(event.target)) closePopover();
    };
    document.addEventListener("pointerdown", outside, true);
    el.addEventListener("keydown", (event) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        closePopover();
        anchor.focus();
      }
    });
    popover = { el, anchor, outside };
    el.focus();
  }

  // ---- legacy notes ---------------------------------------------------------------------------
  function legacyGroup(notes) {
    const list = h("ul", { class: "boxed law-list" }, notes.map((note) => {
      const preview = String(note.text || "").trim();
      const body = h("div", { class: "law-body" },
        h("span", { class: "law-note-title wrap" }, plainSummary(note.title) || note.note_id),
        h("span", { class: "caption wrap" }, [tr(`laws.legacy.kind.${note.kind}`), note.space !== space ? tr("laws.legacy.from", { name: labelOf(note.space) }) : ""].filter(Boolean).join(" · ")),
        h("span", { class: "law-note-preview clamp-3" }, plainSummary(preview)));
      if (note.truncated || note.included === false) body.append(h("span", { class: "law-flag" }, icon("warn"), tr("laws.legacy.cut")));
      return h("li", { class: "law-row" }, body, h("div", { class: "law-actions always" }, button({ label: tr("laws.legacy.sort"), ariaLabel: tr("laws.legacy.sort.label", { title: note.title || note.note_id }), variant: "default", size: "sm", onClick: () => openNote(note) })));
    }));
    const body = h("div", null, h("p", { class: "caption law-legacy-sub" }, tr("laws.legacy.sub")), list);
    return collapsible("legacy", tr("laws.legacy.title"), notes.length, body);
  }

  function openNote(note) {
    const text = h("div", { class: "law-note-text", tabindex: "0", role: "region", "aria-label": note.title || note.note_id }, String(note.text || ""));
    const passage = h("blockquote", { class: "law-passage wrap" });
    const hint = h("p", { class: "caption law-msg" }, tr("laws.promote.select"));
    const mk = (kindName, label) => button({ label, variant: kindName === "law" ? "suggested" : "default", disabled: true, onClick: () => promote(kindName) });
    const toLaw = mk("law", tr("laws.promote.law"));
    const toTodo = mk("todo", tr("laws.promote.todo"));
    let current = "";
    const update = () => {
      current = selectedPassage(text, getSelection());
      const words = countWords(current);
      passage.textContent = current;
      passage.hidden = !current;
      const long = words > WORD_LIMIT;
      hint.textContent = !current ? tr("laws.promote.select") : long ? tr("laws.promote.long") : tr("laws.words", { n: words, max: WORD_LIMIT });
      hint.classList.toggle("bad", long);
      toLaw.disabled = !current || long;
      toTodo.disabled = !current;
    };
    async function promote(to) {
      if (!current) return;
      const passageText = current;
      if (to === "todo") {
        const made = await postTicket(passageText, `${passageText}\n\n${tr("laws.promote.body", { id: note.note_id, name: labelOf(note.space) })}`);
        if (made) toast({ message: tr("laws.promote.done.todo") });
        return;
      }
      const result = await write("/promote", { note_id: note.note_id, kind: "law", passage: passageText });
      if (result) {
        toast({ message: tr("laws.promote.done.law") });
        getSelection()?.removeAllRanges();
        update();
        load({ silent: true });
      }
    }
    document.addEventListener("selectionchange", update);
    openDialog({
      title: note.title || note.note_id,
      wide: true,
      body: [text, passage, hint],
      footer: [toTodo, toLaw],
      onClose: () => document.removeEventListener("selectionchange", update),
    });
    passage.hidden = true;
  }

  // ---- go -------------------------------------------------------------------------------------
  const flush = () => {
    for (const record of [...pending.values()]) record.commit?.();
  };
  addEventListener("pagehide", flush);
  load();
  return () => {
    disposed = true;
    flush();
    closePopover();
    removeEventListener("pagehide", flush);
  };
}
