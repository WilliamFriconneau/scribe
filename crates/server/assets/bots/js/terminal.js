// SPDX-License-Identifier: AGPL-3.0-only
// Terminal pane. It never opens a connection unless the server says a
// terminal is available for the space (POST spaces/{id}/terminal).

import { api, terminalSocket } from "./api.js";
import { h } from "./dom.js";

let loading = null;
function loadXterm() {
  if (window.Terminal && window.FitAddon) return Promise.resolve();
  if (loading) return loading;
  const base = new URL("../vendor/xterm/", import.meta.url);
  const script = (name) => new Promise((resolve, reject) => {
    const s = document.createElement("script");
    s.src = new URL(name, base);
    s.onload = resolve;
    s.onerror = () => reject(new Error(`Cannot load ${name}`));
    document.head.append(s);
  });
  const css = document.createElement("link");
  css.rel = "stylesheet";
  css.href = new URL("xterm.css", base);
  document.head.append(css);
  loading = script("xterm.js").then(() => script("addon-fit.js")).catch((e) => { loading = null; throw e; });
  return loading;
}

const cssVar = (name) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();

export class TerminalPane {
  constructor(root) {
    this.root = root;
    this.space = null;
    this.socket = null;
    this.term = null;
    this.fit = null;
    this.observer = null;
    this.generation = 0;
    this.show("idle");
  }

  show(kind, detail) {
    this.root.replaceChildren();
    const box = h("div", { class: "pane-state", role: "status" });
    if (kind === "unavailable") {
      box.append(h("h3", { text: "Terminal unavailable" }),
        h("p", { text: detail || "The server does not offer a terminal for this space." }));
    } else if (kind === "checking") box.append(h("p", { text: "Checking terminal availability…" }));
    else if (kind === "error") {
      box.append(h("h3", { text: "Terminal unavailable" }), h("p", { text: detail }),
        h("button", { type: "button", class: "btn", onclick: () => this.start(this.space) }, "Try again"));
    } else if (kind === "closed") {
      box.append(h("p", { text: "The terminal session ended." }),
        h("button", { type: "button", class: "btn", onclick: () => this.start(this.space) }, "Reconnect"));
    } else box.append(h("p", { text: "Open this tab to start a terminal session." }));
    this.root.append(box);
  }

  /** Called when the pane becomes visible for a space. */
  async start(space) {
    if (this.space === space && this.socket && this.socket.readyState <= 1) { this.refit(); return; }
    this.stop();
    this.space = space;
    const gen = ++this.generation;
    this.show("checking");
    let info;
    try {
      info = await api.terminal(space);
    } catch (e) {
      if (gen === this.generation) this.show("error", e.offline ? "The server cannot be reached." : e.message);
      return;
    }
    if (gen !== this.generation) return;
    if (!info || info.available !== true) { this.show("unavailable", info && info.reason); return; }
    try {
      await loadXterm();
    } catch (e) {
      if (gen === this.generation) this.show("error", e.message);
      return;
    }
    if (gen !== this.generation) return;

    this.root.replaceChildren();
    const host = h("div", { class: "term-host", role: "application", "aria-label": "Terminal. Press Escape then Tab to leave." });
    this.root.append(host);
    const term = new window.Terminal({
      fontFamily: cssVar("--mono") || "monospace",
      fontSize: 13,
      cursorBlink: true,
      theme: { background: cssVar("--term-bg"), foreground: cssVar("--term-fg"), cursor: cssVar("--term-fg") },
    });
    const fit = new window.FitAddon.FitAddon();
    term.loadAddon(fit);
    term.open(host);
    this.term = term;
    this.fit = fit;
    const socket = terminalSocket(info);
    this.socket = socket;
    const send = (payload) => socket.readyState === 1 && socket.send(JSON.stringify(payload));
    socket.addEventListener("open", () => { this.refit(); term.focus(); });
    socket.addEventListener("message", (m) => {
      try {
        const msg = JSON.parse(m.data);
        if (msg.t === "o" && typeof msg.d === "string") term.write(msg.d);
      } catch { /* ignore malformed frames */ }
    });
    socket.addEventListener("close", () => { if (gen === this.generation) { this.dispose(); this.show("closed"); } });
    term.onData((d) => send({ t: "i", d }));
    term.onResize(({ cols, rows }) => send({ t: "r", cols, rows }));
    this.observer = new ResizeObserver(() => this.refit());
    this.observer.observe(host);
  }

  refit() {
    try { if (this.fit && this.root.offsetParent) this.fit.fit(); } catch { /* not laid out yet */ }
  }

  dispose() {
    if (this.observer) this.observer.disconnect();
    if (this.term) this.term.dispose();
    this.observer = this.term = this.fit = null;
  }

  stop() {
    this.generation++;
    if (this.socket) { const s = this.socket; this.socket = null; s.close(1000); }
    this.dispose();
    this.show("idle");
  }
}
