// SPDX-License-Identifier: AGPL-3.0-only
// Width of the right pane: one value for every tab, set by dragging the splitter (or with the
// arrow keys), kept per browser. It is clamped to a minimum and a maximum so neither the chat
// nor the pane can be squeezed out. Nothing else ever changes it: switching tabs does not.

const KEY = "scribe.pane.width";
const MIN_REM = 26; // the tab strip with its icons fits
const MAX_PX = 960;
const MIN_CHAT_PX = 360;

const rem = () => parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;

export class PaneWidth {
  /** @param {HTMLElement} workspace grid whose column 3 is the pane (--pane-w); @param {HTMLElement} handle the separator */
  constructor(workspace, handle) {
    this.workspace = workspace;
    this.handle = handle;
    this.stored = this.#read();
    handle.addEventListener("pointerdown", (e) => this.#down(e));
    handle.addEventListener("keydown", (e) => this.#key(e));
    handle.addEventListener("dblclick", () => this.set(null));
    if (typeof ResizeObserver === "function") new ResizeObserver(() => this.apply()).observe(workspace);
    this.apply();
  }

  #read() {
    try {
      const n = Number(localStorage.getItem(KEY));
      return Number.isFinite(n) && n > 0 ? n : null;
    } catch {
      return null;
    }
  }

  #write(value) {
    try {
      if (value == null) localStorage.removeItem(KEY);
      else localStorage.setItem(KEY, String(Math.round(value)));
    } catch { /* the width lasts for this page only */ }
  }

  limits() {
    const total = this.workspace.clientWidth;
    const min = MIN_REM * rem();
    const max = Math.max(min, Math.min(MAX_PX, total - MIN_CHAT_PX - this.handle.offsetWidth));
    return { min, max };
  }

  /** The width without a stored choice: about a third of the workspace, in sensible bounds. */
  fallback() {
    return Math.min(Math.max(this.workspace.clientWidth * 0.34, 30 * rem()), 44 * rem());
  }

  width() {
    const { min, max } = this.limits();
    return Math.round(Math.min(max, Math.max(min, this.stored ?? this.fallback())));
  }

  apply() {
    const width = this.width();
    const { min, max } = this.limits();
    this.workspace.style.setProperty("--pane-w", `${width}px`);
    this.handle.setAttribute("aria-valuemin", String(Math.round(min)));
    this.handle.setAttribute("aria-valuemax", String(Math.round(max)));
    this.handle.setAttribute("aria-valuenow", String(width));
  }

  /** `null` goes back to the default. */
  set(value, persist = true) {
    this.stored = value;
    if (persist) this.#write(value);
    this.apply();
  }

  #down(e) {
    if (e.button !== 0) return;
    e.preventDefault();
    this.handle.setPointerCapture(e.pointerId);
    this.handle.dataset.dragging = "true";
    const right = this.workspace.getBoundingClientRect().right;
    const move = (ev) => this.set(right - ev.clientX, false);
    const up = () => {
      this.handle.removeEventListener("pointermove", move);
      this.handle.removeEventListener("pointerup", up);
      this.handle.removeEventListener("pointercancel", up);
      delete this.handle.dataset.dragging;
      this.set(this.width());
    };
    this.handle.addEventListener("pointermove", move);
    this.handle.addEventListener("pointerup", up);
    this.handle.addEventListener("pointercancel", up);
  }

  #key(e) {
    const step = e.shiftKey ? 64 : 16;
    const { min, max } = this.limits();
    const now = this.width();
    let next = null;
    if (e.key === "ArrowLeft") next = now + step;
    else if (e.key === "ArrowRight") next = now - step;
    else if (e.key === "Home") next = min;
    else if (e.key === "End") next = max;
    else if (e.key === "Enter") { e.preventDefault(); this.set(null); return; }
    if (next == null) return;
    e.preventDefault();
    this.set(Math.min(max, Math.max(min, next)));
  }
}
