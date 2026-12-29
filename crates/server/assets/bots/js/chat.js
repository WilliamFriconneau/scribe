// SPDX-License-Identifier: AGPL-3.0-only
// Chat connection for one space: WebSocket with reconnect and backoff.

import { chatSocket } from "./api.js";

export class ChatConnection {
  /** handlers: { event(ev), status("connecting"|"open"|"closed"|"unauthorized"), resync() } */
  constructor(space, handlers) {
    this.space = space;
    this.handlers = handlers;
    this.socket = null;
    this.attempt = 0;
    this.timer = null;
    this.closed = false;
    this.seq = 0; // last event number received, to resume after a lost connection
  }

  open() {
    if (this.closed) return;
    this.handlers.status(this.attempt ? "reconnecting" : "connecting");
    let socket;
    try {
      socket = chatSocket(this.space, this.seq);
    } catch {
      this.#retry();
      return;
    }
    this.socket = socket;
    socket.addEventListener("open", () => {
      this.attempt = 0;
      this.handlers.status("open");
    });
    socket.addEventListener("message", (message) => {
      let ev = null;
      try {
        ev = JSON.parse(message.data);
      } catch {
        return;
      }
      if (!ev || typeof ev !== "object" || typeof ev.type !== "string") return;
      if (ev.type === "resync") {
        // The server cannot replay what was missed: start again from the stored messages.
        this.seq = Number.isSafeInteger(ev.seq) ? ev.seq : 0;
        if (this.handlers.resync) this.handlers.resync();
        return;
      }
      if (Number.isSafeInteger(ev.seq) && ev.seq > this.seq) this.seq = ev.seq;
      this.handlers.event(ev);
    });
    socket.addEventListener("close", (e) => {
      if (this.socket !== socket) return;
      this.socket = null;
      if (this.closed) return;
      if (e.code === 4401 || e.code === 4403) {
        this.handlers.status("unauthorized");
        return;
      }
      this.#retry();
    });
  }

  #retry() {
    this.handlers.status("reconnecting");
    const delay = Math.min(15000, 1000 * 2 ** this.attempt++);
    this.timer = setTimeout(() => this.open(), delay);
  }

  /** Reconnect right away (for example when the browser comes back online). */
  nudge() {
    if (this.closed || (this.socket && this.socket.readyState <= 1)) return;
    clearTimeout(this.timer);
    this.attempt = 0;
    this.open();
  }

  get ready() {
    return !!this.socket && this.socket.readyState === 1;
  }

  send(payload) {
    if (!this.ready) return false;
    this.socket.send(JSON.stringify(payload));
    return true;
  }

  close() {
    this.closed = true;
    clearTimeout(this.timer);
    if (this.socket) this.socket.close(1000);
    this.socket = null;
  }
}
