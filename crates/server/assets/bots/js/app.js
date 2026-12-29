// SPDX-License-Identifier: AGPL-3.0-only
// Scribe bots workspace: shell, routing between spaces, offline handling.

import { api, setToken, ApiError } from "./api.js";
import { ChatConnection } from "./chat.js";
import { h, text } from "./dom.js";
import { LawsPanel } from "./laws.js";
import { ConfigPanel, TicketsPanel } from "./panels.js";
import { TerminalPane } from "./terminal.js";
import { applyTheme, getTheme, nextTheme } from "./theme.js";
import { Transcript } from "./transcript.js";
import { Tree } from "./tree.js";

const memUrl = document.querySelector('meta[name="scribe-mem-url"]')?.content || "/mem";
const TABS = [["chat", "Chat"], ["tickets", "Tickets"], ["laws", "Laws"], ["truths", "Truths"], ["config", "Config"], ["terminal", "Terminal"]];
const wide = window.matchMedia("(min-width: 69em)");

const state = { space: null, tab: "chat", sideTab: "tickets", chat: null, online: navigator.onLine, link: "connecting", session: null };

// ---- shell -----------------------------------------------------------------

const themeBtn = h("button", { type: "button", class: "btn btn-quiet", id: "theme-btn" });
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

const ticketsRoot = h("div", {});
const lawsRoot = h("div", {});
const truthsRoot = h("div", {});
const configRoot = h("div", {});
const termRoot = h("div", { class: "term-root" });
const paneOf = {
  chat: chatPane,
  tickets: h("section", { class: "pane pane-side", id: "pane-tickets", role: "tabpanel", "aria-labelledby": "tab-tickets" }, ticketsRoot),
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

const workspace = h("div", { class: "workspace" }, tablist, paneOf.chat, paneOf.tickets, paneOf.laws, paneOf.truths, paneOf.config, paneOf.terminal);
const main = h("main", { id: "main", class: "main", tabindex: -1 }, h("div", { class: "topbar" }, crumbs, linkStatus), banner, workspace);

const nav = h("nav", { class: "switch", "aria-label": "Scribe sections" },
  h("a", { href: "./", "aria-current": "page", class: "switch-link" }, "Home"),
  h("a", { href: memUrl, class: "switch-link" }, "Memory"));
const header = h("header", { class: "header" },
  menuBtn,
  h("div", { class: "brand" }, h("span", { class: "brand-mark", "aria-hidden": "true", text: "S" }), h("span", { class: "brand-name", text: "Scribe" })),
  nav, themeBtn);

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
  refreshTickets: () => tickets.load(state.space),
  onTurn: (active) => { stopBtn.hidden = !active; },
});
stopBtn.addEventListener("click", () => { state.chat?.send({ type: "cancel" }); });
const tickets = new TicketsPanel(ticketsRoot, (n) => { ticketBadge.hidden = !n; ticketBadge.textContent = n; ticketBadge.setAttribute("aria-label", `${n} open`); });
const goTo = (id) => { location.hash = `#/s/${encodeURIComponent(id)}`; };
const lawsPanel = new LawsPanel(lawsRoot, "law", goTo);
const truthsPanel = new LawsPanel(truthsRoot, "truth", goTo);
const config = new ConfigPanel(configRoot);
const terminal = new TerminalPane(termRoot);
const tree = new Tree(treeEl, (id) => { location.hash = `#/s/${encodeURIComponent(id)}`; closeDrawer(); });

// ---- tabs ------------------------------------------------------------------

function effectiveTab() {
  return wide.matches && state.tab === "chat" ? state.sideTab : state.tab;
}

function setTab(id) {
  state.tab = id;
  if (id !== "chat") state.sideTab = id;
  paintTabs();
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
  if (state.space) {
    if (eff === "terminal") terminal.start(state.space); // connects only if the server says so
    else terminal.stop();
    if (eff === "laws" && lawsPanel.space !== state.space) lawsPanel.load(state.space);
    if (eff === "truths" && truthsPanel.space !== state.space) truthsPanel.load(state.space);
    if (eff === "config" && config.space !== state.space) { config.space = state.space; config.load(state.space); }
  }
}
wide.addEventListener("change", paintTabs);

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
  tickets.load(id);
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
  const m = /^#\/s\/(.+)$/.exec(location.hash);
  const id = m ? decodeURIComponent(m[1]) : null;
  if (id && tree.get(id)) { if (id !== state.space) openSpace(id); return; }
  const first = tree.nodes?.[0];
  if (first) { history.replaceState(null, "", `#/s/${encodeURIComponent(first.id)}`); openSpace(first.id); }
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
