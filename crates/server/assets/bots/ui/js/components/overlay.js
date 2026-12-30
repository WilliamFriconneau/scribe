// SPDX-License-Identifier: AGPL-3.0-only
// Layers above the page: dialog, bottom sheet, popover menu, tooltip.
import { h, uid, focusables } from "../core/dom.js";
import { icon } from "../icons.js";
import { iconButton } from "./button.js";
import { tr } from "./context.js";

// ---- dialog and bottom sheet -------------------------------------------------------------

const layers = [];
let inertCount = 0;

function setBackgroundInert(on) {
  inertCount += on ? 1 : -1;
  const app = document.getElementById("app");
  if (!app) return;
  if (inertCount > 0) app.setAttribute("inert", "");
  else app.removeAttribute("inert");
}

/**
 * Modal dialog. On a phone it is a sheet attached to the bottom; `sheet: true` keeps it a sheet on every width.
 * Focus moves inside, is trapped, and returns to the opener on close. Escape closes the top layer.
 *
 *   const d = openDialog({ title, body, footer, wide, sheet, onClose });
 *   d.close(value); await d.closed;   // resolves with the value given to close()
 *   d.el  // the dialog element
 */
export function openDialog({ title, body, footer, wide = false, sheet = false, labelledBy, onClose, initialFocus } = {}) {
  const opener = document.activeElement;
  const titleId = uid("dlg");
  const closeButton = iconButton({ icon: "x", label: tr("a.close"), onClick: () => close(undefined) });
  const header = h("header", null, h("h2", { id: titleId }, title), closeButton);
  const dialog = h("div", { class: `dialog${wide ? " wide" : ""}`, role: "dialog", "aria-modal": "true", "aria-labelledby": labelledBy || titleId }, header, h("div", { class: "dbody" }, body));
  if (footer) dialog.append(h("footer", null, footer));
  const scrim = h("div", { class: `scrim${sheet ? " sheet-only" : ""}` }, dialog);
  let finish;
  const closed = new Promise((resolve) => {
    finish = resolve;
  });
  let done = false;

  function close(value) {
    if (done) return;
    done = true;
    const at = layers.indexOf(entry);
    if (at >= 0) layers.splice(at, 1);
    scrim.remove();
    setBackgroundInert(false);
    if (opener?.focus && document.contains(opener)) opener.focus();
    onClose?.(value);
    finish(value);
  }
  const entry = { close, scrim };

  scrim.addEventListener("pointerdown", (event) => {
    if (event.target === scrim) close(undefined);
  });
  scrim.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && layers[layers.length - 1] === entry) {
      event.stopPropagation();
      close(undefined);
    } else if (event.key === "Tab") {
      const items = focusables(dialog);
      if (!items.length) return;
      const first = items[0];
      const last = items[items.length - 1];
      if (event.shiftKey && document.activeElement === first) {
        last.focus();
        event.preventDefault();
      } else if (!event.shiftKey && document.activeElement === last) {
        first.focus();
        event.preventDefault();
      }
    }
  });

  layers.push(entry);
  setBackgroundInert(true);
  document.body.append(scrim);
  const target = initialFocus ? dialog.querySelector(initialFocus) : dialog.querySelector("[autofocus], .dbody input, .dbody textarea, .dbody button, footer .btn.suggested, footer .btn");
  (target || closeButton).focus();
  return { el: dialog, close, closed };
}

/** Close every open dialog (used when the route changes under them). */
export function closeAllDialogs() {
  for (const entry of [...layers].reverse()) entry.close(undefined);
}

// ---- popover menu ------------------------------------------------------------------------

let openMenuState = null;

export function closeMenu() {
  openMenuState?.close();
}

/**
 * Popover menu anchored to an element (or to a point with `at: { x, y }`).
 * Items: { label, icon, kbd, danger, disabled, checked, onSelect } or the string "-" for a separator.
 * `checked: true | false` makes an item a radio-like choice. Keys: Up, Down, Home, End, Enter, Space, Escape.
 */
export function openMenu(anchor, items, { align = "start", at, label } = {}) {
  closeMenu();
  const menu = h("div", { class: "popover", role: "menu", "aria-label": label });
  const entries = [];
  for (const item of items) {
    if (item === "-") {
      menu.append(h("hr", { role: "separator" }));
      continue;
    }
    const radio = typeof item.checked === "boolean";
    const el = h("button", {
      type: "button",
      class: `mi${item.danger ? " danger" : ""}`,
      role: radio ? "menuitemradio" : "menuitem",
      "aria-checked": radio ? String(item.checked) : undefined,
      disabled: item.disabled,
      tabindex: "-1",
    }, item.icon ? icon(item.icon) : null, h("span", null, item.label), item.kbd ? h("kbd", null, item.kbd) : null, radio && item.checked ? icon("check", "check") : null);
    el.addEventListener("click", () => {
      close();
      item.onSelect?.();
    });
    entries.push(el);
    menu.append(el);
  }
  document.body.append(menu);
  anchor?.setAttribute?.("aria-expanded", "true");

  const box = anchor?.getBoundingClientRect?.() ?? { left: at?.x ?? 0, right: at?.x ?? 0, top: at?.y ?? 0, bottom: at?.y ?? 0 };
  const width = menu.offsetWidth;
  const height = menu.offsetHeight;
  let x = at ? at.x : align === "end" ? box.right - width : box.left;
  let y = at ? at.y : box.bottom + 4;
  x = Math.max(8, Math.min(x, innerWidth - width - 8));
  if (y + height > innerHeight - 8) y = Math.max(8, at ? innerHeight - height - 8 : box.top - height - 4);
  menu.style.left = `${x}px`;
  menu.style.top = `${y}px`;

  const onPointer = (event) => {
    if (!menu.contains(event.target) && event.target !== anchor && !anchor?.contains?.(event.target)) close(false);
  };
  const onKey = (event) => {
    const enabled = entries.filter((el) => !el.disabled);
    const at = enabled.indexOf(document.activeElement);
    if (event.key === "ArrowDown") enabled[(at + 1) % enabled.length]?.focus();
    else if (event.key === "ArrowUp") enabled[(at - 1 + enabled.length) % enabled.length]?.focus();
    else if (event.key === "Home") enabled[0]?.focus();
    else if (event.key === "End") enabled[enabled.length - 1]?.focus();
    else if (event.key === "Escape") {
      event.stopPropagation();
      close(true);
      return;
    } else if (event.key === "Tab") {
      close(false);
      return;
    } else return;
    event.preventDefault();
  };
  document.addEventListener("pointerdown", onPointer, true);
  menu.addEventListener("keydown", onKey);

  function close(restoreFocus = true) {
    if (openMenuState?.menu !== menu) return;
    openMenuState = null;
    document.removeEventListener("pointerdown", onPointer, true);
    menu.remove();
    anchor?.setAttribute?.("aria-expanded", "false");
    if (restoreFocus && anchor?.focus && document.contains(anchor)) anchor.focus();
  }
  openMenuState = { menu, close };
  (entries.find((el) => !el.disabled) || menu).focus();
  return { close, el: menu };
}

// ---- tooltip -----------------------------------------------------------------------------

/**
 * Tooltips for any element with `data-tip="text"`: after 450 ms of hover, at once on keyboard focus,
 * hidden on Escape, scroll, blur and leave. Install once on the document.
 */
export function installTooltips(root = document) {
  let tip = null;
  let owner = null;
  let timer = 0;

  function hide() {
    clearTimeout(timer);
    if (owner) owner.removeAttribute("aria-describedby");
    tip?.remove();
    tip = null;
    owner = null;
  }

  function show(el) {
    const text = el.getAttribute("data-tip");
    if (!text) return;
    hide();
    // A tip that only repeats a label shown whole would be a stray bubble over the page.
    const cut = [el, ...el.querySelectorAll("*")].some((node) => node.scrollWidth > node.clientWidth + 1 && getComputedStyle(node).textOverflow === "ellipsis");
    const label = el.querySelector(".tl"); // a tab's label: some narrow strips hide it
    const shown = !label ? el.innerText : label.getBoundingClientRect().width > 1 ? label.innerText : "";
    if (!cut && shown?.trim() === text.trim()) return;
    tip = h("div", { class: "tooltip", role: "tooltip", id: uid("tip") }, text);
    document.body.append(tip);
    owner = el;
    el.setAttribute("aria-describedby", tip.id);
    const box = el.getBoundingClientRect();
    let x = box.left + box.width / 2 - tip.offsetWidth / 2;
    let y = box.bottom + 6;
    x = Math.max(8, Math.min(x, innerWidth - tip.offsetWidth - 8));
    if (y + tip.offsetHeight > innerHeight - 8) y = box.top - tip.offsetHeight - 6;
    tip.style.left = `${x}px`;
    tip.style.top = `${y}px`;
  }

  root.addEventListener("pointerover", (event) => {
    if (event.pointerType === "touch") return;
    const el = event.target.closest?.("[data-tip]");
    if (!el || el === owner) return;
    clearTimeout(timer);
    timer = setTimeout(() => show(el), 450);
  });
  root.addEventListener("pointerout", (event) => {
    if (event.target.closest?.("[data-tip]")) hide();
  });
  root.addEventListener("focusin", (event) => {
    const el = event.target.closest?.("[data-tip]");
    if (el && event.target.matches?.(":focus-visible")) show(el);
  });
  root.addEventListener("focusout", hide);
  root.addEventListener("keydown", (event) => event.key === "Escape" && hide(), true);
  root.addEventListener("scroll", hide, true);
  return hide;
}
