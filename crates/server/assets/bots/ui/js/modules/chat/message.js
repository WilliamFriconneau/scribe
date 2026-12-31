// SPDX-License-Identifier: AGPL-3.0-only
// One message of the thread: user bubble, or bot message (text, tool trace, nested agents, widgets,
// errors with a next step, a quiet footer with tokens and cost). Everything is built with `h`:
// text reaches the page through text nodes only. Items are cached by identity and signature, so a
// streamed delta touches one paragraph and never rebuilds a widget the person is typing in.

import { h } from "../../core/dom.js";
import { icon } from "../../icons.js";
import { renderWidget } from "./widgets.js";
import { describeError, usageSummary } from "./events.js";

const CLIP_TOOL = 300;
const clip = (value, max) => (value.length > max ? `${value.slice(0, max - 1)}…` : value);

function show(value) {
  if (value === null || value === undefined) return "";
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value);
  } catch {
    return "";
  }
}

/** Text of a reply: paragraphs, "- " lists and fenced code. No markup, no links. */
export function renderText(text) {
  const root = h("div", { class: "txt" });
  const blocks = text.replace(/\r\n/g, "\n").split(/\n{2,}/);
  let fence = null;
  for (const block of blocks) {
    if (fence !== null) {
      if (block.trimEnd().endsWith("```")) {
        fence.push(block.trimEnd().slice(0, -3));
        root.append(h("pre", { class: "code", tabindex: "0" }, h("code", null, fence.join("\n\n").replace(/\n+$/, ""))));
        fence = null;
      } else fence.push(block);
      continue;
    }
    if (block.startsWith("```")) {
      const body = block.replace(/^```[^\n]*\n?/, "");
      if (body.trimEnd().endsWith("```") && block.length > 3) {
        root.append(h("pre", { class: "code", tabindex: "0" }, h("code", null, body.trimEnd().slice(0, -3).replace(/\n+$/, ""))));
      } else fence = [body];
      continue;
    }
    const lines = block.split("\n");
    if (lines.every((line) => /^\s*[-*] /.test(line))) {
      root.append(h("ul", null, lines.map((line) => h("li", null, line.replace(/^\s*[-*] /, "")))));
    } else {
      const p = h("p", null);
      lines.forEach((line, at) => {
        if (at) p.append(h("br"));
        p.append(line);
      });
      root.append(p);
    }
  }
  // An unclosed fence is a reply still streaming: show what has arrived.
  if (fence !== null) root.append(h("pre", { class: "code", tabindex: "0" }, h("code", null, fence.join("\n\n"))));
  return root;
}

function toolTrace(group, env) {
  const names = [...new Set(group.calls.map((c) => c.name))];
  const running = group.calls.some((c) => !c.done);
  const failed = group.calls.some((c) => c.isError);
  const summary = h("summary", null, icon("eye"), h("span", { class: "wrap" }, env.tr(running ? "chat.trace.running" : "chat.trace.done", { n: group.calls.length, names: names.slice(0, 3).join(", ") })), failed ? h("span", { class: "status" }, h("span", { class: "dot danger", "aria-hidden": "true" }), env.tr("chat.trace.failed")) : null);
  const rows = group.calls.map((call) => h("li", null,
    h("div", { class: "mono tool-name" }, call.name),
    call.input !== null && call.input !== undefined ? h("div", { class: "tool-io" }, h("span", { class: "tool-k" }, env.tr("chat.trace.input")), " ", h("span", { class: "mono wrap" }, clip(show(call.input), CLIP_TOOL))) : null,
    call.done ? h("div", { class: `tool-io${call.isError ? " bad" : ""}` }, h("span", { class: "tool-k" }, env.tr(call.isError ? "chat.trace.error" : "chat.trace.result")), " ", h("span", { class: "mono wrap" }, clip(show(call.content), CLIP_TOOL))) : null));
  return h("details", { class: "trace" }, summary, h("ul", { class: "tool-list" }, rows));
}

function errorBlock(item, env) {
  const info = describeError(item.code);
  const actions = h("div", { class: "err-actions" });
  if (info.to === "connections") actions.append(h("a", { class: "btn", href: "#/connections" }, h("span", null, env.tr("chat.err.go.connections"))));
  else if (info.to === "config") actions.append(h("a", { class: "btn", href: env.folderHref(env.folderId, "config") }, h("span", null, env.tr("chat.err.go.config"))));
  else if (info.to === "retry" && item.retryable) actions.append(env.ui.button({ label: env.tr("chat.retry"), icon: "refresh", onClick: () => env.retry(item) }));
  const detail = item.message ? h("details", { class: "err-detail" }, h("summary", null, env.tr("chat.err.detail")), h("p", { class: "mono wrap" }, clip(item.message, 400))) : null;
  return h("div", { class: "msg-error", role: "alert" }, icon("warn"), h("div", { class: "grow" }, h("p", { class: "rt" }, env.tr(info.key)), h("p", { class: "caption" }, env.tr(info.next)), actions.children.length ? actions : null, detail));
}

function agentCard(agent, env, cache, depth) {
  const status = agent.done ? h("span", { class: "status" }, h("span", { class: "dot ok", "aria-hidden": "true" }), env.tr("chat.agent.done")) : h("span", { class: "status" }, h("span", { class: "dot busy", "aria-hidden": "true" }), env.tr("chat.agent.working"));
  const summary = h("summary", null, icon("bot"), h("span", { class: "wrap grow" }, agent.label || agent.space || env.tr("chat.agent.unnamed")), agent.provider ? h("span", { class: "chip outline" }, h("span", null, agent.provider)) : null, status);
  const body = h("div", { class: "agent-body" });
  renderItems(body, agent.items, env, cache, depth + 1);
  const el = h("details", { class: "agent", "data-depth": String(depth) }, summary, body);
  if (!agent.done) el.open = true;
  return el;
}

function signature(item) {
  switch (item.kind) {
    case "text":
      return item.text.length;
    case "tools":
      return `${item.calls.length}:${item.calls.map((c) => (c.done ? (c.isError ? 2 : 1) : 0)).join("")}`;
    case "widget":
      return `${item.rev}:${item.pending}:${item.settled}`;
    case "agent":
      return `${item.done}:${item.items.map(signature).join("|")}`;
    default:
      return 1;
  }
}

/** The default reply of the demo provider is English product copy: it is shown as a marked demo notice. */
const DEMO_REPLY = /^\s*This is the demo bot\./;
const isDemoReply = (text) => DEMO_REPLY.test(text);

function demoNote(env) {
  return h("div", { class: "demo-note" }, h("span", { class: "chip outline" }, h("span", null, env.tr("chat.demo.chip"))), h("p", null, env.tr("chat.demo.note"), " ", h("a", { href: env.folderHref(env.folderId, "config") }, env.tr("chat.demo.link"))));
}

function buildItem(item, env, cache, depth) {
  switch (item.kind) {
    case "text":
      return isDemoReply(item.text) ? demoNote(env) : renderText(item.text);
    case "tools":
      return toolTrace(item, env);
    case "widget":
      return renderWidget(item, env.widgetEnv);
    case "agent":
      return agentCard(item, env, cache, depth);
    case "error":
      return errorBlock(item, env);
    default:
      return null;
  }
}

function renderItems(parent, items, env, cache, depth = 0) {
  const nodes = [];
  for (const item of items) {
    const sig = signature(item);
    let entry = cache.get(item);
    if (!entry || entry.sig !== sig) {
      // An open nested agent keeps its open state across a rebuild.
      const wasOpen = entry?.el instanceof HTMLDetailsElement ? entry.el.open : null;
      const el = buildItem(item, env, cache, depth);
      if (wasOpen !== null && el instanceof HTMLDetailsElement && item.kind === "agent" && item.done) el.open = wasOpen;
      entry = { sig, el };
      cache.set(item, entry);
    }
    if (entry.el) nodes.push(entry.el);
  }
  // Re-attach in order without touching nodes that are already in place.
  nodes.forEach((node, at) => {
    if (parent.children[at] !== node) parent.insertBefore(node, parent.children[at] || null);
  });
  while (parent.children.length > nodes.length) parent.lastElementChild.remove();
}

function usageLine(message, env) {
  const usage = usageSummary(message.usage);
  const parts = [];
  if (usage) {
    parts.push(env.tr("chat.usage.tokens", { input: env.number(usage.input), output: env.number(usage.output) }));
    if (usage.cost > 0) parts.push(env.tr("chat.usage.cost", { cost: env.cost(usage.cost) }));
  }
  if (message.stop === "cancelled") parts.push(env.tr("chat.stopped"));
  return parts.length ? h("div", { class: "usage caption", "aria-label": env.tr("chat.usage.label") }, parts.join(" · ")) : null;
}

/** View of one message: `{ el, update() }`. `update` brings the DOM in line with the model. */
export function createMessageView(message, env) {
  const cache = new WeakMap();
  const wrap = h("div", { class: "msg-wrap", "data-key": message.key });
  const body = h("div", { class: "mb" });
  const who = h("span", { class: "who" });
  const items = h("div", { class: "items" });
  const foot = h("div", { class: "foot" });
  let typing = null;
  const menu = env.ui.iconButton({ icon: "more", label: env.tr("chat.msg.actions"), ariaHasPopup: "menu", onClick: (event) => env.messageMenu(message, event.currentTarget, wrap) });
  menu.classList.add("msg-act");
  // The selected passage is read before the press moves focus and clears the selection.
  menu.addEventListener("pointerdown", () => env.rememberSelection(wrap));

  function update() {
    if (message.role === "user") {
      const text = message.items.map((i) => (i.kind === "text" ? i.text : "")).join("");
      const attachments = Array.isArray(message.attachments) ? message.attachments : [];
      const nodes = [];
      if (text) nodes.push(h("div", { class: "txt" }, text));
      if (attachments.length) {
        nodes.push(h("div", { class: "attachments", role: "group", "aria-label": env.tr("chat.attach.label") }, attachments.map((attachment) => {
          const card = h("button", {
            type: "button",
            class: "attach-card",
            "data-attachment": attachment.id,
            "aria-label": env.tr("chat.attach.download", { name: attachment.name }),
            title: attachment.name,
            onclick: () => env.openAttachment?.(attachment),
          }, icon("clip"), h("span", { class: "attach-info" }, h("span", { class: "attach-name" }, attachment.name), h("span", { class: "caption attach-meta" }, `${env.formatSize(attachment.size)} · ${attachment.mime}`)));
          return card;
        })));
      }
      body.replaceChildren(...nodes);
      if (message.sending) body.append(h("span", { class: "caption" }, env.tr("chat.sending")));
      return;
    }
    who.replaceChildren(env.tr("chat.bot", { name: env.folderLabel }), ...(message.at ? [h("time", { class: "when", datetime: new Date(message.at * 1000).toISOString() }, ` · ${env.time(message.at)}`)] : []));
    renderItems(items, message.items, env, cache);
    const last = message.items[message.items.length - 1];
    const wantTyping = message.running && (!last || last.kind !== "text");
    if (wantTyping && !typing) typing = h("div", { class: "typing", role: "status", "aria-label": env.tr("chat.typing") }, h("i"), h("i"), h("i"));
    if (!wantTyping && typing) {
      typing.remove();
      typing = null;
    }
    if (typing) items.after(typing);
    foot.replaceChildren(...[usageLine(message, env)].filter(Boolean));
  }

  if (message.role === "user") {
    wrap.append(h("div", { class: "m me" }, body, menu));
  } else {
    body.append(who, items, foot);
    wrap.append(h("div", { class: "m" }, h("span", { class: "av", "aria-hidden": "true" }, icon("sparkle")), body, menu));
  }
  update();
  return { el: wrap, update, message };
}
