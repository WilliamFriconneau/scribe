// SPDX-License-Identifier: AGPL-3.0-only
import { h, uid } from "../core/dom.js";

/**
 * Labelled field. Every input, textarea and select gets a visible label (or `hideLabel` for a
 * screen-reader-only one); a control without an accessible name is a bug.
 *   field({ label, control: input("text"), hint, error })
 */
export function field({ label, control, hint, error, hideLabel = false }) {
  const id = control.id || uid("f");
  control.id = id;
  const wrap = h("div", { class: "field" });
  wrap.append(h("label", { for: id, class: hideLabel ? "sr-only" : undefined }, label));
  wrap.append(control);
  const describedBy = [];
  if (hint) {
    const hintId = `${id}-hint`;
    wrap.append(h("span", { class: "hint", id: hintId }, hint));
    describedBy.push(hintId);
  }
  if (error) {
    const errorId = `${id}-err`;
    wrap.append(h("span", { class: "err", id: errorId, role: "alert" }, error));
    describedBy.push(errorId);
    control.setAttribute("aria-invalid", "true");
  }
  if (describedBy.length) control.setAttribute("aria-describedby", describedBy.join(" "));
  return wrap;
}

export const input = (type = "text", attrs = {}) => h("input", { class: "entry", type, ...attrs });
export const textarea = (attrs = {}) => h("textarea", { class: "entry", ...attrs });
export function select(options, { value, ...attrs } = {}) {
  const el = h("select", { class: "entry", ...attrs }, options.map((option) => h("option", { value: option.value, selected: option.value === value }, option.label)));
  return el;
}

/** Switch: a real button with role="switch". Returns the element; `onChange(checked)`. */
export function toggleSwitch({ label, checked = false, onChange, disabled = false }) {
  const el = h("button", { type: "button", class: "switch", role: "switch", "aria-checked": String(checked), "aria-label": label, disabled });
  el.addEventListener("click", () => {
    const next = el.getAttribute("aria-checked") !== "true";
    el.setAttribute("aria-checked", String(next));
    onChange?.(next);
  });
  return el;
}

/**
 * Segmented control as a radio group: one choice among a few. Arrow keys move and select.
 *   segmented({ label, options: [{ value, label }], value, onChange })
 */
export function segmented({ label, options, value, onChange }) {
  const group = h("div", { class: "segmented", role: "radiogroup", "aria-label": label });
  const buttons = options.map((option) => h("button", { type: "button", role: "radio", "data-value": option.value, "aria-checked": String(option.value === value) }, option.label));
  const paint = (next) => {
    for (const button of buttons) {
      const on = button.dataset.value === next;
      button.setAttribute("aria-checked", String(on));
      button.tabIndex = on ? 0 : -1;
    }
  };
  const choose = (next, focus = false) => {
    paint(next);
    if (focus) buttons.find((button) => button.dataset.value === next)?.focus();
    onChange?.(next);
  };
  group.addEventListener("click", (event) => {
    const button = event.target.closest("button");
    if (button) choose(button.dataset.value);
  });
  group.addEventListener("keydown", (event) => {
    const at = buttons.findIndex((button) => button === document.activeElement);
    if (at < 0) return;
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
    if (!step) return;
    event.preventDefault();
    choose(buttons[(at + step + buttons.length) % buttons.length].dataset.value, true);
  });
  group.append(...buttons);
  paint(value);
  return { el: group, set: paint };
}

/**
 * Keep the focus (and the virtual keyboard) in a text field when a button next to it is pressed:
 * without this a tap on Send blurs the field, the layout moves, and the tap lands elsewhere.
 */
export function keepFocusOnPress(button) {
  const hold = (event) => event.preventDefault();
  button.addEventListener("pointerdown", hold);
  button.addEventListener("mousedown", hold);
  return button;
}
