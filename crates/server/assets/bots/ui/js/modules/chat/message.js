// SPDX-License-Identifier: AGPL-3.0-only
// One message of the thread: user bubble, or bot message (text, tool trace, nested agents, widgets,
// errors with a next step, a quiet footer with tokens and cost). Everything is built with `h`:
// text reaches the page through text nodes only. Items are cached by identity and signature, so a
// streamed delta touches one paragraph and never rebuilds a widget the person is typing in.

import { h } from "../../core/dom.js";
import { icon } from "../../icons.js";
import { renderWidget } from "./widgets.js";
import { describeError, noReplyKey, usageSummary } from "./events.js";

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

/** Text of a reply rendered safely from Markdown. Built with text nodes only: no innerHTML, no
 * clickable links, no images. Headings, emphasis with asterisks only, inline code, lists (also
 * after a sentence and nested), quotes, rules, simple tables and fenced code (also while
 * streaming). */
export function renderText(text, { headingOffset = 0 } = {}) {
  const root = h("div", { class: "txt" });
  const lines = String(text ?? "").replace(/\r\n?/g, "\n").split("\n");

  function parseInline(str, out, depth = 0) {
    let i = 0;
    let buffer = "";
    const flush = () => {
      if (buffer) {
        out.push(document.createTextNode(buffer));
        buffer = "";
      }
    };
    while (i < str.length) {
      const ch = str[i];
      if (ch === "\\" && i + 1 < str.length && /[\\`*_[\]()#+\-.!>|~]/.test(str[i + 1])) {
        buffer += str[i + 1];
        i += 2;
        continue;
      }
      if (ch === "`") {
        let run = 1;
        while (str[i + run] === "`") run += 1;
        const marker = "`".repeat(run);
        const end = str.indexOf(marker, i + run);
        if (end >= 0) {
          let content = str.slice(i + run, end).replace(/\n/g, " ");
          if (content.length > 1 && content.startsWith(" ") && content.endsWith(" ") && content.trim()) content = content.slice(1, -1);
          flush();
          out.push(h("code", { class: "inline-code" }, content));
          i = end + run;
          continue;
        }
        buffer += marker;
        i += run;
        continue;
      }
      if (ch === "*" && depth < 4) {
        let run = 1;
        while (str[i + run] === "*") run += 1;
        if (run <= 3) {
          const marker = "*".repeat(run);
          let from = i + run;
          let end = -1;
          while (from < str.length) {
            const found = str.indexOf(marker, from);
            if (found < 0) break;
            if (run === 1 && (str[found - 1] === "*" || str[found + 1] === "*")) {
              let next = found + 1;
              while (str[next] === "*") next += 1;
              from = next;
              continue;
            }
            let runLen = run;
            while (str[found + runLen] === "*") runLen += 1;
            const candidate = found + runLen - run;
            const inner = str.slice(i + run, candidate);
            if (candidate > i + run && inner.trim() && !/^\s|\s$/.test(inner)) {
              end = candidate;
              break;
            }
            from = found + runLen;
          }
          if (end > i + run) {
            const inner = str.slice(i + run, end);
            flush();
            const el = h(run === 2 ? "strong" : run === 1 ? "em" : "strong");
            const children = [];
            parseInline(inner, children, depth + 1);
            if (run === 3) {
              const em = h("em");
              children.forEach((node) => em.append(node));
              el.append(em);
            } else {
              children.forEach((node) => el.append(node));
            }
            out.push(el);
            i = end + run;
            continue;
          }
        }
        buffer += "*".repeat(run);
        i += run;
        continue;
      }
      buffer += ch;
      i += 1;
    }
    flush();
  }

  function appendInline(el, value) {
    const nodes = [];
    parseInline(value, nodes, 0);
    for (const node of nodes) el.append(node);
  }

  function splitRow(line) {
    let value = line.trim();
    if (value.startsWith("|")) value = value.slice(1);
    if (value.endsWith("|")) value = value.slice(0, -1);
    const cells = [];
    let cell = "";
    for (let i = 0; i < value.length; i += 1) {
      if (value[i] === "\\" && value[i + 1] === "|") {
        cell += "|";
        i += 1;
      } else if (value[i] === "|") {
        cells.push(cell.trim());
        cell = "";
      } else cell += value[i];
    }
    cells.push(cell.trim());
    return cells;
  }

  const isSeparator = (line) => {
    if (!line.includes("|")) return false;
    const cells = splitRow(line);
    return cells.length > 0 && cells.every((cell) => /^:?-{3,}:?$/.test(cell));
  };

  function isTableStart(blockLines, at) {
    if (at + 1 >= blockLines.length) return false;
    const head = blockLines[at];
    if (!head.includes("|") || !isSeparator(blockLines[at + 1])) return false;
    return splitRow(head).length === splitRow(blockLines[at + 1]).length;
  }

  function listMatch(line) {
    const match = /^([ \t]*)([-*+]|\d{1,9}[.)])(?:([ \t]+)(.*)|[ \t]*)$/.exec(line);
    if (!match) return null;
    const indent = match[1].replace(/\t/g, "    ").length;
    const spaces = (match[3] || " ").replace(/\t/g, "    ").length;
    const ordered = /\d/.test(match[2]);
    return {
      indent,
      ordered,
      number: ordered ? parseInt(match[2], 10) : null,
      width: match[2].length + Math.max(1, spaces),
      content: match[4] ?? "",
    };
  }

  const indentOf = (line) => (line.match(/^[ \t]*/)?.[0] || "").replace(/\t/g, "    ").length;

  function stripColumns(line, columns) {
    let count = 0;
    let i = 0;
    while (i < line.length && count < columns) {
      if (line[i] === " ") {
        count += 1;
        i += 1;
      } else if (line[i] === "\t") {
        count += 4;
        i += 1;
      } else break;
    }
    return line.slice(i);
  }

  const FENCE_OPEN = /^ {0,3}(`{3,}|~{3,})(.*)$/;
  const FENCE_CLOSE = /^ {0,3}(`{3,}|~{3,})[ \t]*$/;
  const HEADING = /^ {0,3}(#{1,6})(?:[ \t]+(.*?))?[ \t]*$/;
  const RULE = /^ {0,3}((\*[ \t]*){3,}|(-[ \t]*){3,}|(_[ \t]*){3,})$/;
  const QUOTE = /^ {0,3}>/;

  function isBlockStart(blockLines, at) {
    const line = blockLines[at];
    if (!line.trim()) return true;
    if (FENCE_OPEN.test(line) || HEADING.test(line) || RULE.test(line) || QUOTE.test(line)) return true;
    if (listMatch(line)) return true;
    return isTableStart(blockLines, at);
  }

  function parseList(blockLines, start, baseIndent, ordered, list) {
    let i = start;
    while (i < blockLines.length) {
      const item = listMatch(blockLines[i]);
      if (!item || item.indent !== baseIndent || item.ordered !== ordered) break;
      const contentIndent = item.indent + item.width;
      const itemLines = [item.content];
      i += 1;
      while (i < blockLines.length) {
        const line = blockLines[i];
        if (!line.trim()) {
          let next = i + 1;
          while (next < blockLines.length && !blockLines[next].trim()) next += 1;
          if (next >= blockLines.length) {
            i = next;
            break;
          }
          if (indentOf(blockLines[next]) >= contentIndent) {
            itemLines.push("");
            i += 1;
            continue;
          }
          if (indentOf(blockLines[next]) > baseIndent) {
            i += 1;
            continue;
          }
          break;
        }
        const indent = indentOf(line);
        if (indent >= contentIndent) {
          itemLines.push(stripColumns(line, contentIndent));
          i += 1;
          continue;
        }
        const nextItem = listMatch(line);
        if (nextItem && nextItem.indent === baseIndent) break;
        if (indent > baseIndent) {
          itemLines.push(stripColumns(line, Math.min(contentIndent, indent)));
          i += 1;
          continue;
        }
        if (!isBlockStart(blockLines, i)) {
          itemLines.push(line.trim());
          i += 1;
          continue;
        }
        break;
      }
      const li = h("li");
      const parsed = parseBlocks(itemLines);
      if (parsed.length === 1 && parsed[0].tagName === "P") {
        while (parsed[0].firstChild) li.append(parsed[0].firstChild);
      } else {
        for (const node of parsed) li.append(node);
      }
      list.append(li);
      let look = i;
      while (look < blockLines.length && !blockLines[look].trim()) look += 1;
      const next = look < blockLines.length ? listMatch(blockLines[look]) : null;
      if (next && next.indent === baseIndent && next.ordered === ordered) {
        i = look;
        continue;
      }
      break;
    }
    return i;
  }

  function parseBlocks(blockLines) {
    const out = [];
    let i = 0;
    while (i < blockLines.length) {
      const line = blockLines[i];
      if (!line.trim()) {
        i += 1;
        continue;
      }
      const fence = FENCE_OPEN.exec(line);
      if (fence) {
        const marker = fence[1];
        const ch = marker[0];
        const len = marker.length;
        const body = [];
        i += 1;
        let closed = false;
        while (i < blockLines.length) {
          const close = FENCE_CLOSE.exec(blockLines[i]);
          if (close && close[1][0] === ch && close[1].length >= len) {
            closed = true;
            i += 1;
            break;
          }
          body.push(blockLines[i]);
          i += 1;
        }
        let value = body.join("\n");
        if (closed) value = value.replace(/\n+$/, "");
        out.push(h("pre", { class: "code", tabindex: "0" }, h("code", null, value)));
        continue;
      }
      const heading = HEADING.exec(line);
      if (heading) {
        const content = (heading[2] || "").replace(/[ \t]+#+[ \t]*$/, "");
        const el = h(`h${Math.min(6, Math.max(1, heading[1].length + headingOffset))}`);
        appendInline(el, content);
        out.push(el);
        i += 1;
        continue;
      }
      if (RULE.test(line)) {
        out.push(h("hr"));
        i += 1;
        continue;
      }
      if (QUOTE.test(line)) {
        const quoted = [];
        while (i < blockLines.length && QUOTE.test(blockLines[i])) {
          quoted.push(blockLines[i].replace(/^ {0,3}> ?/, ""));
          i += 1;
        }
        const el = h("blockquote");
        for (const node of parseBlocks(quoted)) el.append(node);
        out.push(el);
        continue;
      }
      if (isTableStart(blockLines, i)) {
        const head = splitRow(blockLines[i]);
        const aligns = splitRow(blockLines[i + 1]).map((cell) => (cell.startsWith(":") && cell.endsWith(":") ? "center" : cell.endsWith(":") ? "right" : cell.startsWith(":") ? "left" : null));
        i += 2;
        const wrap = h("div", { class: "tbl-wrap" });
        const table = h("table", { class: "tbl" });
        const thead = h("thead");
        const headRow = h("tr");
        head.forEach((cell, col) => {
          const th = h("th");
          if (aligns[col] === "right") th.className = "r";
          else if (aligns[col] === "center") th.style.textAlign = "center";
          appendInline(th, cell);
          headRow.append(th);
        });
        thead.append(headRow);
        table.append(thead);
        const tbody = h("tbody");
        while (i < blockLines.length && blockLines[i].trim() && blockLines[i].includes("|")) {
          const row = blockLines[i];
          if (FENCE_OPEN.test(row) || HEADING.test(row) || RULE.test(row) || QUOTE.test(row) || !row.includes("|")) break;
          const cells = splitRow(row);
          const tr = h("tr");
          for (let col = 0; col < head.length; col += 1) {
            const td = h("td");
            if (aligns[col] === "right") td.className = "r";
            else if (aligns[col] === "center") td.style.textAlign = "center";
            appendInline(td, cells[col] ?? "");
            tr.append(td);
          }
          tbody.append(tr);
          i += 1;
        }
        table.append(tbody);
        wrap.append(table);
        out.push(wrap);
        continue;
      }
      const item = listMatch(line);
      if (item) {
        const list = h(item.ordered ? "ol" : "ul");
        if (item.ordered && item.number !== 1) list.setAttribute("start", String(item.number));
        i = parseList(blockLines, i, item.indent, item.ordered, list);
        out.push(list);
        continue;
      }
      const para = [line];
      i += 1;
      while (i < blockLines.length && blockLines[i].trim() && !isBlockStart(blockLines, i)) {
        para.push(blockLines[i]);
        i += 1;
      }
      const p = h("p");
      para.forEach((part, at) => {
        if (at) p.append(h("br"));
        appendInline(p, part);
      });
      out.push(p);
    }
    return out;
  }

  for (const node of parseBlocks(lines)) root.append(node);
  return root;
}

function toolTrace(group, env) {
  const names = [...new Set(group.calls.map((c) => c.name))];
  const running = group.calls.some((c) => !c.done);
  const failed = group.calls.some((c) => c.isError);
  const failedCalls = group.calls.filter((c) => c.isError);
  const firstFailed = failedCalls[0];
  const reason = firstFailed ? clip(show(firstFailed.content).replace(/\s+/g, " ").trim() || env.tr("chat.trace.failed"), 120) : "";
  const label = firstFailed
    ? env.tr("chat.trace.failed_call", { n: failedCalls.length, name: firstFailed.name, reason })
    : env.tr(running ? "chat.trace.running" : "chat.trace.done", { n: group.calls.length, names: names.slice(0, 3).join(", ") });
  const summary = h("summary", null, icon("eye"), h("span", { class: "wrap" }, label), failed ? h("span", { class: "status" }, h("span", { class: "dot danger", "aria-hidden": "true" }), env.tr("chat.trace.failed")) : null);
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
    const noReply = noReplyKey(message);
    if (noReply) items.append(h("p", { class: "caption no-reply" }, env.tr(noReply)));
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
