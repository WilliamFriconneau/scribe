// SPDX-License-Identifier: AGPL-3.0-only
import { h } from "../core/dom.js";

export const clamp = (value, min, max) => Math.min(max, Math.max(min, value));

/**
 * Vertical splitter that sizes the panel on its right (WAI-ARIA window splitter).
 *
 *   const s = splitter({ min: 340, max: 720, initial: 460, getMax, onChange, label });
 *   s.el; s.value; s.set(width)
 *
 * Pointer drag with capture (dragging left widens the panel); Left and Right move by 16 px, Home
 * and End jump to the limits, double click resets. `getMax()` may lower the maximum to what the
 * window can afford. `onChange(value, { final })` receives each clamped value; `final` is true when
 * the change should be persisted.
 */
export function splitter({ min = 340, max = 720, initial = 460, getMax, onChange, label }) {
  let value = initial;
  const limit = () => Math.max(min, Math.min(max, getMax ? getMax() : max));
  const el = h("div", {
    class: "splitter",
    role: "separator",
    tabindex: "0",
    "aria-orientation": "vertical",
    "aria-label": label,
    "aria-valuemin": String(min),
    "aria-valuemax": String(max),
  });

  function set(next, final = true) {
    value = clamp(Math.round(next), min, limit());
    el.setAttribute("aria-valuenow", String(value));
    el.setAttribute("aria-valuemax", String(limit()));
    onChange?.(value, { final });
    return value;
  }

  el.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    el.setPointerCapture(event.pointerId);
    el.classList.add("drag");
    const startX = event.clientX;
    const startValue = value;
    const move = (e) => set(startValue + (startX - e.clientX), false);
    const up = (e) => {
      el.releasePointerCapture?.(e.pointerId);
      el.classList.remove("drag");
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      el.removeEventListener("pointercancel", up);
      set(value, true);
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
    el.addEventListener("pointercancel", up);
    event.preventDefault();
  });
  el.addEventListener("keydown", (event) => {
    // The panel is on the right: Left widens it, Right narrows it.
    if (event.key === "ArrowLeft") set(value + 16);
    else if (event.key === "ArrowRight") set(value - 16);
    else if (event.key === "Home") set(min);
    else if (event.key === "End") set(limit());
    else return;
    event.preventDefault();
  });
  el.addEventListener("dblclick", () => set(initial));
  set(initial, false);
  return {
    el,
    get value() {
      return value;
    },
    set,
  };
}
