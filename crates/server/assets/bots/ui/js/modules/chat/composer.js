// SPDX-License-Identifier: AGPL-3.0-only
// The composer: auto-growing text area, Enter sends on desktop (Shift+Enter is a new line, Ctrl or
// Cmd+Enter always sends), a round send button that becomes Stop during a run, a law button, an
// honest disabled dictation button, suggestion chips. The send button keeps the focus in the text
// area so the virtual keyboard stays up and the layout does not move under the finger.

import { h } from "../../core/dom.js";
import { icon } from "../../icons.js";

export const MAX_CHARS = 4000;
const COUNT_FROM = 3500;
const MAX_ROWS_PX = 160;
const FOLD_KEY = "scribe.chat.chips.folded";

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
 * options: `tr`, `ui`, `placeholder`, `draftKey`, `suggestions` (strings), `onSend(text)`, `onStop()`,
 * `onLaw(text)` (opens the law dialog with the text), `desktopEnter()` (true when Enter sends).
 */
export function createComposer({ tr, ui, placeholder, shortPlaceholder = placeholder, draftKey, suggestions = [], onSend, onStop, onLaw, desktopEnter = () => matchMedia("(pointer: fine)").matches }) {
  const narrow = matchMedia("(max-width: 720px)");
  const input = h("textarea", { id: "chat-input", rows: "1", placeholder: narrow.matches ? shortPlaceholder : placeholder, "aria-label": placeholder, "aria-describedby": "chat-input-help", maxlength: String(MAX_CHARS + 200), enterkeyhint: desktopEnter() ? "enter" : "send", autocomplete: "off", spellcheck: "true" });
  const counter = h("span", { class: "count caption num", "aria-live": "polite", hidden: true });
  const help = h("span", { id: "chat-input-help", class: "sr-only" }, tr("chat.composer.help"));
  const send = ui.iconButton({ icon: "send", label: tr("chat.send"), variant: "suggested", circular: true, onClick: () => (state.running ? onStop?.() : submit()) });
  ui.keepFocusOnPress(send);
  const law = ui.iconButton({ icon: "law", label: tr("chat.law.add"), circular: true, onClick: () => onLaw?.(input.value.trim()) });
  ui.keepFocusOnPress(law);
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
  const box = h("div", { class: "composer" }, law, input, counter, dictate, send);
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
  const el = h("div", { class: "composer-wrap" }, status, suggestions.length ? h("div", { class: "suggest-bar" }, chips, fold) : null, box, help);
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
    send.disabled = state.running ? false : !text || over || Boolean(state.disabled);
    const label = state.running ? tr("chat.stop") : tr("chat.send");
    send.setAttribute("aria-label", label);
    send.setAttribute("data-tip", label);
    send.replaceChildren(icon(state.running ? "stop" : "send"));
    send.classList.toggle("stop", state.running);
    law.disabled = !text;
  }

  function submit(textOverride) {
    const text = (textOverride ?? input.value).trim();
    if (!text || text.length > MAX_CHARS || state.disabled || state.running) return;
    if (onSend?.(text) === false) return;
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
  input.value = readDraft(draftKey);
  grow();
  paint();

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
