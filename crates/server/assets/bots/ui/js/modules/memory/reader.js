// SPDX-License-Identifier: AGPL-3.0-only
// Note reader, editor, history and the actions on one note (pin, tags, move, retire).
import { pickFolder } from "../shared/picker.js";
import { tagEditor } from "../shared/tags.js";
import { notesApi } from "./data.js";
import { longDate, plainSummary } from "../../core/text.js";

/** The person asked for something the server refuses: one sentence, from the error code. */
export function describeError(tx, error) {
  if (error?.offline) return tx("memory.err.offline");
  if (error?.status === 403) return tx("memory.err.scope");
  if (error?.status === 404) return tx("memory.err.gone");
  if (error?.code === "conflict") return tx("memory.err.conflict");
  return error?.message ? tx("memory.err.refused", { why: error.message }) : tx("memory.err.generic");
}

const isMac = () => /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);

export function createReader({ ctx, tx, data, suggestions, onChanged, onClose, onOpen }) {
  const { ui } = ctx;
  const { h, icon } = ui;
  const lang = () => ctx.i18n.lang;
  const root = h("section", { class: "reader", "aria-label": tx("memory.reader.label") });
  let note = null;
  let editing = null;
  let controller = null;
  let treeCache = null;

  const say = (message, undo) => ctx.toast({ message, undo });
  const fail = (error) => say(describeError(tx, error));

  async function tree() {
    treeCache ??= (await ctx.api.tree()).tree || [];
    return treeCache;
  }

  function bar(title, ...end) {
    const back = ui.iconButton({ icon: "arrowL", label: tx("memory.back"), onClick: () => leave() });
    return h("header", { class: "hb reader-bar" }, back, h("h2", { class: "title clamp-1" }, title), h("div", { class: "end" }, end));
  }

  // ---- reading ---------------------------------------------------------------------------
  // The server shortens a long first line into the title. On its own page a note shows the whole line;
  // a very long one is a paragraph, which then stays in the text.
  function heading(current) {
    const lines = current.body.split("\n");
    const first = lines.findIndex((line) => line.trim());
    const asStored = { title: current.title, text: current.body };
    if (first < 0) return { title: current.title, text: "" };
    const head = lines[first].trim().replace(/^#+\s*/, "");
    const cut = current.title.endsWith("…");
    if (!head || !(head === current.title || (cut && head.startsWith(current.title.slice(0, -1))))) return asStored;
    return { title: head, text: lines.slice(first + 1).join("\n").replace(/^\n+/, "") };
  }

  function draw() {
    const retired = note.status === "retired";
    const pin = ui.iconButton({ icon: "pin", label: note.pinned ? tx("memory.unpin") : tx("memory.pin"), ariaPressed: note.pinned, onClick: () => togglePin(), disabled: retired });
    if (note.pinned) pin.classList.add("on");
    const edit = ui.button({ label: tx("memory.edit"), icon: "edit", variant: "flat", onClick: () => startEdit(), disabled: retired });
    const more = ui.iconButton({ icon: "more", label: tx("memory.more"), ariaHasPopup: "menu", onClick: (event) => openMore(event.currentTarget) });
    const tags = h("div", { class: "note-tags" }, note.tags.map((tag) => ui.chip({ label: tag, icon: "tag" })), ui.button({ label: tx("memory.tags.edit"), icon: "edit", variant: "flat", size: "sm", onClick: () => editTags() }));
    const { title, text } = heading(note);
    const where = h("a", { class: "chip outline", href: ctx.router.href({ view: "folder", folder: note.space, tab: "memory" }), "data-tip": note.path.join(" / ") }, icon("folder"), h("span", null, note.space_label));
    const dates = h("p", { class: "caption note-dates" }, tx("memory.dates", { updated: longDate(note.updated_at, lang()), created: longDate(note.created_at, lang()) }), note.version > 1 ? ` · ${tx("memory.version", { n: note.version })}` : "");
    root.replaceChildren(
      bar(tx("memory.reader.title"), pin, edit, more),
      h("div", { class: "reader-body", tabindex: "0", role: "region", "aria-label": tx("memory.reader.label") },
        retired ? ui.banner({ kind: "warn", text: tx("memory.retired.banner"), action: { label: tx("memory.restore"), onClick: () => restore() } }) : null,
        h("h3", { class: title.length > 200 ? "note-title long" : "note-title" }, plainSummary(title) || tx("memory.untitled")),
        h("div", { class: "note-meta" }, where, dates),
        tags,
        text.trim() ? h("div", { class: "note-text" }, text) : null,
        note.versions > 1 ? ui.button({ label: tx("memory.history.open", { n: note.versions }), icon: "history", variant: "flat", onClick: () => openHistory() }) : null,
      ),
    );
  }

  function openMore(anchor) {
    const retired = note.status === "retired";
    ui.openMenu(anchor, [
      { label: tx("memory.move"), icon: "move", onSelect: () => moveNote(), disabled: retired },
      { label: tx("memory.history"), icon: "history", onSelect: () => openHistory() },
      { label: tx("memory.copy"), icon: "clip", onSelect: () => copyText() },
      "-",
      retired ? { label: tx("memory.restore"), icon: "refresh", onSelect: () => restore() } : { label: tx("memory.retire"), icon: "trash", danger: true, onSelect: () => retire() },
    ], { align: "end", label: tx("memory.more") });
  }

  async function copyText() {
    try {
      await navigator.clipboard.writeText(note.body);
      say(tx("memory.copied"));
    } catch {
      say(tx("memory.copy.failed"));
    }
  }

  async function togglePin() {
    const next = !note.pinned;
    try {
      note = (await data.pin(note.id, next)).note ?? note;
      draw();
      onChanged();
      say(next ? tx("memory.pinned") : tx("memory.unpinned"));
    } catch (error) {
      fail(error);
    }
  }

  async function retire() {
    const id = note.id;
    try {
      await data.retire(id, tx("memory.retire.reason"));
    } catch (error) {
      return fail(error);
    }
    onChanged();
    onClose();
    say(tx("memory.retired"), async () => {
      try {
        await data.restore(id);
        onChanged();
      } catch (error) {
        fail(error);
      }
    });
  }

  async function restore() {
    try {
      note = (await data.restore(note.id)).note ?? note;
      draw();
      onChanged();
      say(tx("memory.restored"));
    } catch (error) {
      fail(error);
    }
  }

  async function moveNote(allowPersonal = false, destination = null) {
    let to = destination;
    if (!to) {
      let nodes;
      try {
        nodes = await tree();
      } catch (error) {
        return fail(error);
      }
      to = await pickFolder({ ctx, tx, nodes, current: note.space, title: tx("memory.move.title"), hint: tx("memory.move.hint"), confirmLabel: tx("memory.move.confirm") });
      if (!to) return null;
    }
    const from = note.space;
    const id = note.id;
    try {
      const result = await data.move(id, to, allowPersonal ? { allow_personal: true } : {});
      const label = result.label ?? to;
      onChanged();
      onClose();
      say(tx("memory.moved", { to: nodeLabel(to) || label }), async () => {
        try {
          await notesApi(ctx.api, to).move(id, from);
          onChanged();
        } catch (error) {
          fail(error);
        }
      });
    } catch (error) {
      if (error.code === "personal_data" && !allowPersonal) {
        const sure = await confirmDialog({ title: tx("memory.personal.title"), text: tx("memory.personal.text"), confirm: tx("memory.personal.move") });
        if (sure) return moveNote(true, to);
        return null;
      }
      fail(error);
    }
    return null;
  }

  function nodeLabel(id) {
    const find = (list) => {
      for (const node of list) {
        if (node.id === id) return node.label;
        const inner = find(node.children || []);
        if (inner) return inner;
      }
      return "";
    };
    return find(treeCache || []);
  }

  function confirmDialog({ title, text, confirm, danger = false }) {
    const yes = ui.button({ label: confirm, variant: danger ? "destructive" : "suggested" });
    const no = ui.button({ label: ctx.t("a.cancel") });
    const dialog = ui.openDialog({ title, body: h("p", null, text), footer: [no, yes] });
    no.addEventListener("click", () => dialog.close(false));
    yes.addEventListener("click", () => dialog.close(true));
    return dialog.closed.then(Boolean);
  }

  function editTags() {
    const editor = tagEditor({ ctx, tx, tags: note.tags, suggestions: suggestions() });
    const save = ui.button({ label: tx("memory.save"), variant: "suggested" });
    const cancel = ui.button({ label: ctx.t("a.cancel") });
    const dialog = ui.openDialog({ title: tx("memory.tags.title"), body: editor.el, footer: [cancel, save], initialFocus: ".tag-entry" });
    cancel.addEventListener("click", () => dialog.close());
    save.addEventListener("click", async () => {
      save.classList.add("pending");
      try {
        const result = await data.tags(note.id, editor.get());
        note = result.note ?? note;
        dialog.close();
        draw();
        onChanged();
        if (result.normalized?.length || result.warnings?.length) say(tx("memory.tags.normalized"));
      } catch (error) {
        save.classList.remove("pending");
        fail(error);
      }
    });
  }

  async function openHistory() {
    const body = h("div", { class: "history" }, ui.skeleton({ rows: 3 }));
    const dialog = ui.openDialog({ title: tx("memory.history"), body, wide: true });
    try {
      const { versions } = await data.history(note.id);
      const detail = h("pre", { class: "version-text", tabindex: "0", "aria-label": tx("memory.history.text") });
      const restoreButton = ui.button({ label: tx("memory.history.restore"), icon: "refresh", variant: "suggested", disabled: true });
      let shown = null;
      const rows = [...versions].reverse().map((version) => {
        const item = h("button", { type: "button", class: "row-hit version" }, h("span", { class: "body" }, h("span", { class: "rt" }, tx("memory.version", { n: version.version }), version.current ? ` · ${tx("memory.history.current")}` : ""), h("span", { class: "rs" }, longDate(version.at, lang()))));
        item.addEventListener("click", () => {
          shown = version;
          detail.textContent = version.body;
          restoreButton.disabled = Boolean(version.current);
          for (const other of body.querySelectorAll(".version")) other.setAttribute("aria-current", String(other === item));
        });
        return h("li", { class: "row activatable" }, item);
      });
      restoreButton.addEventListener("click", async () => {
        try {
          note = (await data.edit(note.id, { text: shown.body, reason: tx("memory.history.reason", { n: shown.version }), tags: shown.tags, expected_version: note.version })).note ?? note;
          dialog.close();
          draw();
          onChanged();
          say(tx("memory.saved"));
        } catch (error) {
          fail(error);
        }
      });
      body.replaceChildren(h("div", { class: "history-grid" }, ui.boxedList(rows, { label: tx("memory.history") }), h("div", { class: "history-detail" }, detail, restoreButton)));
      body.querySelector(".version")?.click();
    } catch (error) {
      body.replaceChildren(ui.banner({ kind: "danger", text: describeError(tx, error) }));
    }
  }

  // ---- editing -----------------------------------------------------------------------------
  function startEdit(fresh = false) {
    const original = fresh ? "" : note.body;
    const area = ui.textarea({ class: "entry note-area", rows: 12, "aria-label": tx("memory.edit.text"), placeholder: tx("memory.edit.placeholder"), spellcheck: "true" });
    area.value = original;
    const editor = tagEditor({ ctx, tx, tags: fresh ? [] : note.tags, suggestions: suggestions() });
    const error = h("div", { class: "edit-error", role: "alert" });
    const save = ui.button({ label: tx("memory.save"), variant: "suggested", onClick: () => submit(false) });
    const cancel = ui.button({ label: ctx.t("a.cancel"), variant: "flat", onClick: () => discard() });
    const dirty = () => area.value !== original || JSON.stringify(editor.get()) !== JSON.stringify(fresh ? [] : note.tags);
    editing = { dirty };
    const hint = h("p", { class: "caption" }, tx("memory.edit.hint"), " ", h("kbd", null, isMac() ? "⌘ Enter" : "Ctrl Enter"), " ", tx("memory.edit.hint.save"));

    async function submit(allowPersonal) {
      const text = area.value;
      if (!text.trim()) {
        error.replaceChildren(ui.banner({ kind: "danger", text: tx("memory.edit.empty"), inline: true }));
        area.focus();
        return;
      }
      save.classList.add("pending");
      error.replaceChildren();
      try {
        let id;
        if (fresh) {
          const result = await data.create({ text, tags: editor.get(), allow_personal: allowPersonal });
          id = result.id;
          if (result.outcome === "duplicate") say(tx("memory.duplicate"));
          else say(tx("memory.created"));
        } else {
          const result = await data.edit(note.id, { text, reason: tx("memory.edit.reason"), tags: editor.get(), expected_version: note.version, allow_personal: allowPersonal });
          id = result.note?.id ?? note.id;
          say(tx("memory.saved"));
        }
        editing = null;
        onChanged();
        // The address names the note, so a reload or a shared link opens it.
        if (!note || id !== note.id) onOpen(id);
        else await open(id);
      } catch (failure) {
        save.classList.remove("pending");
        if (failure.code === "personal_data" && !allowPersonal) {
          const sure = await confirmDialog({ title: tx("memory.personal.title"), text: tx("memory.personal.text"), confirm: tx("memory.personal.write") });
          if (sure) return submit(true);
          return;
        }
        if (failure.code === "conflict") {
          error.replaceChildren(ui.banner({ kind: "warn", text: tx("memory.err.conflict"), inline: true, action: { label: tx("memory.conflict.reload"), onClick: async () => {
            const latest = await data.read(note.id);
            note = latest.note;
            area.value = `${area.value}\n\n---\n${note.body}`;
            error.replaceChildren();
          } } }));
          return;
        }
        error.replaceChildren(ui.banner({ kind: "danger", text: describeError(tx, failure), inline: true }));
      }
    }

    async function discard() {
      if (dirty() && !(await confirmDialog({ title: tx("memory.discard.title"), text: tx("memory.discard.text"), confirm: tx("memory.discard.confirm"), danger: true }))) return;
      editing = null;
      if (fresh) leave(true);
      else draw();
    }

    root.replaceChildren(
      bar(fresh ? tx("memory.new") : tx("memory.edit.title"), cancel, save),
      h("div", { class: "reader-body edit", role: "region", "aria-label": fresh ? tx("memory.new") : tx("memory.edit.title") }, area, hint, h("div", { class: "field" }, h("span", { class: "label" }, tx("memory.tags")), editor.el), error),
    );
    area.addEventListener("keydown", (event) => {
      const mod = event.ctrlKey || event.metaKey;
      if (mod && (event.key === "Enter" || event.key.toLowerCase() === "s")) {
        event.preventDefault();
        submit(false);
      } else if (event.key === "Escape") {
        event.preventDefault();
        discard();
      }
    });
    area.focus();
    if (!fresh) area.setSelectionRange(area.value.length, area.value.length);
  }

  // ---- entry points ----------------------------------------------------------------------------
  async function leave(force = false) {
    if (editing?.dirty() && !force && !(await confirmDialog({ title: tx("memory.discard.title"), text: tx("memory.discard.text"), confirm: tx("memory.discard.confirm"), danger: true }))) return;
    editing = null;
    onClose();
  }

  async function open(id) {
    controller?.abort();
    controller = new AbortController();
    const { signal } = controller;
    root.replaceChildren(bar(tx("memory.reader.title")), h("div", { class: "reader-body" }, ui.skeleton({ rows: 4 })));
    try {
      note = (await data.read(id, { signal })).note;
      editing = null;
      draw();
    } catch (error) {
      if (error?.name === "AbortError") return;
      root.replaceChildren(bar(tx("memory.reader.title")), h("div", { class: "reader-body" }, ui.statusPage({ icon: "notes", title: tx("memory.gone.title"), text: describeError(tx, error), action: { label: tx("memory.back"), onClick: () => onClose(), variant: "default" } })));
    }
  }

  return {
    el: root,
    open,
    openNew() {
      controller?.abort();
      startEdit(true);
    },
    close() {
      controller?.abort();
      editing = null;
      note = null;
    },
    get dirty() {
      return Boolean(editing?.dirty());
    },
    get current() {
      return note;
    },
  };
}
