// SPDX-License-Identifier: AGPL-3.0-only
// Rules from the chat: the message menu (copy, add as a law, as a truth, as a todo, retry), the
// law dialog (passage, counter, where it applies, date) and the calls it makes. A law is created
// with the message as its source; the toast offers Undo, which retires the new item again.

import { h } from "../../core/dom.js";
import { plainText } from "./events.js";

export const LAW_MAX = 1200;
const TITLE_MAX = 240;

/** Text selected inside `root`, or "". Read it before a press moves focus: a click clears it. */
export function selectionWithin(root) {
  const selection = globalThis.getSelection?.();
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) return "";
  const range = selection.getRangeAt(0);
  if (!root.contains(range.commonAncestorContainer)) return "";
  return selection.toString().trim();
}

/** Money and number formatting follow the interface language. */
export function createFormatters(i18n) {
  return {
    number: (value) => i18n.number(value),
    cost: (value) => new Intl.NumberFormat(i18n.lang, { style: "currency", currency: "USD", minimumFractionDigits: 2, maximumFractionDigits: value < 0.1 ? 4 : 2 }).format(value),
    time: (seconds) => i18n.date(seconds * 1000, { hour: "2-digit", minute: "2-digit" }),
    day: (date) => i18n.date(date, { dateStyle: "long" }),
  };
}

export function createRules(ctx, { folderId, folderLabel, folderHref, onLawsChanged }) {
  const { ui } = ctx;
  const tr = ctx.t;
  const fmt = createFormatters(ctx.i18n);
  let remembered = "";

  const copy = async (text) => {
    try {
      await navigator.clipboard.writeText(text);
      ui.toast({ message: tr("chat.copied") });
    } catch {
      ui.toast({ message: tr("chat.copy.failed") });
    }
  };

  /** Dialog: edit the passage, see where it will apply, save it. */
  function openLawDialog({ kind, text, source }) {
    const isLaw = kind === "law";
    const area = ui.textarea({ rows: "5", maxlength: String(LAW_MAX + 400), "aria-label": tr(isLaw ? "chat.law.field" : "chat.truth.field") });
    area.value = text.slice(0, LAW_MAX);
    const count = h("span", { class: "caption num", "aria-live": "polite" });
    const error = h("p", { class: "err", role: "alert" });
    const where = h("p", { class: "caption" }, tr(isLaw ? "chat.law.where" : "chat.truth.where", { name: folderLabel }), " ", tr("chat.law.dated", { date: fmt.day(new Date()) }));
    const paint = () => {
      count.textContent = tr("chat.count", { n: area.value.length, max: LAW_MAX });
      count.classList.toggle("over", area.value.length > LAW_MAX);
      save.disabled = !area.value.trim() || area.value.length > LAW_MAX;
    };
    const cancel = ui.button({ label: tr("a.cancel"), variant: "flat", onClick: () => dialog.close() });
    const save = ui.button({ label: tr(isLaw ? "chat.law.save" : "chat.truth.save"), variant: "suggested", onClick: async () => {
      error.textContent = "";
      save.classList.add("pending");
      try {
        const answer = await ctx.api.post(`spaces/${encodeURIComponent(folderId)}/laws/items`, { kind, text: area.value.trim(), ...(source ? { source } : {}) });
        dialog.close();
        const item = answer?.item;
        ui.toast({
          message: tr(isLaw ? "chat.law.added" : "chat.truth.added"),
          undo: item?.id ? async () => {
            try {
              await ctx.api.post(`spaces/${encodeURIComponent(folderId)}/laws/items/${encodeURIComponent(item.id)}/retire`, { reason: "undone from the chat" });
              ui.toast({ message: tr("chat.law.undone") });
            } catch {
              ui.toast({ message: tr("chat.law.undo.failed") });
            }
            onLawsChanged?.();
          } : undefined,
        });
        onLawsChanged?.();
      } catch (failure) {
        error.textContent = failure.offline ? tr("chat.err.offline") : failure.message || tr("chat.law.failed");
        save.classList.remove("pending");
        area.focus();
      }
    } });
    const dialog = ui.openDialog({
      title: tr(isLaw ? "chat.law.title" : "chat.truth.title"),
      body: [h("p", { class: "caption" }, tr(isLaw ? "chat.law.hint" : "chat.truth.hint")), area, h("div", { class: "row-between" }, count), where, error],
      footer: [cancel, save],
      initialFocus: "textarea",
    });
    area.addEventListener("input", paint);
    paint();
    return dialog;
  }

  async function addTodo(text) {
    const first = text.split("\n").map((line) => line.trim()).find(Boolean) || text;
    try {
      await ctx.api.post(`spaces/${encodeURIComponent(folderId)}/tickets`, { title: first.slice(0, TITLE_MAX), ...(text.length > first.length ? { body: text.slice(0, 4000) } : {}) });
      ui.toast({ message: tr("chat.todo.added") });
    } catch (failure) {
      ui.toast({ message: failure.offline ? tr("chat.err.offline") : tr("chat.todo.failed") });
    }
  }

  return {
    rememberSelection(root) {
      remembered = selectionWithin(root);
    },
    copy,
    openLawDialog,
    addTodo,
    /** Menu of a message. `retry` is a function or null. */
    openMenu(message, anchor, { retry } = {}) {
      const passage = remembered;
      remembered = "";
      const text = passage || plainText(message);
      const has = Boolean(text);
      const items = [
        { label: tr("chat.msg.copy"), icon: "copy", onSelect: () => copy(text), disabled: !has },
        "-",
        { label: tr("chat.msg.law"), icon: "law", onSelect: () => openLawDialog({ kind: "law", text, source: message.id ? `message:${message.id}` : null }), disabled: !has },
        { label: tr("chat.msg.truth"), icon: "truth", onSelect: () => openLawDialog({ kind: "truth", text, source: message.id ? `message:${message.id}` : null }), disabled: !has },
        { label: tr("chat.msg.todo"), icon: "todo", onSelect: () => addTodo(text), disabled: !has },
      ];
      if (retry) items.push("-", { label: tr("chat.msg.retry"), icon: "refresh", onSelect: retry });
      return ui.openMenu(anchor, items, { label: tr("chat.msg.actions"), align: "end" });
    },
    folderHref,
  };
}
