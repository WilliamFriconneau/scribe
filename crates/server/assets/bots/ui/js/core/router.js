// SPDX-License-Identifier: AGPL-3.0-only
// Hash router. Deep links look like:
//   #/                      home (on a phone: the folder tree)
//   #/f/<folder>            the folder chat (desktop: the panel keeps its last tab)
//   #/f/<folder>/<tab>      one of the seven panel tabs, or "chat"; more segments go to the tab
//   #/f/<folder>/plan       old Plan link: the Todo tab on its hierarchy view
//   #/f/<folder>/todo/12?x=1  `rest` = ["12"], `query` = { x: "1" }
//   #/connections, #/files, #/settings, #/approvals, #/tree, #/veilleur   global pages (more segments go to the page)
// A fragment that does not start with `#/` (for example the local sign-in token) is home.

export const TABS = ["status", "memory", "files", "todo", "laws", "config"];
export const PAGES = ["connections", "files", "settings", "approvals", "tree", "veilleur", "onboarding", "roles"];

const decode = (part) => {
  try {
    return decodeURIComponent(part);
  } catch {
    return part;
  }
};

/** Parse a hash into a route object. Pure: no window access. */
export function parseHash(hash = "") {
  const raw = hash.startsWith("#/") ? hash.slice(1) : "/";
  const [pathPart, queryPart = ""] = raw.split("?", 2);
  const segments = pathPart.split("/").filter(Boolean).map(decode);
  const query = Object.fromEntries(new URLSearchParams(queryPart));
  const [head, second, third, ...rest] = segments;
  if (!head) return { view: "home", query, rest: [] };
  if (head === "f" && second) {
    if (third === "plan") return { view: "folder", folder: second, tab: "todo", rest: [], query: { ...query, view: "hierarchy" } };
    const tab = third && (third === "chat" || TABS.includes(third)) ? third : "chat";
    const tail = third && tab === third ? rest : [third, ...rest].filter(Boolean);
    return { view: "folder", folder: second, tab, rest: tail, query };
  }
  if (PAGES.includes(head)) return { view: "page", page: head, rest: segments.slice(1), query };
  return { view: "notfound", query, rest: segments };
}

/** Build the hash for a route description. */
export function buildHash(route) {
  const enc = encodeURIComponent;
  let path = "/";
  if (route.view === "folder") {
    path = `/f/${enc(route.folder)}`;
    if (route.tab && route.tab !== "chat") path += `/${enc(route.tab)}`;
    else if (route.rest?.length) path += "/chat";
    for (const part of route.rest || []) path += `/${enc(part)}`;
  } else if (route.view === "page") {
    path = `/${enc(route.page)}`;
    for (const part of route.rest || []) path += `/${enc(part)}`;
  }
  const query = new URLSearchParams(route.query || {}).toString();
  return `#${path}${query ? `?${query}` : ""}`;
}

/** Router bound to a window-like object (`location`, `history`, `addEventListener`). */
export function createRouter(win) {
  const listeners = new Set();
  let current = parseHash(win.location.hash);
  const notify = () => {
    current = parseHash(win.location.hash);
    for (const listener of [...listeners]) listener(current);
  };
  win.addEventListener("hashchange", notify);
  return {
    get current() {
      return current;
    },
    /** Go to a route object or a ready-made hash. */
    go(target, { replace = false } = {}) {
      const hash = typeof target === "string" ? target : buildHash(target);
      if (hash === win.location.hash) return notify();
      if (replace) win.history.replaceState(null, "", hash);
      else win.location.hash = hash;
      // `replaceState` fires no event: notify by hand. A normal change notifies through `hashchange`.
      if (replace) notify();
    },
    href: buildHash,
    onChange(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}
