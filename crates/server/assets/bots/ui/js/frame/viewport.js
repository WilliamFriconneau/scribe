// SPDX-License-Identifier: AGPL-3.0-only
// Layout mode and virtual keyboard.
//
// mode: "phone" (up to 720 px), "tablet" (up to 980 px) or "desktop". The root gets `data-mode`.
// Keyboard: with `visualViewport`, `--vvh` holds the visible height, so the page (and the
// composer pinned at its bottom) stays above the virtual keyboard; `data-keyboard="open"` is set
// while the keyboard is up. The bottom bar hides with the keyboard, never on a mere focus change,
// so tapping a button next to the field does not move the layout under the finger.

export function watchViewport(win, app, onMode) {
  const phone = win.matchMedia("(max-width: 720px)");
  const tablet = win.matchMedia("(max-width: 980px)");
  const mode = () => (phone.matches ? "phone" : tablet.matches ? "tablet" : "desktop");
  let current = mode();
  app.dataset.mode = current;
  const update = () => {
    const next = mode();
    if (next === current) return;
    current = next;
    app.dataset.mode = next;
    onMode?.(next);
  };
  phone.addEventListener("change", update);
  tablet.addEventListener("change", update);

  const vv = win.visualViewport;
  if (vv) {
    const root = win.document.documentElement;
    const sync = () => {
      const covered = win.innerHeight - vv.height - vv.offsetTop;
      const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(win.document.activeElement?.tagName ?? "");
      const open = (typing && covered > 120) || covered > 220;
      if (open) {
        root.style.setProperty("--vvh", `${Math.round(vv.height)}px`);
        app.dataset.keyboard = "open";
      } else {
        root.style.removeProperty("--vvh");
        delete app.dataset.keyboard;
      }
      // iOS scrolls the layout viewport when a field is focused: bring it back.
      if (open && vv.offsetTop > 0) win.scrollTo(0, 0);
    };
    vv.addEventListener("resize", sync);
    vv.addEventListener("scroll", sync);
  }
  return { get mode() {
    return current;
  } };
}
