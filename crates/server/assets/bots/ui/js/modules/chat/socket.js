// SPDX-License-Identifier: AGPL-3.0-only
// Chat WebSocket of one folder: `scribe.v1` subprotocol, numbered frames, resume after a lost
// connection with `?after=<seq>`, back-off from 1 s doubling to 15 s. The secret of a local
// install travels as a subprotocol, never in the URL.

export const SUBPROTOCOL = "scribe.v1";
export const BACKOFF_MIN = 1000;
export const BACKOFF_MAX = 15000;

/** The secret the frame kept from the sign-in link of a local install, or null (cookie session). */
export function sessionBearer() {
  try {
    return sessionStorage.getItem("scribe.bots.token");
  } catch {
    return null;
  }
}

/** Delay before reconnect attempt number `attempt` (0 based). */
export const backoff = (attempt) => Math.min(BACKOFF_MAX, BACKOFF_MIN * 2 ** attempt);

export function socketUrl(location, folder, after = null) {
  const url = new URL(`/api/bots/v1/spaces/${encodeURIComponent(folder)}/chat`, location.href || location);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  if (after !== null) url.searchParams.set("after", String(after));
  return url;
}

export function treeSocketUrl(location, after = 0) {
  const url = new URL("/api/bots/v1/tree/events", location.href || location);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  if (after > 0) url.searchParams.set("after", String(after));
  return url;
}

function createChannelSocket(pathFor, handlers, { bearer = null, WebSocketImpl = globalThis.WebSocket, timers = globalThis } = {}) {
  let socket = null;
  // null until the server said where this client stands: a first frame, or the `state` reply.
  let seq = null;
  let attempt = 0;
  let timer = 0;
  let closed = false;

  function open() {
    if (closed) return;
    handlers.status?.(attempt ? "reconnecting" : "connecting");
    let current;
    try {
      current = new WebSocketImpl(pathFor(seq), bearer ? [SUBPROTOCOL, `bearer.${bearer}`] : [SUBPROTOCOL]);
    } catch {
      retry();
      return;
    }
    socket = current;
    current.addEventListener("open", () => {
      attempt = 0;
      handlers.status?.("open");
    });
    current.addEventListener("message", (message) => {
      let frame = null;
      try {
        frame = JSON.parse(message.data);
      } catch {
        return;
      }
      if (!frame || typeof frame !== "object" || typeof frame.type !== "string") return;
      if (frame.type === "resync") {
        seq = Number.isSafeInteger(frame.seq) ? frame.seq : 0;
        handlers.resync?.();
        return;
      }
      // A line that drops before the first numbered frame still resumes from where it attached.
      if (seq === null && Number.isSafeInteger(frame.resume_from)) seq = frame.resume_from;
      if (Number.isSafeInteger(frame.seq)) {
        // A replay never repeats a frame; ignore one that does anyway.
        if (frame.seq <= seq) return;
        seq = frame.seq;
      }
      handlers.event?.(frame);
    });
    current.addEventListener("close", (event) => {
      if (socket !== current) return;
      socket = null;
      if (closed) return;
      if (event.code === 4401 || event.code === 4403) {
        handlers.status?.("unauthorized");
        return;
      }
      retry();
    });
  }

  function retry() {
    handlers.status?.("reconnecting");
    const delay = backoff(attempt);
    attempt += 1;
    timer = timers.setTimeout(open, delay);
  }

  return {
    open,
    get ready() {
      return Boolean(socket) && socket.readyState === 1;
    },
    get seq() {
      return seq ?? 0;
    },
    send(payload) {
      if (!socket || socket.readyState !== 1) return false;
      socket.send(JSON.stringify(payload));
      return true;
    },
    /** Reconnect now (the browser came back online, the tab came back to the front). */
    nudge() {
      if (closed || (socket && socket.readyState <= 1)) return;
      timers.clearTimeout(timer);
      attempt = 0;
      open();
    },
    close() {
      closed = true;
      timers.clearTimeout(timer);
      const current = socket;
      socket = null;
      current?.close(1000);
    },
  };
}

/**
 * handlers: `event(frame)`, `status("connecting" | "open" | "reconnecting" | "unauthorized" | "closed")`,
 * `resync()` (the server cannot replay: reload the stored messages).
 * Options: `bearer` (the secret of a local install), `WebSocketImpl`, `location`, `timers` ({ setTimeout, clearTimeout }) for tests.
 */
export function createChatSocket(folder, handlers, options = {}) {
  const location = options.location ?? globalThis.location;
  return createChannelSocket((seq) => socketUrl(location, folder, seq), handlers, options);
}

/** Live folder-tree changes for the signed-in account, same protocol as a chat socket. */
export function createTreeSocket(handlers, options = {}) {
  const location = options.location ?? globalThis.location;
  return createChannelSocket((seq) => treeSocketUrl(location, seq), handlers, options);
}

/**
 * One request over a short-lived socket: send `payload`, resolve with the first frame for which
 * `match(frame)` returns a value. Used by the approvals page to answer an approval of any folder.
 */
export function oneShot(folder, payload, match, options = {}) {
  const { timeoutMs = 15000, timers = globalThis } = options;
  return new Promise((resolve, reject) => {
    let finished = false;
    let handle = null;
    const finish = (error, value) => {
      if (finished) return;
      finished = true;
      timers.clearTimeout(timer);
      handle?.close();
      if (error) reject(error);
      else resolve(value);
    };
    const timer = timers.setTimeout(() => finish(new Error("timeout")), timeoutMs);
    handle = createChatSocket(folder, {
      status: (status) => {
        if (status === "open") handle.send(payload);
        else if (status === "unauthorized") finish(new Error("unauthorized"));
      },
      event: (frame) => {
        const found = match(frame);
        if (found !== undefined) finish(null, found);
      },
    }, { ...options, timers });
    handle.open();
  });
}
