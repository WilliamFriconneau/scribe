// SPDX-License-Identifier: AGPL-3.0-only
// The composer: auto-growing text area, Enter sends on desktop (Shift+Enter is a new line, Ctrl or
// Cmd+Enter always sends), a round send button that becomes Stop during a run, a law button, an
// attach button with drag and drop and paste, a tray of pending attachments, the queue of messages
// waiting for the current reply, suggestion chips and an honest disabled dictation button. The
// send button keeps the focus in the text area so the virtual keyboard stays up and the layout
// does not move under the finger.

import { h } from "../../core/dom.js";
import { icon } from "../../icons.js";

export const MAX_CHARS = 4000;
const COUNT_FROM = 3500;
const MAX_ROWS_PX = 160;
const FOLD_KEY = "scribe.chat.chips.folded";
export const ACCEPT = ".txt,.log,.md,.csv,.tsv,.json,.yaml,.yml,.xml,.rs,.js,.mjs,.ts,.tsx,.py,.css,.html,.sh,.sql,.toml,.ini,.pdf,.png,.jpg,.jpeg,.gif,.webp";

function readDraft(key) {
  try {
    return localStorage.getItem(key) || "";
  } catch {
    return "";
  }
}

function writeDraft(key, value) {
  try {
    if (value) localStorage.setItem(key, value);
    else localStorage.removeItem(key);
  } catch {
    /* storage blocked: the draft lives only in the field */
  }
}

/**
 * options: `tr`, `ui`, `placeholder`, `draftKey`, `suggestions` (strings), `onSend(text, attachmentIds)`,
 * `onStop()`, `onLaw(text)`, `onAttach(files)`, `onRemoveAttachment(key)`, `onQueueEdit(id, text)`,
 * `onQueueRemove(id)`, `formatSize(bytes)`, `desktopEnter()`.
 */
export function createComposer({
  tr,
  ui,
  placeholder,
  shortPlaceholder = placeholder,
  draftKey,
  suggestions = [],
  onSend,
  onStop,
  onLaw,
  onAttach,
  onRemoveAttachment,
  onQueueEdit,
  onQueueRemove,
  formatSize = (bytes) => `${bytes} B`,
  desktopEnter = () => matchMedia("(pointer: fine)").matches,
}) {
  const narrow = matchMedia("(max-width: 720px)");
  const input = h("textarea", { id: "chat-input", rows: "1", placeholder: narrow.matches ? shortPlaceholder : placeholder, "aria-label": placeholder, "aria-describedby": "chat-input-help", maxlength: String(MAX_CHARS + 200), enterkeyhint: desktopEnter() ? "enter" : "send", autocomplete: "off", spellcheck: "true" });
  const counter = h("span", { class: "count caption num", "aria-live": "polite", hidden: true });
  const help = h("span", { id: "chat-input-help", class: "sr-only" }, tr("chat.composer.help"));
  const send = ui.iconButton({ icon: "send", label: tr("chat.send"), variant: "suggested", circular: true, onClick: () => (state.running ? onStop?.() : submit()) });
  ui.keepFocusOnPress(send);
  const law = ui.iconButton({ icon: "law", label: tr("chat.law.add"), circular: true, onClick: () => onLaw?.(input.value.trim()) });
  ui.keepFocusOnPress(law);
  const attach = ui.iconButton({ icon: "clip", label: tr("chat.attach.add"), circular: true, onClick: () => fileInput.click() });
  ui.keepFocusOnPress(attach);
  const fileInput = h("input", { type: "file", multiple: true, class: "sr-only", tabindex: "-1", "aria-hidden": "true", accept: ACCEPT });
  fileInput.addEventListener("change", () => {
    const files = [...(fileInput.files || [])];
    fileInput.value = "";
    if (files.length) onAttach?.(files);
  });
  // Dictation: the dictation endpoint takes a key of its own (docs/voice.md) and no session, so the
  // browser cannot call it yet. Say so instead of drawing a button that does nothing.
  const dictate = ui.iconButton({ icon: "mic", label: tr("chat.dictate.off"), circular: true });
  dictate.setAttribute("aria-disabled", "true");
  dictate.setAttribute("data-tip", tr("chat.dictate.off.tip"));
  dictate.classList.add("is-off");
  dictate.addEventListener("click", (event) => {
    event.preventDefault();
    ui.toast({ message: tr("chat.dictate.off.tip") });
  });
  const box = h("div", { class: "composer" }, law, attach, input, counter, dictate, send);
  const queueBox = h("section", { class: "composer-queue", "aria-label": tr("chat.queue.label"), hidden: true });
  const attachTray = h("div", { class: "attach-tray", role: "group", "aria-label": tr("chat.attach.label"), hidden: true });
  // Quick chips stay at the bottom, above the field, whether or not there are messages. They fold
  // away with the toggle (the choice is remembered).
  const chipRow = h("div", { class: "suggest", role: "group", "aria-label": tr("chat.sugg") }, suggestions.map((text) => {
    const chip = h("button", { type: "button", class: "chip" }, h("span", null, text));
    chip.addEventListener("click", () => submit(text));
    return chip;
  }));
  const fold = h("button", { type: "button", class: "suggest-fold", "aria-controls": "chat-suggest" });
  const chips = h("div", { class: "suggest-wrap", id: "chat-suggest" }, chipRow);
  const folded = () => {
    try {
      return localStorage.getItem(FOLD_KEY) === "1";
    } catch {
      return false;
    }
  };
  function paintFold(on) {
    chips.classList.toggle("folded", on);
    fold.setAttribute("aria-expanded", String(!on));
    const label = tr(on ? "chat.sugg.show" : "chat.sugg.hide");
    fold.setAttribute("aria-label", label);
    fold.setAttribute("data-tip", label);
    fold.replaceChildren(icon(on ? "chevD" : "chevU"));
  }
  fold.addEventListener("click", () => {
    const on = !chips.classList.contains("folded");
    try {
      localStorage.setItem(FOLD_KEY, on ? "1" : "0");
    } catch {
      /* storage blocked: the choice lasts until the next load */
    }
    paintFold(on);
  });
  paintFold(folded());
  const status = h("div", { class: "composer-status", role: "status" });
  const dropHint = h("div", { class: "attach-drop", hidden: true }, icon("clip"), h("span", null, tr("chat.attach.drop")));
  const suggestBar = suggestions.length ? h("div", { class: "suggest-bar" }, chips, fold) : null;
  const el = h("div", { class: "composer-wrap" }, status, queueBox, suggestBar, attachTray, box, help, dropHint, fileInput);
  // The long hint names the folder: where it does not fit on one line, the short one is shown whole.
  const measure = document.createElement("canvas").getContext("2d");
  const paintHint = () => {
    const style = getComputedStyle(input);
    const room = input.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
    let fits = !input.clientWidth;
    if (!fits && measure) {
      measure.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
      fits = measure.measureText(placeholder).width <= room;
    }
    input.placeholder = !narrow.matches && fits ? placeholder : shortPlaceholder;
  };
  const sized = typeof ResizeObserver === "function" ? new ResizeObserver(paintHint) : null;
  sized?.observe(input);
  narrow.addEventListener("change", paintHint);

  const state = { running: false, disabled: null };
  let pendingAttachments = [];
  let queueItems = [];

  function readyIds() {
    return pendingAttachments.filter((item) => item.status === "ready" && item.id).map((item) => item.id);
  }

  function uploading() {
    return pendingAttachments.some((item) => item.status === "uploading");
  }

  function paintAttachments() {
    const hasAttachments = pendingAttachments.length > 0;
    attachTray.hidden = !hasAttachments;
    if (suggestBar) suggestBar.hidden = hasAttachments;
    if (!hasAttachments) {
      attachTray.replaceChildren();
      return;
    }
    const head = h("div", { class: "attach-head caption" }, tr("chat.attach.count", { n: pendingAttachments.length, max: 5 }));
    const list = h("ul", { class: "attach-list" }, pendingAttachments.map((item) => {
      const meta = item.status === "uploading"
        ? tr("chat.attach.uploading", { n: Math.round((item.progress || 0) * 100) })
        : `${formatSize(item.size)} · ${item.mime || ""}`;
      const remove = ui.iconButton({ icon: "x", label: tr("chat.attach.remove", { name: item.name }), circular: true, onClick: () => onRemoveAttachment?.(item.key) });
      const row = h("li", { class: "attach-chip", "data-attach-key": item.key, "aria-busy": String(item.status === "uploading") },
        icon("clip"),
        h("span", { class: "attach-info" }, h("span", { class: "attach-name wrap" }, item.name), h("span", { class: "caption attach-meta" }, meta)),
        remove);
      return row;
    }));
    attachTray.replaceChildren(head, list);
  }

  function openQueueEditor(item) {
    const area = ui.textarea({ rows: "4", maxlength: String(MAX_CHARS + 200), "aria-label": tr("chat.queue.edit.title") });
    area.value = item.text || "";
    const count = h("span", { class: "caption num", "aria-live": "polite" });
    const error = h("p", { class: "err", role: "alert" });
    const cancel = ui.button({ label: tr("a.cancel"), variant: "flat", onClick: () => dialog.close() });
    let dialog;
    const save = ui.button({ label: tr("chat.queue.save"), variant: "suggested", onClick: () => {
      const text = area.value.trim();
      if (onQueueEdit?.(item.id, text) === false) {
        error.textContent = tr("chat.queue.edit.failed");
        return;
      }
      dialog.close();
    } });
    const paintDialog = () => {
      count.textContent = tr("chat.count", { n: area.value.length, max: MAX_CHARS });
      count.classList.toggle("over", area.value.length > MAX_CHARS);
      const hasFile = Array.isArray(item.attachments) && item.attachments.length > 0;
      save.disabled = (!area.value.trim() && !hasFile) || area.value.length > MAX_CHARS;
    };
    dialog = ui.openDialog({
      title: tr("chat.queue.edit.title"),
      body: [h("p", { class: "caption" }, tr("chat.queue.edit.hint")), area, h("div", { class: "row-between" }, count), error],
      footer: [cancel, save],
      initialFocus: "textarea",
    });
    area.addEventListener("input", paintDialog);
    paintDialog();
    return dialog;
  }

  function paintQueue() {
    queueBox.hidden = queueItems.length === 0;
    if (!queueItems.length) {
      queueBox.replaceChildren();
      return;
    }
    const head = h("div", { class: "queue-head" }, icon("clock"), h("span", { class: "caption queue-title" }, tr("chat.queue.title", { n: queueItems.length })));
    const list = h("ul", { class: "queue-list" }, queueItems.map((item) => {
      const text = item.text || (item.attachments || []).map((file) => file.name).join(", ");
      const files = (item.attachments || []).length
        ? h("span", { class: "caption queue-files" }, icon("clip"), h("span", { class: "wrap" }, item.attachments.map((file) => file.name).join(", ")))
        : null;
      const edit = ui.iconButton({ icon: "edit", label: tr("chat.queue.edit"), circular: true, onClick: () => openQueueEditor(item) });
      const remove = ui.iconButton({ icon: "trash", label: tr("chat.queue.remove"), circular: true, onClick: () => onQueueRemove?.(item.id) });
      edit.disabled = Boolean(item.optimistic);
      remove.disabled = Boolean(item.optimistic);
      return h("li", { class: "queue-item", "data-queue-id": item.id },
        h("div", { class: "queue-body" }, h("span", { class: "queue-text wrap" }, text), files, item.optimistic ? h("span", { class: "caption" }, tr("chat.sending")) : null),
        h("div", { class: "queue-actions" }, edit, remove));
    }));
    queueBox.replaceChildren(head, list);
  }

  function grow() {
    input.style.height = "auto";
    input.style.height = `${Math.min(input.scrollHeight, MAX_ROWS_PX)}px`;
    input.style.overflowY = input.scrollHeight > MAX_ROWS_PX ? "auto" : "hidden";
  }

  function paint() {
    const text = input.value.trim();
    const over = input.value.length > MAX_CHARS;
    counter.hidden = input.value.length < COUNT_FROM;
    counter.textContent = tr("chat.count", { n: input.value.length, max: MAX_CHARS });
    counter.classList.toggle("over", over);
    const hasReady = readyIds().length > 0;
    send.disabled = state.running ? false : !((text || hasReady) && !uploading() && !over) || Boolean(state.disabled);
    const label = state.running ? tr("chat.stop") : tr("chat.send");
    send.setAttribute("aria-label", label);
    send.setAttribute("data-tip", label);
    send.replaceChildren(icon(state.running ? "stop" : "send"));
    send.classList.toggle("stop", state.running);
    law.disabled = !text;
    attach.disabled = Boolean(state.disabled);
  }

  function submit(textOverride) {
    const text = (textOverride ?? input.value).trim();
    if (text.length > MAX_CHARS || state.disabled || uploading()) return;
    const ids = readyIds();
    if (!text && !ids.length) return;
    if (onSend?.(text, ids) === false) return;
    if (textOverride === undefined) {
      input.value = "";
      writeDraft(draftKey, "");
      grow();
    }
    paint();
    input.focus({ preventScroll: true });
  }

  input.addEventListener("input", () => {
    writeDraft(draftKey, input.value);
    grow();
    paint();
  });
  input.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.isComposing) return;
    const modified = event.ctrlKey || event.metaKey;
    if (modified || (!event.shiftKey && desktopEnter())) {
      event.preventDefault();
      submit();
    }
  });

  // Drop or paste files anywhere on the composer.
  const hasFiles = (event) => Array.from(event.dataTransfer?.types || []).includes("Files");
  let dragDepth = 0;
  el.addEventListener("dragenter", (event) => {
    if (!hasFiles(event)) return;
    event.preventDefault();
    dragDepth += 1;
    el.classList.add("dragging");
    dropHint.hidden = false;
  });
  el.addEventListener("dragover", (event) => {
    if (!hasFiles(event)) return;
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
  });
  el.addEventListener("dragleave", (event) => {
    if (!hasFiles(event)) return;
    dragDepth = Math.max(0, dragDepth - 1);
    if (!dragDepth) {
      el.classList.remove("dragging");
      dropHint.hidden = true;
    }
  });
  el.addEventListener("drop", (event) => {
    if (!hasFiles(event)) return;
    event.preventDefault();
    dragDepth = 0;
    el.classList.remove("dragging");
    dropHint.hidden = true;
    const files = [...(event.dataTransfer?.files || [])];
    if (files.length) onAttach?.(files);
  });
  el.addEventListener("paste", (event) => {
    const files = [...(event.clipboardData?.files || [])];
    if (!files.length) return;
    event.preventDefault();
    onAttach?.(files);
  });

  input.value = readDraft(draftKey);
  grow();
  paint();
  paintAttachments();
  paintQueue();

  return {
    el,
    input,
    focus: () => input.focus({ preventScroll: true }),
    /** While a run is in progress the send button is Stop. */
    setRunning(on) {
      state.running = on;
      paint();
    },
    /** `reason` is a sentence shown above the field (offline, signed out) or null. */
    setDisabled(reason) {
      state.disabled = reason;
      status.replaceChildren(...(reason ? [h("span", { class: "status" }, h("span", { class: "dot warn", "aria-hidden": "true" }), reason)] : []));
      paint();
    },
    /** Pending attachment entries: key, name, size, mime, status ("uploading"|"ready"), progress, id. */
    setAttachments(items) {
      pendingAttachments = Array.isArray(items) ? [...items] : [];
      paintAttachments();
      paint();
    },
    /** Messages waiting for the current turn: id, text, attachments, optional optimistic flag. */
    setQueue(items) {
      queueItems = Array.isArray(items) ? [...items] : [];
      paintQueue();
    },
    setText(text) {
      input.value = text;
      writeDraft(draftKey, text);
      grow();
      paint();
    },
    submit,
    destroy() {
      narrow.removeEventListener("change", paintHint);
      sized?.disconnect();
      writeDraft(draftKey, input.value);
    },
  };
}
