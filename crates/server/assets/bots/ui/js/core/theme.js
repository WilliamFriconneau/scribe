// SPDX-License-Identifier: AGPL-3.0-only
// Theme preference: "auto" (follow the system), "light" or "dark". The explicit
// choice is stored and written as `data-theme` on the root element; "auto" leaves
// the attribute off so the stylesheet follows `prefers-color-scheme` by itself.

export const THEMES = ["auto", "light", "dark"];
const SURFACE = { light: "#eceff2", dark: "#1d2227" };

export function createTheme({ store, root, matchMedia } = {}) {
  const query = matchMedia ? matchMedia("(prefers-color-scheme: dark)") : null;
  const listeners = new Set();
  let pref = THEMES.includes(store?.get("theme")) ? store.get("theme") : "auto";

  function effective() {
    return pref === "auto" ? (query?.matches ? "dark" : "light") : pref;
  }

  function apply() {
    if (!root) return;
    if (pref === "auto") root.removeAttribute("data-theme");
    else root.setAttribute("data-theme", pref);
    // Two theme-color tags carry a media query for "auto"; an explicit choice overrides both.
    for (const meta of root.ownerDocument?.querySelectorAll('meta[name="theme-color"]') ?? []) {
      const scheme = meta.getAttribute("media")?.includes("dark") ? "dark" : "light";
      meta.setAttribute("content", SURFACE[pref === "auto" ? scheme : pref]);
    }
    for (const listener of [...listeners]) listener(pref, effective());
  }

  query?.addEventListener?.("change", () => pref === "auto" && apply());

  return {
    get pref() {
      return pref;
    },
    get effective() {
      return effective();
    },
    set(value) {
      if (!THEMES.includes(value)) return;
      pref = value;
      store?.set("theme", value);
      apply();
    },
    apply,
    onChange(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}
