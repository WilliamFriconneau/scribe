// SPDX-License-Identifier: AGPL-3.0-only
// The message list: virtualised (only the messages near the viewport are in the DOM), opens on the
// latest message, keeps the reading position when older messages are added above or a message
// above the viewport changes height, follows the stream while the person is at the bottom, and
// offers "jump to latest" otherwise.

import { h } from "../../core/dom.js";
import { icon } from "../../icons.js";
import { createMessageView } from "./message.js";

const OVERSCAN = 900; // px rendered beyond each edge
const STICK = 1; // px from the bottom that still counts as "at the bottom"
const NEAR_TOP = 240; // px from the top that asks for older messages

/**
 * options: `env` (see message.js), `label` (accessible name of the log), `onNearTop()` (load older),
 * `jumpLabel`.
 */
export function createThread({ env, label, jumpLabel, onNearTop }) {
  const scroller = h("div", { class: "thread", tabindex: "0", role: "log", "aria-live": "off", "aria-relevant": "additions", "aria-label": label });
  const inner = h("div", { class: "thread-inner" });
  scroller.append(inner);
  const jump = h("button", { type: "button", class: "btn jump", hidden: true, "aria-label": jumpLabel, "data-tip": jumpLabel }, icon("chevD"));
  const wrap = h("div", { class: "thread-wrap" }, scroller, jump);

  let messages = [];
  const heights = new Map(); // message key to measured height
  const views = new Map(); // key to { el, update, message }
  let stuck = true;
  // Scroll positions written by this module, so their own scroll events do not change intent.
  let programmatic = [];
  let frame = 0;
  let loadingOlder = false;
  let hasMore = false;
  let unseen = 0;
  let touchY = null;

  const resizer = typeof ResizeObserver === "function" ? new ResizeObserver(() => schedule()) : null;

  /** Rough height of an undrawn message, so anchors need smaller corrections. */
  function estimate(message) {
    let chars = 0;
    let blocks = 0;
    const walk = (items = []) => {
      for (const item of items) {
        if (item.kind === "text") {
          chars += item.text.length;
          blocks += 1 + (item.text.match(/\n/g)?.length || 0);
        } else if (item.kind === "agent") {
          blocks += 2;
          walk(item.items || []);
        } else if (item.kind === "tools") blocks += 1;
        else blocks += 4;
      }
    };
    walk(message.items);
    const width = scroller.clientWidth || 700;
    const cols = Math.max(24, Math.floor((Math.min(width, 760) - 84) / 7.2));
    const lines = Math.max(1, Math.ceil(chars / cols));
    return Math.max(52, Math.round(lines * 21 + blocks * 8 + 32));
  }

  const heightOf = (message) => heights.get(message.key) ?? estimate(message);

  function offsets() {
    const out = new Array(messages.length + 1);
    out[0] = 0;
    for (let i = 0; i < messages.length; i += 1) out[i + 1] = out[i] + heightOf(messages[i]);
    return out;
  }

  function viewFor(message) {
    let view = views.get(message.key);
    if (!view) {
      view = createMessageView(message, env);
      views.set(message.key, view);
    }
    return view;
  }

  function bottomGap() {
    return scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight;
  }

  function setScroll(top) {
    const max = Math.max(0, scroller.scrollHeight - scroller.clientHeight);
    const next = Math.max(0, Math.min(top, max));
    if (Math.abs(scroller.scrollTop - next) <= 0.5) return;
    scroller.scrollTop = next;
    programmatic.push(scroller.scrollTop);
    if (programmatic.length > 8) programmatic.shift();
  }

  function paintJump() {
    jump.hidden = stuck || messages.length === 0;
    if (!jump.hidden) jump.dataset.unseen = String(unseen);
  }

  /** The reader is leaving the bottom: stop following at once. */
  function unstick() {
    if (!stuck) return;
    stuck = false;
    unseen = 0;
    paintJump();
    schedule();
  }

  /** The first message that reaches into the viewport and where it sits relative to the top edge. */
  function captureAnchor() {
    const old = offsets();
    const top = scroller.scrollTop;
    let at = 0;
    while (at < messages.length - 1 && old[at + 1] <= top) at += 1;
    return { key: messages[at]?.key, shift: old[at] - top, index: at };
  }

  /** Draw the window of messages around the viewport. Heights measured on the way correct the layout. */
  function render(captured) {
    frame = 0;
    const old = offsets();
    const top = scroller.scrollTop;
    const viewH = scroller.clientHeight || 600;
    const found = captured && captured.key !== undefined ? messages.findIndex((m) => m.key === captured.key) : -1;
    const anchor = found >= 0 ? found : captureAnchor().index;
    const anchorKey = found >= 0 ? captured.key : messages[anchor]?.key;
    const anchorShift = found >= 0 ? captured.shift : old[anchor] - top;

    let start = anchor;
    while (start > 0 && old[start] > top - OVERSCAN) start -= 1;
    let end = anchor;
    while (end < messages.length - 1 && old[end + 1] < top + viewH + OVERSCAN) end += 1;
    if (stuck) {
      // At the bottom: the tail is always drawn.
      end = messages.length - 1;
      start = Math.min(start, Math.max(0, end - 6));
      while (start > 0 && old[end + 1] - old[start] < viewH + OVERSCAN) start -= 1;
    }

    const want = new Set();
    const nodes = [];
    for (let i = start; i <= end && i < messages.length; i += 1) {
      const view = viewFor(messages[i]);
      want.add(messages[i].key);
      nodes.push(view.el);
    }
    for (const [key, view] of views) {
      if (!want.has(key)) {
        resizer?.unobserve(view.el);
        views.delete(key);
        if (view.el.parentNode === inner) view.el.remove();
      }
    }
    nodes.forEach((node, at) => {
      if (inner.children[at] !== node) inner.insertBefore(node, inner.children[at] || null);
      resizer?.observe(node);
    });

    // Measure what is drawn.
    let changed = false;
    for (let i = start; i <= end && i < messages.length; i += 1) {
      const el = views.get(messages[i].key)?.el;
      if (!el || !el.isConnected) continue;
      const measured = el.offsetHeight;
      if (measured > 0 && Math.abs(measured - heightOf(messages[i])) > 0.5) {
        heights.set(messages[i].key, measured);
        changed = true;
      }
    }
    const next = offsets();
    inner.style.paddingTop = `${next[start]}px`;
    inner.style.paddingBottom = `${next[messages.length] - next[Math.min(end + 1, messages.length)]}px`;

    if (stuck) {
      if (bottomGap() > 0.5) setScroll(scroller.scrollHeight - scroller.clientHeight);
    } else if (anchorKey !== undefined) {
      const at = messages.findIndex((m) => m.key === anchorKey);
      if (at >= 0) {
        const target = next[at] - anchorShift;
        if (Math.abs(target - scroller.scrollTop) > 1) setScroll(target);
      }
    }
    if (changed) schedule();
    paintJump();
  }

  function schedule() {
    if (frame) return;
    frame = requestAnimationFrame(() => render());
  }

  scroller.addEventListener("scroll", () => {
    const top = scroller.scrollTop;
    const at = programmatic.findIndex((value) => Math.abs(value - top) <= 1);
    if (at >= 0) {
      programmatic.splice(0, at + 1);
    } else {
      stuck = bottomGap() < STICK;
      if (stuck) unseen = 0;
    }
    schedule();
    if (scroller.scrollTop < NEAR_TOP && hasMore && !loadingOlder && onNearTop) {
      loadingOlder = true;
      Promise.resolve(onNearTop()).finally(() => {
        loadingOlder = false;
      });
    }
  }, { passive: true });
  // Explicit reader intents unstick before the browser's own scroll event arrives.
  scroller.addEventListener("wheel", (event) => {
    if (event.deltaY < 0) unstick();
  }, { passive: true });
  scroller.addEventListener("touchstart", (event) => {
    touchY = event.touches[0]?.clientY ?? null;
  }, { passive: true });
  scroller.addEventListener("touchmove", (event) => {
    const y = event.touches[0]?.clientY;
    if (touchY !== null && y !== undefined && y > touchY + 2) unstick();
  }, { passive: true });
  scroller.addEventListener("touchend", () => { touchY = null; }, { passive: true });
  scroller.addEventListener("keydown", (event) => {
    if (["ArrowUp", "PageUp", "Home"].includes(event.key) || (event.key === " " && event.shiftKey)) unstick();
  });
  jump.addEventListener("click", () => {
    stuck = true;
    unseen = 0;
    programmatic = [];
    schedule();
    scroller.focus({ preventScroll: true });
  });
  if (resizer) resizer.observe(scroller);
  else addEventListener("resize", schedule);

  return {
    el: wrap,
    scroller,
    get stuck() {
      return stuck;
    },
    /** Replace the whole list (first load, resync) and open on the latest message. */
    set(list, { more = false } = {}) {
      messages = list;
      hasMore = more;
      for (const view of views.values()) view.el.remove();
      views.clear();
      stuck = true;
      unseen = 0;
      programmatic = [];
      inner.style.paddingTop = "0px";
      inner.style.paddingBottom = "0px";
      setScroll(0);
      render();
      // Fonts and images settle after the first paint: pin again once.
      requestAnimationFrame(() => stuck && schedule());
    },
    /** Older messages arrive above: the reading position stays where it was. */
    prepend(older, { more }) {
      hasMore = more;
      const captured = captureAnchor();
      messages = [...older, ...messages];
      stuck = false;
      render(captured);
    },
    /** A message was added at the end (the array is the controller's own). */
    appended(list) {
      messages = list;
      if (!stuck) unseen += 1;
      schedule();
    },
    /** A message changed (a delta, a widget state): redraw that one. */
    touch(message) {
      views.get(message.key)?.update();
      schedule();
    },
    setHasMore(value) {
      hasMore = value;
    },
    /** Bring the widget with this id into view. */
    reveal(widgetId) {
      const el = inner.querySelector(`[data-widget="${CSS.escape(widgetId)}"]`);
      if (!el) return false;
      el.scrollIntoView({ block: "center" });
      return true;
    },
    /** Scroll so that a message is at the top of the viewport (it may not be drawn yet). */
    scrollToMessage(message) {
      const at = messages.indexOf(message);
      if (at < 0) return;
      stuck = false;
      programmatic = [];
      const target = offsets()[at];
      setScroll(target);
      render();
    },
    toBottom() {
      stuck = true;
      schedule();
    },
    destroy() {
      resizer?.disconnect();
      if (frame) cancelAnimationFrame(frame);
      removeEventListener("resize", schedule);
    },
  };
}
