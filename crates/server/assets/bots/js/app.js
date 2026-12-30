// SPDX-License-Identifier: AGPL-3.0-only
// Scribe bots workspace: shell, routing between spaces, offline handling.

import { api, setToken, ApiError } from "./api.js";
import { ChatConnection } from "./chat.js";
import { h, text, list } from "./dom.js";
import { LawsPanel } from "./laws.js";
import { ConfigPanel } from "./panels.js";
import { TerminalPane } from "./terminal.js";
import { applyTheme, getTheme, nextTheme } from "./theme.js";
import { Transcript } from "./transcript.js";
import { Tree } from "./tree.js";

const memUrl = document.querySelector('meta[name="scribe-mem-url"]')?.content || "/mem";
const TABS = [["chat", "Chat"], ["memory", "Memory"], ["files", "Files"], ["tickets", "Tickets"], ["laws", "Laws"], ["truths", "Truths"], ["config", "Config"], ["connections", "Connections"], ["terminal", "Terminal"]];
// Pages of the memory interface shown in the right pane (same site, `?embed=1` leaves out their own navigation).
const EMBEDS = {
  memory: { path: (space) => `/app/space/${encodeURIComponent(space)}`, title: "Memory of this space", full: "Open the memory full page", perSpace: true },
  files: { path: (space) => `/app/explorer/${encodeURIComponent(space)}`, title: "Folders, files and attachments of this space", full: "Open the files full page", perSpace: true },
  tickets: { path: (space) => `/app/dashboard/${encodeURIComponent(space)}/taches`, title: "Tickets board of this space and its folders", full: "Open the board full page", perSpace: true },
  connections: { path: () => "/connexions", title: "Connections", full: "Open the connections full page", perSpace: false },
};
const wide = window.matchMedia("(min-width: 69em)");

const state = { space: null, tab: "chat", sideTab: "tickets", chat: null, online: navigator.onLine, link: "connecting", session: null };

// ---- shell -----------------------------------------------------------------

const themeBtn = h("button", { type: "button", class: "theme-btn", id: "theme-btn", "data-theme-toggle": "" });
const menuBtn = h("button", { type: "button", class: "btn btn-quiet menu-btn", "aria-expanded": "false", "aria-controls": "sidebar" }, "Spaces");
const linkStatus = h("span", { class: "link-status", role: "status" });
const crumbs = h("nav", { class: "crumbs", "aria-label": "Current space" });
const banner = h("p", { class: "banner", role: "status", hidden: true });

const treeEl = h("div", { class: "tree" });
const sidebar = h("aside", { id: "sidebar", class: "sidebar", "aria-label": "Spaces", "data-open": "false" }, treeEl);
const scrim = h("div", { class: "scrim", "data-open": "false" });

const log = h("div", { class: "messages", role: "log", "aria-label": "Conversation", tabindex: 0 });
const input = h("textarea", { id: "composer-input", class: "input", rows: 1, autocomplete: "off", "aria-label": "Message", enterkeyhint: "send" });
const sendBtn = h("button", { type: "submit", class: "btn btn-primary", text: "Send" });
const stopBtn = h("button", { type: "button", class: "btn", id: "stop-btn", text: "Stop", hidden: true, "aria-label": "Stop the reply" });
const composer = h("form", { class: "composer" }, input, stopBtn, sendBtn);
const chatPane = h("section", { class: "pane pane-chat", id: "pane-chat", role: "tabpanel", "aria-labelledby": "tab-chat" }, log, composer);

const lawsRoot = h("div", {});
const truthsRoot = h("div", {});
const configRoot = h("div", {});
const termRoot = h("div", { class: "term-root" });
const frames = {};
const embedPane = (id) => {
  const spec = EMBEDS[id];
  const link = h("a", { class: "embed-link", target: "_top" }, spec.full);
  const frame = h("iframe", { class: "embed-frame", title: spec.title, loading: "lazy" });
  frames[id] = { frame, link, key: "" };
  return h("section", { class: "pane pane-side pane-embed", id: `pane-${id}`, role: "tabpanel", "aria-labelledby": `tab-${id}` },
    h("div", { class: "embed-bar" }, link), frame);
};
const paneOf = {
  chat: chatPane,
  memory: embedPane("memory"),
  files: embedPane("files"),
  connections: embedPane("connections"),
  tickets: embedPane("tickets"),
  laws: h("section", { class: "pane pane-side", id: "pane-laws", role: "tabpanel", "aria-labelledby": "tab-laws" }, lawsRoot),
  truths: h("section", { class: "pane pane-side", id: "pane-truths", role: "tabpanel", "aria-labelledby": "tab-truths" }, truthsRoot),
  config: h("section", { class: "pane pane-side", id: "pane-config", role: "tabpanel", "aria-labelledby": "tab-config" }, configRoot),
  terminal: h("section", { class: "pane pane-side", id: "pane-terminal", role: "tabpanel", "aria-labelledby": "tab-terminal" }, termRoot),
};
const ticketBadge = h("span", { class: "count", hidden: true });
const tabEls = {};
const tablist = h("div", { class: "tabs", role: "tablist", "aria-label": "Workspace sections" }, TABS.map(([id, label]) => {
  const t = h("button", { type: "button", role: "tab", id: `tab-${id}`, "aria-controls": `pane-${id}`, class: "tab", "data-tab": id, onclick: () => setTab(id) },
    label, id === "tickets" ? ticketBadge : null);
  tabEls[id] = t;
  return t;
}));
tablist.addEventListener("keydown", (e) => {
  const order = TABS.map(([id]) => id).filter((id) => !tabEls[id].hidden);
  const i = order.indexOf(document.activeElement.dataset.tab);
  let to = null;
  if (e.key === "ArrowRight") to = order[(i + 1) % order.length];
  else if (e.key === "ArrowLeft") to = order[(i - 1 + order.length) % order.length];
  else if (e.key === "Home") to = order[0];
  else if (e.key === "End") to = order[order.length - 1];
  if (to) { e.preventDefault(); setTab(to); tabEls[to].focus(); }
});

const workspace = h("div", { class: "workspace" }, tablist, ...TABS.map(([id]) => paneOf[id]));
const main = h("main", { id: "main", class: "main", tabindex: -1 }, h("div", { class: "topbar" }, crumbs, linkStatus), banner, workspace);

const homeLink = h("a", { href: "#/", class: "switch-link" }, "Home");
const memoryLink = h("a", { href: "#/", class: "switch-link" }, "Memory");
const nav = h("nav", { class: "switch", "aria-label": "Scribe sections" }, homeLink, memoryLink);
const connectionsLink = h("a", { href: "#/", id: "nav-connections", class: "btn btn-quiet" }, "Connections");
const harnessesLink = h("a", { href: "harnesses", class: "btn btn-quiet" }, "Harnesses");
const settingsLink = h("a", { href: `${memUrl}/account`, class: "btn btn-quiet" }, "Settings");
const header = h("header", { class: "header" },
  menuBtn,
  h("a", { class: "brand brand-link", href: "./" }, h("img", { src: "/logo.svg", alt: "", width: 28, height: 28 }), h("span", { class: "brand-name", text: "Loculus Scribe" })),
  nav, h("span", { class: "header-links" }, connectionsLink, harnessesLink, settingsLink), themeBtn);

const root = document.getElementById("app");
root.replaceChildren(
  h("a", { class: "skip", href: "#main" }, "Skip to content"),
  h("div", { class: "shell" }, header, h("div", { class: "body" }, sidebar, scrim, main)));

// ---- theme -----------------------------------------------------------------

let theme = getTheme();
function paintTheme() {
  themeBtn.textContent = { system: "Auto", light: "Light", dark: "Dark" }[theme];
  themeBtn.setAttribute("aria-label", `Theme: ${theme === "system" ? "follow the system" : theme}. Activate to change.`);
}
themeBtn.addEventListener("click", () => { theme = nextTheme(theme); applyTheme(theme); paintTheme(); });
applyTheme(theme);
paintTheme();

// ---- components ------------------------------------------------------------

const transcript = new Transcript(log, {
  sendWidgetAction: (widget, action, values) => !!state.chat && state.chat.send({ type: "widget_action", widget, action, values }),
  refreshTickets: () => refreshTickets(),
  onTurn: (active) => { stopBtn.hidden = !active; },
});
stopBtn.addEventListener("click", () => { state.chat?.send({ type: "cancel" }); });

/** The board in the pane is the memory interface's own; the workspace only keeps the open count and
 *  reloads the pane when a ticket changed (a widget action of the chat, for example). */
async function refreshTickets() {
  const space = state.space;
  if (!space) return;
  const f = frames.tickets;
  if (f.key) { try { f.frame.contentWindow.location.reload(); } catch { f.key = ""; loadEmbed("tickets", EMBEDS.tickets, effectiveTab() === "tickets"); } }
  try {
    const data = await api.tickets(space, false);
    if (state.space !== space) return;
    const n = list(data.tickets).filter((t) => t.state !== "done").length;
    ticketBadge.hidden = !n; ticketBadge.textContent = n; ticketBadge.setAttribute("aria-label", `${n} open`);
  } catch { /* the badge keeps its last value */ }
}
const goTo = (id) => { location.hash = hashFor(id, effectiveTab()); };
const lawsPanel = new LawsPanel(lawsRoot, "law", goTo);
const truthsPanel = new LawsPanel(truthsRoot, "truth", goTo);
const config = new ConfigPanel(configRoot);
const terminal = new TerminalPane(termRoot);
const tree = new Tree(treeEl, (id) => { location.hash = hashFor(id, effectiveTab()); closeDrawer(); });

// ---- tabs ------------------------------------------------------------------

function effectiveTab() {
  return wide.matches && state.tab === "chat" ? state.sideTab : state.tab;
}

function setTab(id) {
  state.tab = id;
  if (id !== "chat") state.sideTab = id;
  paintTabs();
  writeHash();
}

/** The hash keeps the selected space and tab, so a reload or a shared link comes back to them. */
function hashFor(space, tab) {
  return `#/s/${encodeURIComponent(space)}${tab && tab !== "chat" ? `/${tab}` : ""}`;
}
function writeHash() {
  if (!state.space) return;
  const next = hashFor(state.space, effectiveTab());
  if (location.hash !== next) history.replaceState(null, "", next);
}

function paintTabs() {
  const eff = effectiveTab();
  tabEls.chat.hidden = wide.matches;
  for (const [id] of TABS) {
    const on = id === eff || (id === "chat" && !wide.matches && state.tab === "chat");
    tabEls[id].setAttribute("aria-selected", String(on));
    tabEls[id].tabIndex = on ? 0 : -1;
    const pane = paneOf[id];
    pane.hidden = id === "chat" ? !(wide.matches || eff === "chat") : id !== eff;
  }
  workspace.dataset.side = eff;
  paintSwitch(eff);
  for (const [id, spec] of Object.entries(EMBEDS)) loadEmbed(id, spec, eff === id);
  if (state.space) {
    if (eff === "terminal") terminal.start(state.space); // connects only if the server says so
    else terminal.stop();
    if (eff === "laws" && lawsPanel.space !== state.space) lawsPanel.load(state.space);
    if (eff === "truths" && truthsPanel.space !== state.space) truthsPanel.load(state.space);
    if (eff === "config" && config.space !== state.space) { config.space = state.space; config.load(state.space); }
  }
}
wide.addEventListener("change", paintTabs);

/** Point the pane at the page of the selected space; nothing is fetched while the tab is hidden. */
function loadEmbed(id, spec, visible) {
  const f = frames[id];
  if (!state.space) return;
  const base = `${memUrl}${spec.path(state.space)}`;
  f.link.href = base;
  const key = spec.perSpace ? state.space : "-";
  if (visible && f.key !== key) {
    f.key = key;
    f.frame.src = `${base}?embed=1`;
  }
}

function paintSwitch(eff) {
  const inMemory = eff === "memory";
  const space = state.space || "";
  homeLink.href = space ? hashFor(space, "chat") : "#/";
  memoryLink.href = space ? hashFor(space, "memory") : "#/";
  connectionsLink.href = space ? hashFor(space, "connections") : "#/";
  for (const [link, on] of [[homeLink, !inMemory], [memoryLink, inMemory]]) {
    if (on) link.setAttribute("aria-current", "page"); else link.removeAttribute("aria-current");
  }
}

// ---- drawer (narrow layout) --------------------------------------------------

function openDrawer() {
  sidebar.dataset.open = "true";
  scrim.dataset.open = "true";
  menuBtn.setAttribute("aria-expanded", "true");
  tree.focusCurrent();
}
function closeDrawer(restore = false) {
  sidebar.dataset.open = "false";
  scrim.dataset.open = "false";
  menuBtn.setAttribute("aria-expanded", "false");
  if (restore) menuBtn.focus();
}
menuBtn.addEventListener("click", () => (sidebar.dataset.open === "true" ? closeDrawer(true) : openDrawer()));
scrim.addEventListener("click", () => closeDrawer(true));
document.addEventListener("keydown", (e) => { if (e.key === "Escape" && sidebar.dataset.open === "true") closeDrawer(true); });

// ---- status ------------------------------------------------------------------

function paintLink() {
  const labels = { connecting: "Connecting…", open: "Connected", reconnecting: "Reconnecting…", unauthorized: "Not signed in" };
  linkStatus.textContent = state.online ? labels[state.link] || "" : "Offline";
  linkStatus.dataset.tone = !state.online || state.link === "reconnecting" || state.link === "unauthorized" ? "warn" : state.link === "open" ? "ok" : "";
  banner.hidden = state.online;
  banner.textContent = state.online ? "" : "You are offline. The app shell is available, but messages cannot be sent until the connection is back.";
  const ready = state.online && state.link === "open";
  input.disabled = !ready;
  sendBtn.disabled = !ready;
  input.placeholder = ready ? "Write to this bot" : state.online ? "Waiting for the connection…" : "Offline";
}
window.addEventListener("online", () => { state.online = true; paintLink(); state.chat?.nudge(); if (!state.session) boot(); });
window.addEventListener("offline", () => { state.online = false; paintLink(); });

// ---- chat --------------------------------------------------------------------

function openSpace(id) {
  if (state.chat) state.chat.close();
  state.space = id;
  const node = tree.get(id);
  tree.select(id, false);
  crumbs.replaceChildren(...tree.path(id).flatMap((n, i, all) => [
    i ? h("span", { class: "sep", "aria-hidden": "true", text: "›" }) : null,
    h(i === all.length - 1 ? "strong" : "span", i === all.length - 1 ? { "aria-current": "location", text: n.label } : { text: n.label }),
  ]).filter(Boolean));
  document.title = `${node.label} · Scribe`;
  input.setAttribute("aria-label", `Message to ${node.label}`);
  transcript.clear();
  transcript.empty("Loading conversation…");
  config.space = null;
  lawsPanel.space = null;
  truthsPanel.space = null;
  for (const [key, spec] of Object.entries(EMBEDS)) if (spec.perSpace) frames[key].key = "";
  refreshTickets();
  paintTabs();
  loadHistory(id);
  state.link = "connecting";
  state.chat = new ChatConnection(id, {
    status: (s) => { if (state.space === id) { state.link = s; if (s !== "open") transcript.interrupted(); paintLink(); } },
    event: (ev) => { if (state.space === id) transcript.handle(ev); },
    resync: () => { if (state.space === id) loadHistory(id); },
  });
  paintLink();
  state.chat.open();
}

async function loadHistory(id) {
  try {
    const data = await api.messages(id);
    if (state.space !== id) return;
    transcript.clear();
    const messages = Array.isArray(data.messages) ? data.messages : [];
    if (!messages.length) transcript.empty("No messages yet. Say hello to this space's bot.");
    for (const m of messages) transcript.addHistory(m);
    log.lastElementChild?.scrollIntoView({ block: "end" });
  } catch (e) {
    if (state.space === id) transcript.empty(e.offline ? "Cannot load the conversation while offline." : `Cannot load the conversation: ${e.message}`);
  }
}

composer.addEventListener("submit", (e) => {
  e.preventDefault();
  const value = input.value.trim();
  if (!value || !state.chat) return;
  if (!state.chat.send({ type: "message", text: value.slice(0, 4000) })) return;
  transcript.addUser(value);
  transcript.begin();
  input.value = "";
  grow();
});
input.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); composer.requestSubmit(); }
});
const grow = () => { input.style.height = "auto"; input.style.height = `${Math.min(input.scrollHeight, 200)}px`; };
input.addEventListener("input", grow);

// ---- boot --------------------------------------------------------------------

function route() {
  const m = /^#\/s\/([^/]+)(?:\/([a-z]+))?$/.exec(location.hash);
  const id = m ? decodeURIComponent(m[1]) : null;
  const tab = m && TABS.some(([t]) => t === m[2]) ? m[2] : "chat";
  if (id && tree.get(id)) {
    state.tab = tab;
    if (tab !== "chat") state.sideTab = tab;
    if (id !== state.space) openSpace(id); else paintTabs();
    return;
  }
  const first = tree.nodes?.[0];
  if (first) { history.replaceState(null, "", hashFor(first.id, "chat")); openSpace(first.id); }
}
window.addEventListener("hashchange", () => { if (tree.nodes) route(); });

function gate(error) {
  const auth = error.auth || {};
  const box = h("div", { class: "gate", role: "alert" }, h("h2", { text: "Sign in required" }));
  if (auth.login_url && /^\//.test(auth.login_url) && !auth.login_url.startsWith("//")) {
    box.append(h("p", { text: "Your session is missing or has expired." }), h("a", { class: "btn btn-primary", href: auth.login_url }, "Sign in"));
  } else {
    const id = "token-input";
    const field = h("input", { id, class: "input", type: "password", autocomplete: "off", spellcheck: "false" });
    box.append(h("p", { text: "Enter the access token of this local install." }),
      h("form", { class: "w-row", onsubmit: (e) => { e.preventDefault(); if (field.value.trim()) { setToken(field.value.trim()); boot(); } } },
        h("label", { class: "sr-only", for: id, text: "Access token" }), field, h("button", { type: "submit", class: "btn btn-primary", text: "Continue" })));
  }
  treeEl.replaceChildren();
  crumbs.replaceChildren();
  workspace.hidden = true;
  main.append(box);
  state.link = "unauthorized";
  paintLink();
}

function retryScreen(error) {
  main.querySelector(".gate")?.remove();
  const box = h("div", { class: "gate", role: "alert" }, h("h2", { text: "Cannot load the workspace" }),
    h("p", { text: error.offline ? "The server cannot be reached." : text(error.message, 300) }),
    h("button", { type: "button", class: "btn btn-primary", onclick: () => boot() }, "Try again"));
  workspace.hidden = true;
  main.append(box);
  state.link = "reconnecting";
  paintLink();
}

async function boot() {
  main.querySelector(".gate")?.remove();
  workspace.hidden = false;
  try {
    state.session = await api.session();
    tabEls.terminal.hidden = state.session.capabilities?.terminal === false;
    const data = await api.tree();
    tree.setData(Array.isArray(data.tree) ? data.tree : [], data.general || null);
    route();
    paintTabs();
  } catch (e) {
    state.session = null;
    if (e instanceof ApiError && e.unauthenticated) gate(e);
    else retryScreen(e);
  }
}

paintTabs();
paintLink();
boot();

if ("serviceWorker" in navigator) {
  navigator.serviceWorker.register(new URL("../sw.js", import.meta.url)).catch(() => { /* the app works without it */ });
}
