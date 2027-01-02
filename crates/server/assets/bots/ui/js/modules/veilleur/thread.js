// SPDX-License-Identifier: AGPL-3.0-only
// A minimal conversation with the bot of one folder: the stored messages, then the live turn over
// the chat socket (`scribe.v1`). Text only; widgets and tools show as one quiet line. This stands
// in until the chat module is exposed as a reusable component (see docs/ui/modules.md).

import { TOKEN_KEY } from "../../core/api.js";

const MAX_CHARS = 4000;

export function createThread({ ctx, L, space }) {
  const { ui } = ctx;
  const { h } = ui;
  const log = h("div", { class: "vl-log", role: "log", "aria-label": L("veilleur.chat.log"), tabindex: "0" });
  const state = h("p", { class: "caption vl-conn", role: "status" });
  const field = ui.textarea({ rows: "1", maxlength: String(MAX_CHARS), placeholder: L("veilleur.chat.placeholder"), "aria-label": L("veilleur.chat.label") });
  const send = ui.iconButton({ icon: "send", label: L("veilleur.chat.send"), variant: "suggested", circular: true, onClick: () => submit() });
  const stop = ui.button({ label: L("veilleur.chat.stop"), variant: "flat", size: "sm", onClick: () => socket?.readyState === 1 && socket.send(JSON.stringify({ type: "cancel" })) });
  stop.hidden = true;
  ui.keepFocusOnPress(send);
  const composer = h("div", { class: "vl-composer" }, field, send);
  const el = h("div", { class: "vl-thread" }, log, state, h("div", { class: "vl-compose-wrap" }, stop, composer));

  let socket = null;
  let lastSeq = 0;
  let current = null;
  let running = false;
  let closed = false;
  let retry = 1000;
  let timer = 0;

  const nearBottom = () => log.scrollHeight - log.scrollTop - log.clientHeight < 80;
  const toBottom = () => {
    log.scrollTop = log.scrollHeight;
  };
  const bubble = (role, text) => {
    const stick = nearBottom();
    const node = h("div", { class: `vl-msg ${role}` }, h("p", { class: "wrap" }, text));
    log.append(node);
    if (stick) toBottom();
    return node;
  };
  const note = (text, kind = "") => {
    const stick = nearBottom();
    log.append(h("p", { class: `caption vl-note ${kind}`, role: kind === "err" ? "alert" : undefined }, text));
    if (stick) toBottom();
  };
  function setRunning(value) {
    running = value;
    send.disabled = value;
    stop.hidden = !value;
    if (!value) current = null;
  }

  async function loadHistory() {
    log.replaceChildren();
    try {
      const page = await ctx.api.messages(space, undefined, { signal: ctx.signal });
      for (const message of page.messages || []) {
        if (message.role === "user" || message.role === "assistant") bubble(message.role === "user" ? "me" : "bot", message.text || "");
      }
      if (!(page.messages || []).length) log.append(h("p", { class: "caption vl-empty" }, L("veilleur.chat.empty")));
      toBottom();
    } catch (error) {
      if (error?.name !== "AbortError") note(L("veilleur.chat.load.error"), "err");
    }
  }

  function onFrame(frame) {
    if (typeof frame.seq === "number") lastSeq = Math.max(lastSeq, frame.seq);
    switch (frame.type) {
      case "delta": {
        if (!current) {
          setRunning(true);
          current = bubble("bot", "");
          current.dataset.text = "";
        }
        current.dataset.text += frame.text || "";
        current.firstChild.textContent = current.dataset.text;
        if (nearBottom()) toBottom();
        break;
      }
      case "tool_call":
        note(L("veilleur.chat.tool", { name: String(frame.name || "") }));
        break;
      case "widget":
        note(L("veilleur.chat.widget", { kind: String(frame.kind || "") }));
        break;
      case "error":
        note((ctx.i18n.lang === "en" && frame.message) || L(frame.code === "unavailable" ? "err.busy" : "veilleur.chat.error"), "err");
        break;
      case "done":
        setRunning(false);
        break;
      case "resync":
        loadHistory();
        break;
      default:
    }
  }

  function connect() {
    if (closed) return;
    const url = new URL(`spaces/${encodeURIComponent(space)}/chat${lastSeq ? `?after=${lastSeq}` : ""}`, new URL("/api/bots/v1/", location.href));
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    let bearer = null;
    try {
      bearer = sessionStorage.getItem(TOKEN_KEY);
    } catch {
      bearer = null;
    }
    const protocols = bearer ? ["scribe.v1", `bearer.${bearer}`] : ["scribe.v1"];
    socket = new WebSocket(url, protocols);
    socket.addEventListener("open", () => {
      retry = 1000;
      state.textContent = "";
      send.disabled = running;
    });
    socket.addEventListener("message", (event) => {
      try {
        onFrame(JSON.parse(event.data));
      } catch {
        /* a frame that is not JSON is ignored */
      }
    });
    socket.addEventListener("close", () => {
      if (closed) return;
      state.textContent = L("veilleur.chat.reconnecting");
      send.disabled = true;
      timer = setTimeout(connect, retry);
      retry = Math.min(retry * 2, 15000);
    });
  }

  function submit() {
    const text = field.value.trim();
    if (!text || running || socket?.readyState !== 1) return;
    bubble("me", text);
    log.querySelector(".vl-empty")?.remove();
    field.value = "";
    field.style.height = "";
    setRunning(true);
    socket.send(JSON.stringify({ type: "message", text }));
    toBottom();
  }
  field.addEventListener("keydown", (event) => {
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      submit();
    }
  });
  field.addEventListener("input", () => {
    field.style.height = "auto";
    field.style.height = `${Math.min(field.scrollHeight, 160)}px`;
  });
  send.disabled = true;

  loadHistory().then(connect);
  return {
    el,
    destroy() {
      closed = true;
      clearTimeout(timer);
      socket?.close();
    },
  };
}
