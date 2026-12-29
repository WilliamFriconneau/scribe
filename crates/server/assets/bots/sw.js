// SPDX-License-Identifier: AGPL-3.0-only
// Offline shell for the bots workspace.
//
// Only the static shell files below are handled: network first, cache as the
// fallback when the network fails. API calls, WebSockets, other pages of the
// same origin (for example the memory UI) and non-GET requests are never touched.

const CACHE = "scribe-bots-shell-v3";
const SHELL = [
  "./", "index.html", "shell.css", "app.css", "manifest.webmanifest", "icon.svg", "icon-192.png",
  "js/app.js", "js/api.js", "js/chat.js", "js/dom.js", "js/i18n.js", "js/icons.js", "js/laws.js", "js/panels.js", "js/splitter.js", "js/strings.js", "js/terminal.js",
  "js/theme.js", "js/transcript.js", "js/tree.js", "js/widgets.js",
].map((p) => new URL(p, self.registration.scope).href);
const SCOPE = new URL(self.registration.scope).pathname;

self.addEventListener("install", (event) => {
  event.waitUntil(caches.open(CACHE).then((cache) => cache.addAll(SHELL)).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()));
});

// The dev harness (dev/) is cached too, but only when the scope is not the site
// root, so a root-scoped install never touches a "/dev/" path of the server.
function handled(url) {
  if (url.origin !== self.location.origin || !url.pathname.startsWith(SCOPE)) return false;
  if (SHELL.includes(url.origin + url.pathname)) return true;
  const rest = url.pathname.slice(SCOPE.length);
  return SCOPE !== "/" && (rest.startsWith("dev/"));
}

self.addEventListener("fetch", (event) => {
  const request = event.request;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (!handled(url)) return;
  event.respondWith(
    fetch(request)
      .then((response) => {
        if (response.ok) {
          const copy = response.clone();
          caches.open(CACHE).then((cache) => cache.put(request, copy));
        }
        return response;
      })
      .catch(() => caches.match(request, { ignoreSearch: true })
        .then((hit) => hit || (request.mode === "navigate" ? caches.match(new URL("index.html", self.registration.scope).href) : Response.error()))));
});
