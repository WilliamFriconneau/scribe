// SPDX-License-Identifier: AGPL-3.0-only
// Scribe bots workspace: one layout (folder tree | chat | right pane), one navigation (the tab
// strip of the right pane), routing between spaces, offline handling.

import { api, setToken, ApiError } from "./api.js";
import { ChatConnection } from "./chat.js";
import { h, text, list } from "./dom.js";
import { icon } from "./icons.js";
import { t, tn, getLang, setLang, number } from "./i18n.js";
import { LawsPanel } from "./laws.js";
import { ConfigPanel } from "./panels.js";
import { PaneWidth } from "./splitter.js";
import { TerminalPane } from "./terminal.js";
import { applyTheme, getTheme, nextTheme } from "./theme.js";
import { Transcript } from "./transcript.js";
import { Tree } from "./tree.js";

const memUrl = document.querySelector('meta[name="scribe-mem-url"]')?.content || "/mem";
/** [id, icon]. The order is the order of the tab strip; Chat only exists as a tab on narrow screens. */
const TABS = [["chat", "chat"], ["memory", "memory"], ["files", "files"], ["tickets", "tickets"], ["laws", "laws"], ["truths", "truths"], ["config", "config"], ["connections", "connections"], ["terminal", "terminal"]];
// Pages of the memory interface shown in the right pane (same site, `?embed=1` leaves out their own navigation).
const EMBEDS = {
  memory: { path: (space) => `/app/space/${encodeURIComponent(space)}`, title: "embed.memory", full: "embed.memory.full", perSpace: true },
  files: { path: (space) => `/app/explorer/${encodeURIComponent(space)}`, title: "embed.files", full: "embed.files.full", perSpace: true },
  tickets: { path: (space) => `/app/dashboard/${encodeURIComponent(space)}/taches`, title: "embed.tickets", full: "embed.tickets.full", perSpace: true },
  connections: { path: () => "/connexions", title: "embed.connections", full: "embed.connections.full", perSpace: false },
};
const wide = window.matchMedia("(min-width: 64em)");
const tabLabel = (id) => t(`tab.${id}`);

const state = { space: null, node: null, tab: "chat", sideTab: "tickets", chat: null, online: navigator.onLine, link: "connecting", session: null, empty: false, laws: null, ready: false };

// ---- top bar ---------------------------------------------------------------

const themeBtn = h("button", { type: "button", class: "icon-btn", id: "theme-btn", "data-theme-toggle": "" });
const langBtn = h("button", { type: "button", class: "icon-btn", id: "lang-btn" });
const settingsLink = h("a", { href: `${memUrl}/account`, class: "icon-btn", id: "settings-link", title: t("top.settings") },
  icon("gear"), h("span", { class: "btn-label", text: t("top.settings") }));
const menuBtn = h("button", { type: "button", class: "icon-btn menu-btn", "aria-expanded": "false", "aria-controls": "sidebar", "aria-label": t("top.folders"), title: t("top.folders") }, icon("menu"));
const linkStatus = h("span", { class: "link-status", role: "status" });
const banner = h("p", { class: "banner", role: "status", hidden: true });
const header = h("header", { class: "topbar" },
  menuBtn,
  h("a", { class: "brand", href: "./" }, h("img", { src: "/logo.svg", alt: "", width: 28, height: 28 }), h("span", { class: "brand-name", text: "Loculus Scribe" })),
  h("span", { class: "topbar-gap" }), linkStatus, langBtn, themeBtn, settingsLink);

// ---- sidebar: the folder tree ----------------------------------------------

const treeEl = h("div", { class: "tree" });
const treeCount = h("span", { class: "side-count" });
const sidebar = h("aside", { id: "sidebar", class: "sidebar", "aria-label": t("tree.label"), "data-open": "false" },
  h("div", { class: "side-label", text: t("tree.title") }), treeEl, h("div", { class: "side-foot" }, treeCount));
const scrim = h("div", { class: "scrim", "data-open": "false" });

// ---- chat -------------------------------------------------------------------

const crumbs = h("nav", { class: "crumbs", "aria-label": t("chat.crumbs") });
const chips = h("div", { class: "chips" });
const chatHead = h("header", { class: "chat-head" }, crumbs, chips);
const log = h("div", { class: "messages", role: "log", "aria-label": t("chat.log"), tabindex: 0 });
const input = h("textarea", { id: "composer-input", class: "composer-input", rows: 1, autocomplete: "off", "aria-label": t("chat.message"), enterkeyhint: "send" });
const sendBtn = h("button", { type: "submit", class: "send", title: t("chat.send"), "aria-label": t("chat.send") }, icon("send", { size: 18 }));
const stopBtn = h("button", { type: "button", class: "send stop", id: "stop-btn", hidden: true, title: t("chat.stop"), "aria-label": t("chat.stop.long") }, icon("stop", { size: 16 }));
const composer = h("form", { class: "composer" }, input, stopBtn, sendBtn);
const chatPane = h("section", { class: "pane pane-chat", id: "pane-chat", role: "tabpanel", "aria-labelledby": "tab-chat" }, chatHead, log, composer);

// ---- right pane: one strip of tabs, one toolbar, one body ----------------------

const frames = {};
const lawsRoot = h("div", {});
const truthsRoot = h("div", {});
const configRoot = h("div", {});
const termRoot = h("div", { class: "term-root" });
const paneSub = {};
const addTicketBtn = h("button", { type: "button", class: "btn btn-sm btn-primary", id: "add-ticket" }, icon("plus", { size: 14 }), t("tickets.add"));

function sidePane(id, body, { embed = false, actions = [] } = {}) {
  const sub = h("span", { class: "pane-sub" });
  paneSub[id] = sub;
  const bar = h("div", { class: "pane-bar" },
    h("div", { class: "pane-title" }, h("strong", { class: "pane-name", text: tabLabel(id) }), sub),
    h("div", { class: "pane-actions" }, ...actions));
  return h("section", { class: `pane pane-side${embed ? " pane-embed" : ""}`, id: `pane-${id}`, role: "tabpanel", "aria-labelledby": `tab-${id}` },
    bar, h("div", { class: "pane-body" }, body));
}
function embedPane(id) {
  const spec = EMBEDS[id];
  const link = h("a", { class: "icon-btn embed-link", target: "_top", title: t(spec.full), "aria-label": t(spec.full) }, icon("external", { size: 16 }));
  const frame = h("iframe", { class: "embed-frame", title: t(spec.title), loading: "lazy" });
  const loading = h("p", { class: "embed-loading", role: "status", text: t("loading") });
  frames[id] = { frame, link, key: "", loading };
  frame.addEventListener("load", () => { loading.hidden = true; syncFrameTheme(frame); });
  return sidePane(id, [loading, frame], { embed: true, actions: id === "tickets" ? [addTicketBtn, link] : [link] });
}
const paneOf = {
  chat: chatPane,
  memory: embedPane("memory"),
  files: embedPane("files"),
  tickets: embedPane("tickets"),
  laws: sidePane("laws", lawsRoot),
  truths: sidePane("truths", truthsRoot),
  config: sidePane("config", configRoot),
  connections: embedPane("connections"),
  terminal: sidePane("terminal", termRoot),
};

const tabEls = {};
const countEls = {};
const tablist = h("div", { class: "tabs", role: "tablist", "aria-label": t("tabs.label") }, TABS.map(([id, ico]) => {
  const count = h("span", { class: "count", hidden: true });
  countEls[id] = count;
  const tab = h("button", { type: "button", role: "tab", id: `tab-${id}`, "aria-controls": `pane-${id}`, class: "tab", "data-tab": id, title: tabLabel(id), onclick: () => setTab(id) },
    icon(ico, { size: 18 }), h("span", { class: "tab-label", text: tabLabel(id) }), count);
  tabEls[id] = tab;
  return tab;
}));
tablist.addEventListener("keydown", (e) => {
  const order = TABS.map(([id]) => id).filter((id) => !tabEls[id].hidden && tabEls[id].offsetParent !== null);
  const i = order.indexOf(document.activeElement.dataset.tab);
  let to = null;
  if (e.key === "ArrowRight") to = order[(i + 1) % order.length];
  else if (e.key === "ArrowLeft") to = order[(i - 1 + order.length) % order.length];
  else if (e.key === "Home") to = order[0];
  else if (e.key === "End") to = order[order.length - 1];
  if (to) { e.preventDefault(); setTab(to); tabEls[to].focus(); }
});

const splitter = h("div", { class: "splitter", role: "separator", "aria-orientation": "vertical", "aria-label": t("pane.resize"), tabindex: 0, title: t("pane.resize.hint") });
const workspace = h("div", { class: "workspace" }, tablist, ...TABS.map(([id]) => paneOf[id]), splitter);
const main = h("main", { id: "main", class: "main", tabindex: -1 }, banner, workspace);

const root = document.getElementById("app");
root.replaceChildren(
  h("a", { class: "skip", href: "#main" }, t("skip")),
  h("div", { class: "shell" }, header, h("div", { class: "body" }, sidebar, scrim, main)));

const paneWidth = new PaneWidth(workspace, splitter);

/** A pill that is cut by the ellipsis gets its full text as a tooltip, once, when the pointer reaches it. */
document.addEventListener("pointerover", (e) => {
  const el = e.target instanceof Element ? e.target.closest(".tag, .count, .badge, .pill, .chip, .tree-name, .crumbs span, .crumbs strong") : null;
  if (el && !el.title && el.scrollWidth > el.clientWidth) el.title = el.textContent;
});

// ---- theme and language ------------------------------------------------------

let theme = getTheme();
const THEME_ICON = { system: "auto", light: "sun", dark: "moon" };
function paintTheme() {
  const name = t(`theme.${theme}`);
  themeBtn.replaceChildren(icon(THEME_ICON[theme]), h("span", { class: "btn-label", text: name }));
  themeBtn.setAttribute("aria-label", t("theme.aria", { name }));
  themeBtn.title = t("theme.aria", { name });
}
function syncFrameTheme(frame) {
  try {
    const el = frame.contentDocument?.documentElement;
    if (!el) return;
    if (theme === "system") el.removeAttribute("data-theme"); else el.setAttribute("data-theme", theme);
  } catch { /* not the same origin: it follows the system setting */ }
}
themeBtn.addEventListener("click", () => {
  theme = nextTheme(theme);
  applyTheme(theme);
  paintTheme();
  for (const f of Object.values(frames)) syncFrameTheme(f.frame);
});
applyTheme(theme);
paintTheme();

const otherLang = getLang() === "fr" ? "en" : "fr";
langBtn.replaceChildren(icon("globe"), h("span", { class: "btn-label", text: getLang().toUpperCase() }));
langBtn.setAttribute("aria-label", t("lang.aria", { name: t(`lang.${otherLang}`) }));
langBtn.title = t("lang.aria", { name: t(`lang.${otherLang}`) });
langBtn.addEventListener("click", () => { setLang(otherLang); location.reload(); });

// ---- components ------------------------------------------------------------

const transcript = new Transcript(log, {
  sendWidgetAction: (widget, action, values) => !!state.chat && state.chat.send({ type: "widget_action", widget, action, values }),
  refreshTickets: () => refreshTickets(),
  onTurn: (active) => { stopBtn.hidden = !active; sendBtn.hidden = active; },
});
stopBtn.addEventListener("click", () => { state.chat?.send({ type: "cancel" }); });

const compact = (n) => (n >= 1000 ? new Intl.NumberFormat(getLang(), { notation: "compact", maximumFractionDigits: 1 }).format(n) : String(n));
function setCount(id, n, label) {
  const el = countEls[id];
  const shown = Number.isFinite(n) && n > 0;
  el.hidden = !shown;
  el.textContent = shown ? compact(n) : "";
  if (shown && label) { el.setAttribute("aria-label", label); el.title = label; } else { el.removeAttribute("aria-label"); el.removeAttribute("title"); }
  if (id === "tickets") state.tickets = shown ? n : 0;
  paintSub();
}
function paintSub() {
  const n = state.tickets || 0;
  paneSub.tickets.textContent = state.node ? `${state.node.label}${n ? ` · ${tn("tickets.open", n)}` : ""}` : "";
  for (const id of Object.keys(paneSub)) if (id !== "tickets") paneSub[id].textContent = state.node ? state.node.label : "";
  for (const el of Object.values(paneSub)) el.title = el.textContent;
}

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
    const n = list(data.tickets).filter((x) => x.state !== "done").length;
    setCount("tickets", n, tn("tickets.open", n));
  } catch { /* the count keeps its last value */ }
}
const onLaws = (data) => {
  state.laws = data;
  const size = data?.effective?.size;
  if (!size) return;
  setCount("laws", size.laws?.entries, tn("law.count", size.laws?.entries || 0));
  setCount("truths", size.truths?.entries, tn("truth.count", size.truths?.entries || 0));
  if (state.empty) paintWelcome();
};
const goTo = (id) => { location.hash = hashFor(id, effectiveTab()); };
const lawsPanel = new LawsPanel(lawsRoot, "law", goTo, onLaws);
const truthsPanel = new LawsPanel(truthsRoot, "truth", goTo, onLaws);
const config = new ConfigPanel(configRoot);
const terminal = new TerminalPane(termRoot);
const tree = new Tree(treeEl, (id) => { location.hash = hashFor(id, effectiveTab()); closeDrawer(); });

addTicketBtn.addEventListener("click", () => {
  const f = frames.tickets;
  const open = () => {
    try {
      const doc = f.frame.contentDocument;
      const add = doc?.querySelector("details.kadd");
      if (!add) return false;
      add.open = true;
      add.querySelector("input[name=title]")?.focus();
      return true;
    } catch { return false; }
  };
  if (!open()) f.frame.addEventListener("load", open, { once: true });
});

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
  workspace.dataset.layout = wide.matches ? "wide" : "narrow";
  for (const [id] of TABS) {
    const on = id === eff || (id === "chat" && !wide.matches && state.tab === "chat");
    tabEls[id].setAttribute("aria-selected", String(on));
    tabEls[id].tabIndex = on ? 0 : -1;
    const pane = paneOf[id];
    pane.hidden = id === "chat" ? !(wide.matches || eff === "chat") : id !== eff;
  }
  workspace.dataset.side = eff;
  addTicketBtn.hidden = eff !== "tickets";
  for (const [id, spec] of Object.entries(EMBEDS)) loadEmbed(id, spec, eff === id);
  if (state.space) {
    if (eff === "terminal") terminal.start(state.space); // connects only if the server says so
    else terminal.stop();
    if (eff === "laws" && lawsPanel.space !== state.space) lawsPanel.load(state.space);
    if (eff === "truths" && truthsPanel.space !== state.space) truthsPanel.load(state.space);
    if (eff === "config" && config.space !== state.space) { config.space = state.space; config.load(state.space); }
  }
  tabEls[eff]?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  paneWidth.apply();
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
    f.loading.hidden = false;
    f.frame.src = `${base}?embed=1`;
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
  const labels = { connecting: t("link.connecting"), open: t("link.open"), reconnecting: t("link.reconnecting"), unauthorized: t("link.unauthorized") };
  const label = state.online ? labels[state.link] || "" : t("link.offline");
  linkStatus.replaceChildren(h("span", { class: "dot", "aria-hidden": "true" }), h("span", { class: "link-text", text: label }));
  linkStatus.dataset.tone = !state.online || state.link === "reconnecting" || state.link === "unauthorized" ? "warn" : state.link === "open" ? "ok" : "";
  banner.hidden = state.online;
  banner.textContent = state.online ? "" : t("offline.banner");
  const ready = state.online && state.link === "open";
  input.disabled = !ready;
  sendBtn.disabled = !ready;
  input.placeholder = ready ? t("chat.placeholder") : state.online ? t("chat.waiting") : t("link.offline");
  for (const b of log.querySelectorAll(".suggestion")) b.disabled = !ready;
}
window.addEventListener("online", () => { state.online = true; paintLink(); state.chat?.nudge(); if (!state.session) boot(); });
window.addEventListener("offline", () => { state.online = false; paintLink(); });

// ---- chat --------------------------------------------------------------------

const providerOf = (node) => (node.provider ? text(node.provider, 40) : "");

function paintHead(node) {
  const full = tree.path(node.id);
  // Deep folders: the last three levels, the rest is one ellipsis.
  const path = full.length > 3 ? [{ label: "…" }, ...full.slice(-3)] : full;
  crumbs.replaceChildren(...path.flatMap((n, i, all) => [
    i ? h("span", { class: "sep", "aria-hidden": "true", text: "›" }) : null,
    h(i === all.length - 1 ? "strong" : "span", i === all.length - 1 ? { "aria-current": "location", text: n.label } : { text: n.label }),
  ]).filter(Boolean));
  const out = [];
  if (providerOf(node)) {
    out.push(h("span", { class: "chip", "data-provider": node.provider, title: [node.provider, node.model].filter(Boolean).join(" · ") },
      h("span", { class: "prov-dot", "aria-hidden": "true" }), providerOf(node)));
  }
  if (Number.isFinite(node.notes)) out.push(h("span", { class: "chip chip-notes", text: tn("chip.notes", node.notes) }));
  chips.replaceChildren(...out);
}

function openSpace(id) {
  if (state.chat) state.chat.close();
  state.space = id;
  const node = tree.get(id);
  state.node = node;
  state.laws = null;
  tree.select(id, false);
  paintHead(node);
  document.title = `${node.label} · Scribe`;
  input.setAttribute("aria-label", t("chat.to", { name: node.label }));
  transcript.clear();
  transcript.empty(t("chat.loading"));
  state.empty = false;
  config.space = null;
  lawsPanel.space = null;
  truthsPanel.space = null;
  for (const [key, spec] of Object.entries(EMBEDS)) if (spec.perSpace) frames[key].key = "";
  setCount("memory", node.notes, tn("chip.notes", node.notes || 0));
  setCount("laws", 0);
  setCount("truths", 0);
  setCount("tickets", node.tickets_open || 0, tn("tickets.open", node.tickets_open || 0));
  refreshTickets();
  api.laws(id).then((data) => { if (state.space === id) onLaws(data); }).catch(() => { /* the counts stay empty */ });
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

const SUGGESTIONS = ["suggest.review", "suggest.laws", "suggest.tickets", "suggest.recent"];

/** The empty conversation: what this bot is, what applies to it, and a few ways to start. */
function paintWelcome() {
  const node = state.node;
  if (!node) return;
  const size = state.laws?.effective?.size;
  const facts = [];
  if (size) {
    facts.push(h("button", { type: "button", class: "pill pill-link", onclick: () => setTab("laws") }, icon("laws", { size: 14 }), tn("law.count", size.laws?.entries || 0)));
    facts.push(h("button", { type: "button", class: "pill pill-link", onclick: () => setTab("truths") }, icon("truths", { size: 14 }), tn("truth.count", size.truths?.entries || 0)));
  }
  if (Number.isFinite(node.notes)) facts.push(h("span", { class: "pill" }, icon("memory", { size: 14 }), tn("chip.notes", node.notes)));
  const ready = state.online && state.link === "open";
  transcript.welcome(h("div", { class: "welcome-inner" },
    h("div", { class: "welcome-mark", "aria-hidden": "true" }, icon("bot", { size: 22 })),
    h("h2", { text: t("welcome.title", { name: node.label }) }),
    h("p", { class: "welcome-text", text: t("welcome.text") }),
    facts.length ? h("div", { class: "welcome-facts" }, ...facts) : null,
    h("div", { class: "suggestions", role: "group", "aria-label": t("welcome.suggestions") },
      SUGGESTIONS.map((key) => h("button", { type: "button", class: "suggestion", disabled: !ready || undefined, onclick: () => sendMessage(t(key)) }, t(key))))));
}

async function loadHistory(id) {
  try {
    const data = await api.messages(id);
    if (state.space !== id) return;
    transcript.clear();
    const messages = Array.isArray(data.messages) ? data.messages : [];
    state.empty = !messages.length;
    if (state.empty) paintWelcome();
    for (const m of messages) transcript.addHistory(m);
    log.lastElementChild?.scrollIntoView({ block: "end" });
  } catch (e) {
    if (state.space === id) transcript.empty(e.offline ? t("chat.offline") : t("chat.failed", { message: e.message }));
  }
}

function sendMessage(value) {
  value = value.trim();
  if (!value || !state.chat) return false;
  if (!state.chat.send({ type: "message", text: value.slice(0, 4000) })) return false;
  state.empty = false;
  transcript.addUser(value);
  transcript.begin();
  return true;
}
composer.addEventListener("submit", (e) => {
  e.preventDefault();
  if (!sendMessage(input.value)) return;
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
  const tab = m && TABS.some(([x]) => x === m[2]) ? m[2] : "chat";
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
  const box = h("div", { class: "gate", role: "alert" }, h("h2", { text: t("gate.title") }));
  if (auth.login_url && /^\//.test(auth.login_url) && !auth.login_url.startsWith("//")) {
    box.append(h("p", { text: t("gate.expired") }), h("a", { class: "btn btn-primary", href: auth.login_url }, t("gate.signin")));
  } else {
    const id = "token-input";
    const field = h("input", { id, class: "input", type: "password", autocomplete: "off", spellcheck: "false" });
    box.append(h("p", { text: t("gate.token") }),
      h("form", { class: "w-row", onsubmit: (e) => { e.preventDefault(); if (field.value.trim()) { setToken(field.value.trim()); boot(); } } },
        h("label", { class: "sr-only", for: id, text: t("gate.token.label") }), field, h("button", { type: "submit", class: "btn btn-primary", text: t("gate.continue") })));
  }
  treeEl.replaceChildren();
  crumbs.replaceChildren();
  chips.replaceChildren();
  workspace.hidden = true;
  main.append(box);
  state.link = "unauthorized";
  paintLink();
}

function retryScreen(error) {
  main.querySelector(".gate")?.remove();
  const box = h("div", { class: "gate", role: "alert" }, h("h2", { text: t("gate.cannot") }),
    h("p", { text: error.offline ? t("gate.unreachable") : text(error.message, 300) }),
    h("button", { type: "button", class: "btn btn-primary", onclick: () => boot() }, t("retry")));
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
    treeCount.textContent = tn("tree.total", tree.index.size);
    route();
    paintTabs();
    paneWidth.apply();
  } catch (e) {
    state.session = null;
    if (e instanceof ApiError && e.unauthenticated) gate(e);
    else retryScreen(e);
  }
}

tabEls.terminal.hidden = true;
paintTabs();
paintLink();
boot();

if ("serviceWorker" in navigator) {
  navigator.serviceWorker.register(new URL("../sw.js", import.meta.url)).catch(() => { /* the app works without it */ });
}
