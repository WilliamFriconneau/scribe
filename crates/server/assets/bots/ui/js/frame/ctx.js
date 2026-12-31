// SPDX-License-Identifier: AGPL-3.0-only
// Builds the context object handed to a module's mount(container, ctx).

/**
 * services: { api, i18n, theme, router, ui }
 * scope:    { folder, route, setBadge, loadStyle }
 */
export function buildCtx(services, scope) {
  const { api, i18n, theme, router, ui } = services;
  return {
    /** The selected folder: `{ id, label, path: [{ id, label }], parent, node }`, or null on a global page. */
    folder: scope.folder,
    /** The route being shown: `{ view, folder, tab, rest, query }`. Sub-paths of the module are in `route.rest`. */
    route: scope.route,
    api,
    i18n: {
      get lang() {
        return i18n.lang;
      },
      t: i18n.t,
      add: i18n.add,
      has: i18n.has,
      number: i18n.number,
      date: i18n.date,
      setLang: i18n.setLang,
      onChange: i18n.onChange,
    },
    t: i18n.t,
    theme: {
      get pref() {
        return theme.pref;
      },
      get effective() {
        return theme.effective;
      },
      set: theme.set,
      onChange: theme.onChange,
    },
    router: {
      go: router.go,
      href: router.href,
      get current() {
        return router.current;
      },
      onChange: router.onChange,
    },
    /** Component library (see components/index.js). */
    ui,
    toast: ui.toast,
    dialog: ui.openDialog,
    /** Show a count on this module's tab (0 or null removes it). */
    setBadge: scope.setBadge,
    /** Calls `fn` when notes may have changed elsewhere; returns the way to stop. */
    onNotesChanged: (fn) => services.onNotesChanged?.(fn) ?? (() => {}),
    /** Load a stylesheet once, for example `ctx.useStyle(new URL("./memory.css", import.meta.url))`. */
    useStyle: scope.loadStyle,
  };
}

const loaded = new Set();
export function loadStyle(href, doc = document) {
  const url = String(href);
  if (loaded.has(url)) return;
  loaded.add(url);
  const link = doc.createElement("link");
  link.rel = "stylesheet";
  link.href = url;
  doc.head.append(link);
}
