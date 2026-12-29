// SPDX-License-Identifier: AGPL-3.0-only
// Exercises every widget kind through the real chat client against the mock.
// Result: document.body.dataset.result = "pass" | "fail", details in #results.

import { installMock } from "./mock-api.js";
import { FIXTURES, HOSTILE, KIND_ORDER } from "./fixtures.js";

installMock();
const { chatSocket } = await import("../js/api.js");
const { Transcript } = await import("../js/transcript.js");
const { renderWidget, KINDS } = await import("../js/widgets.js");

const stage = document.getElementById("stage");
const results = document.getElementById("results");
let failed = 0;
const check = (name, ok, detail = "") => {
  const li = document.createElement("li");
  li.dataset.ok = String(!!ok);
  li.textContent = `${name}${ok ? "" : ` ${detail}`}`;
  results.append(li);
  if (!ok) failed++;
};
const until = async (fn, ms = 3000) => {
  const end = Date.now() + ms;
  while (Date.now() < end) { const v = fn(); if (v) return v; await new Promise((r) => setTimeout(r, 20)); }
  return null;
};
const q = (sel, root = stage) => root.querySelector(sel);
const widgetOf = (kind) => q(`.widget[data-kind="${kind}"]`);

// ---- live session against the mock ------------------------------------------

const socket = chatSocket("garden");
const received = [];
const transcript = new Transcript(stage, { sendWidgetAction: (widget, action, values) => { socket.send(JSON.stringify({ type: "widget_action", widget, action, values })); return true; }, refreshTickets() {} });
socket.addEventListener("message", (m) => { const ev = JSON.parse(m.data); received.push(ev); transcript.handle(ev); });
await until(() => socket.readyState === 1);
check("socket opens through the mock", socket.readyState === 1);

transcript.addUser("demo");
transcript.begin();
socket.send(JSON.stringify({ type: "message", text: "demo" }));
await until(() => received.some((e) => e.type === "done"));

for (const kind of KIND_ORDER) {
  const el = widgetOf(kind);
  check(`${kind}: rendered from the stream`, !!el && !el.classList.contains("w-fallback"));
  check(`${kind}: has an accessible name`, !!el && !!document.getElementById(el.getAttribute("aria-labelledby"))?.textContent.trim());
}
check("catalogue lists every fixture kind", KIND_ORDER.every((k) => KINDS.includes(k)) && KINDS.length === KIND_ORDER.length);

// ---- static structure ------------------------------------------------------------

const table = widgetOf("table");
check("table: caption, headers and cells", q("caption", table)?.textContent === "Spaces in scope" && table.querySelectorAll("th").length === 3 && table.querySelectorAll("tbody td").length === 9);
check("table: scrolls inside its own region", q(".table-scroll", table)?.getAttribute("role") === "region" && q(".table-scroll", table).tabIndex === 0);
const bars = widgetOf("bar_chart");
check("bar_chart: SVG bars, list semantics", bars.querySelectorAll("li svg rect.bar-fill").length === 3 && !!q("ul[aria-label]", bars));
const line = widgetOf("line_chart");
check("line_chart: svg role=img with values in the label", q("svg.w-line", line)?.getAttribute("role") === "img" && /W2 8/.test(q("svg.w-line", line).getAttribute("aria-label")) && !!q("polyline", line));
const tasks = widgetOf("tasks");
check("tasks: progress 2 of 4", q("progress", tasks)?.value === 2 && q("progress", tasks)?.max === 4);
const code = widgetOf("code");
check("code: diff lines marked", code.querySelectorAll(".line.add").length === 1 && code.querySelectorAll(".line.del").length === 1 && code.querySelectorAll(".line.hunk").length === 1);
check("attachment: card without link when no href", /decision\.md/.test(widgetOf("attachment").textContent) && !q("a", widgetOf("attachment")));

// ---- actions round trip ----------------------------------------------------------

const click = (el) => el.click();
const choices = widgetOf("choices");
const firstChoice = choices.querySelector("button");
const choiceLabel = firstChoice.textContent;
const before = received.length;
click(firstChoice);
await until(() => choices.dataset.state === "done");
check("choices: action settles the widget", choices.dataset.state === "done" && [...choices.querySelectorAll("button")].every((b) => b.disabled));
check("choices: result is shown", q(".w-status", choices).textContent.includes(choiceLabel));
check("choices: server echo precedes the follow-up text", received.slice(before).findIndex((e) => e.type === "widget_action" && e.ok) >= 0);

const approval = widgetOf("approval");
check("approval: arguments listed as text", approval.querySelectorAll(".w-args dt").length === 3 && /garden/.test(approval.querySelector(".w-args").textContent));
click([...approval.querySelectorAll("button")].find((b) => b.textContent === "Allow"));
await until(() => approval.dataset.state === "done");
check("approval: allow settles", approval.dataset.state === "done");
const wid = approval.dataset.widget;
const refusals = received.length;
socket.send(JSON.stringify({ type: "widget_action", widget: wid, action: "deny", values: {} }));
await until(() => received.slice(refusals).some((e) => e.type === "widget_action"));
check("approval: second decision is refused by the server", received.slice(refusals).some((e) => e.type === "widget_action" && e.ok === false));

const ticket = widgetOf("ticket");
click([...ticket.querySelectorAll("button")].find((b) => b.textContent === "Claim"));
await until(() => /Claimed/.test(q(".claimed", ticket).textContent));
check("ticket: claim patches state and badge", q(".badge", ticket).textContent === "In progress" && [...ticket.querySelectorAll("button")].find((b) => b.textContent === "Claim").disabled);
const comment = ticket.querySelector('input[type="text"]');
comment.value = "Looks good";
click([...ticket.querySelectorAll("button")].find((b) => b.textContent === "Add comment"));
await until(() => ticket.querySelectorAll(".w-comments li").length === 2);
check("ticket: comment appended and field cleared", ticket.querySelectorAll(".w-comments li")[1]?.textContent === "Looks good" && comment.value === "");
const select = ticket.querySelector("select");
select.value = "done";
click([...ticket.querySelectorAll("button")].find((b) => b.textContent === "Set state"));
await until(() => q(".badge", ticket).textContent === "Done");
check("ticket: state change", q(".badge", ticket).textContent === "Done");

const form = widgetOf("form");
click(form.querySelector('button[type="submit"]'));
check("form: client validation blocks an empty submit", form.querySelectorAll('[aria-invalid="true"]').length === 2 && form.dataset.state !== "done");
check("form: errors are linked to their fields", [...form.querySelectorAll('[aria-invalid="true"]')].every((i) => document.getElementById(i.getAttribute("aria-describedby"))?.textContent));
const title = form.querySelector('input[name="title"]');
title.value = "bad idea";
form.querySelector('input[name="checked"]').checked = true;
click(form.querySelector('button[type="submit"]'));
await until(() => /not allowed/.test(form.textContent));
check("form: server refusal shows on its field and keeps the form usable", title.getAttribute("aria-invalid") === "true" && !form.querySelector("button[type=submit]").disabled && form.dataset.state !== "done");
title.value = "Real title";
click(form.querySelector('button[type="submit"]'));
await until(() => form.dataset.state === "done");
check("form: valid submit settles", form.dataset.state === "done" && /created/.test(q(".w-status", form).textContent));

const note = widgetOf("note");
click(note.querySelector("button"));
await until(() => /Opened/.test(q(".w-status", note).textContent));
check("note: open action round trip", /Opened/.test(q(".w-status", note).textContent));

// ---- fallbacks and hostile data --------------------------------------------------

const probe = document.createElement("div");
stage.append(probe);
const unknown = renderWidget({ id: "w-x", kind: "hologram", props: { text: "Plain words survive." } }, {});
probe.append(unknown.el);
check("unknown kind: readable text fallback", unknown.el.classList.contains("w-fallback") && /Plain words survive\./.test(unknown.el.textContent) && /Unsupported/.test(unknown.el.textContent));
const broken = renderWidget({ id: "w-y", kind: "table", props: { columns: "nope", rows: 5 } }, {});
probe.append(broken.el);
check("malformed props: no exception, still renders", !!broken.el.isConnected);
const noProps = renderWidget({ id: "w-z", kind: "choices" }, {});
probe.append(noProps.el);
check("missing props: no exception", !!noProps.el.isConnected);

window.__pwned = 0;
for (const [kind, props] of Object.entries(HOSTILE)) probe.append(renderWidget({ id: `w-h-${kind}`, kind, props }, {}).el);
transcript.handle({ type: "delta", text: "<img src=x onerror=window.__pwned=1>" });
await new Promise((r) => setTimeout(r, 100));
check("hostile data: nothing executed", !window.__pwned);
check("hostile data: no injected elements", !probe.querySelector("img, script, iframe, svg[onload]") && !stage.querySelector('article img'));
check("hostile data: no unsafe links", ![...stage.querySelectorAll("a[href]")].some((a) => /^(javascript:|\/\/|data:)/i.test(a.getAttribute("href"))));
check("hostile data: markup is shown as text", /<img src=x/.test(probe.textContent) || /<img src=x/.test(stage.textContent));

const safe = renderWidget({ id: "w-s", kind: "note", props: { title: "T", space: "s", excerpt: "e", href: "/mem/notes/1" } }, {});
check("note: same-origin path becomes a real link", safe.el.querySelector("a")?.getAttribute("href") === "/mem/notes/1");

// ---- history replay keeps settled state -------------------------------------------

const replay = document.createElement("div");
document.body.append(replay);
const t2 = new Transcript(replay, { sendWidgetAction: () => false, refreshTickets() {} });
const history = await fetch(new URL("../api/bots/v1/spaces/garden/messages", import.meta.url)).then((r) => r.json());
for (const m of history.messages) t2.addHistory(m);
const replayedChoices = replay.querySelector('.widget[data-kind="choices"]');
check("history: reload restores widgets", !!replayedChoices && replay.querySelectorAll(".widget").length >= KIND_ORDER.length);
check("history: settled widgets stay settled", replayedChoices?.dataset.state === "done" && replay.querySelector('.widget[data-kind="form"]')?.dataset.state === "done");
replay.remove();

// ---- expiry -----------------------------------------------------------------------

const old = renderWidget({ id: "w-e", kind: "choices", expires: 1, props: FIXTURES.choices }, { send: () => true });
probe.append(old.el);
check("expired widget: controls disabled", old.el.dataset.state === "expired" && [...old.el.querySelectorAll("button")].every((b) => b.disabled));

socket.close();
document.getElementById("summary").textContent = failed ? `${failed} check(s) failed` : `All ${results.children.length} checks passed`;
document.body.dataset.result = failed ? "fail" : "pass";
