// SPDX-License-Identifier: AGPL-3.0-only
// Turns the chat event stream (and stored history) into DOM.
//
// Events: delta, agent_start, agent_delta, agent_end, widget, widget_action,
// done, error (see docs/bots-api-draft.md). History replays through the same
// code path, so a reloaded widget comes back in its settled state.

import { h, text } from "./dom.js";
import { renderWidget } from "./widgets.js";

export class Transcript {
  constructor(el, ctx) {
    this.el = el; // the scrolling log element
    this.ctx = ctx; // { sendWidgetAction(widget, action, values), refreshTickets() }
    this.turn = null;
    this.widgets = new Map();
  }

  clear() {
    this.el.replaceChildren();
    this.turn = null;
    this.widgets.clear();
    this.ctx.onTurn?.(false);
  }

  empty(message) {
    this.el.replaceChildren(h("p", { class: "empty", text: message }));
  }

  addUser(value) {
    this.#dropEmpty();
    this.el.append(h("article", { class: "msg user", "aria-label": "You" }, h("div", { class: "bubble" }, h("p", { class: "txt", text: text(value, 8000) }))));
    this.#scroll();
  }

  /** Stored message: { role, text, events? } */
  addHistory(message) {
    if (message.role === "user") return this.addUser(message.text);
    this.begin();
    if (Array.isArray(message.events) && message.events.length) {
      for (const ev of message.events) this.handle(ev, true);
    } else this.handle({ type: "delta", text: text(message.text, 20000) }, true);
    this.end();
  }

  begin() {
    this.#dropEmpty();
    const body = h("div", { class: "bubble" });
    const article = h("article", { class: "msg assistant", "aria-label": "Assistant" }, body);
    this.el.append(article);
    this.turn = { article, body, agents: new Map(), target: null };
    this.el.setAttribute("aria-busy", "true");
    this.ctx.onTurn?.(true);
  }

  end() {
    if (this.turn && !this.turn.body.firstElementChild) this.turn.article.remove();
    this.turn = null;
    this.el.removeAttribute("aria-busy");
    this.ctx.onTurn?.(false);
  }

  /** Connection lost: close the open turn and release widgets waiting for a reply. */
  interrupted() {
    if (this.turn) this.end();
    for (const w of this.widgets.values()) w.reset();
  }

  get active() {
    return !!this.turn;
  }

  handle(ev, replay = false) {
    if (ev.type === "widget_action") {
      const w = this.widgets.get(ev.widget);
      if (w) w.apply(ev);
      return;
    }
    if (ev.type === "done") {
      if (this.turn) this.end();
      return;
    }
    if (!this.turn) this.begin();
    const t = this.turn;
    switch (ev.type) {
      case "delta":
        this.#append(t.body, text(ev.text, 20000));
        break;
      case "agent_start": {
        const parent = (ev.parent && t.agents.get(ev.parent)) || t.body;
        const state = h("span", { class: "agent-state", text: "working" });
        const body = h("div", { class: "agent-body" });
        const details = h("details", { class: "agent", open: true },
          h("summary", {}, h("span", { class: "agent-label", text: text(ev.label, 80) || "Agent" }),
            ev.provider || ev.space ? h("span", { class: "agent-meta", text: ` ${[ev.provider, ev.space].filter(Boolean).map((x) => text(x, 60)).join(" · ")} ` }) : null, state),
          body);
        parent.append(details);
        t.agents.set(ev.id, body);
        body._state = state;
        body._details = details;
        break;
      }
      case "agent_delta": {
        const body = t.agents.get(ev.id);
        if (body) this.#append(body, text(ev.text, 20000));
        break;
      }
      case "agent_end": {
        const body = t.agents.get(ev.id);
        if (body) {
          body._state.textContent = "done";
          if (replay) body._details.open = false;
        }
        break;
      }
      case "widget": {
        const target = (ev.agent && t.agents.get(ev.agent)) || t.body;
        const w = renderWidget(ev, { send: (action, values) => this.ctx.sendWidgetAction(ev.id, action, values), refreshTickets: this.ctx.refreshTickets });
        this.widgets.set(ev.id, w);
        target.append(w.el);
        break;
      }
      case "error":
        t.body.append(h("p", { class: "msg-error", role: "alert", text: text(ev.message, 400) || "Something went wrong." }));
        break;
      default:
        break; // unknown event types are ignored
    }
    if (!replay) this.#scroll();
  }

  #append(container, value) {
    const last = container.lastElementChild;
    let p = last && last.classList.contains("txt") ? last : null;
    if (!p) {
      p = h("p", { class: "txt" });
      container.append(p);
    }
    p.append(document.createTextNode(value)); // text node: never parsed as HTML
  }

  #dropEmpty() {
    const e = this.el.querySelector(":scope > .empty");
    if (e) e.remove();
  }

  #scroll() {
    // The log scrolls on wide screens, the page scrolls on phones: scrollIntoView
    // moves whichever one scrolls. Only follow the stream when already near the end.
    const last = this.el.lastElementChild;
    if (!last) return;
    const scroller = this.el.scrollHeight > this.el.clientHeight + 1 ? this.el : document.scrollingElement;
    const gap = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight;
    if (gap < 240) last.scrollIntoView({ block: "end" });
  }
}
