// SPDX-License-Identifier: AGPL-3.0-only
// Widget catalogue renderers (docs/bots-api-draft.md, "Widgets"). A widget is data, never markup:
// everything below is built with `h`/`svg` (text nodes and `textContent`), no innerHTML, and links
// are drawn only for same-origin absolute paths. An unknown kind, or props that do not fit, fall back
// to readable text. Controls disable themselves once the widget is settled, pending or expired.
//
// renderWidget(widget, env) returns an element. `env`:
//   tr(key, params)        translator
//   ui                     component library (button, ...)
//   act(widget, action, values)   sends a widget_action (the model marks it pending)
//   folderHref(space, tab, rest)  hash of a folder tab
//   copy(text)             copy to the clipboard and tell the person
//   now()                  Unix seconds
//   number(n), time(sec)   locale formatting
//   hideActions            the page that hosts the widget draws its own buttons (approvals page)

import { h, svg, uid } from "../../core/dom.js";
import { icon } from "../../icons.js";
import { safePath } from "./events.js";

const isText = (value) => typeof value === "string";
const str = (value, fallback = "") => (isText(value) ? value : typeof value === "number" ? String(value) : fallback);
const list = (value) => (Array.isArray(value) ? value : []);
const clip = (value, max) => (value.length > max ? `${value.slice(0, max - 1)}…` : value);

const KIND_ICON = { choices: "chat", approval: "shield", ticket: "todo", table: "table", bar_chart: "chart", line_chart: "chart", form: "edit", note: "notes", tasks: "todo", code: "code", attachment: "file", image: "image" };
const KIND_TITLE = { choices: "chat.w.choices", approval: "chat.w.approval", ticket: "chat.w.ticket", table: "chat.w.table", bar_chart: "chat.w.chart", line_chart: "chat.w.chart", form: "chat.w.form", note: "chat.w.note", tasks: "chat.w.tasks", code: "chat.w.code", attachment: "chat.w.attachment", image: "chat.w.image" };

/** Shell shared by every kind: header (icon, title, optional status), body, optional footer. */
function shell(widget, env, { title, status, body, footer, extra }) {
  const headerId = uid("wh");
  const header = h("header", null, icon(KIND_ICON[widget.widgetKind] || "info"), h("span", { class: "grow wrap", id: headerId }, title), extra || null, status || null);
  const el = h("section", { class: `widget w-${widget.widgetKind.replace(/[^a-z_]/g, "")}`, "data-widget": widget.id, "aria-labelledby": headerId }, header, h("div", { class: "wb" }, body));
  if (footer) el.append(footer);
  return el;
}

function statusOf(env, kind, label) {
  return h("span", { class: "status" }, h("span", { class: `dot ${kind}`, "aria-hidden": "true" }), label);
}

function expired(widget, env) {
  return Boolean(widget.expires) && widget.expires < env.now();
}

/** Disabled when the widget no longer accepts actions. */
function locked(widget, env) {
  return Boolean(widget.settled) || widget.pending || expired(widget, env);
}

function errorLine(widget) {
  return widget.error ? h("p", { class: "w-error", role: "alert" }, icon("warn"), h("span", null, widget.error)) : null;
}

function resultLine(widget) {
  return widget.result && !["allow", "deny", "choose", "submit"].includes(widget.settled) ? h("p", { class: "w-result" }, widget.result) : null;
}

// ---- choices ------------------------------------------------------------------------------

function choices(widget, env) {
  const p = widget.props;
  const options = list(p.options).filter((o) => o && isText(o.value)).slice(0, 8);
  const prompt = str(p.prompt, env.tr("chat.w.choices"));
  const disabled = locked(widget, env);
  const picked = widget.settled ? widget.values?.value : widget.draft?.value;
  const group = h("div", { class: "choices", role: "radiogroup", "aria-label": prompt });
  const buttons = options.map((option, at) => {
    const on = option.value === picked;
    const button = h("button", { type: "button", class: "choice", role: "radio", "aria-checked": String(on), tabindex: on || (!picked && at === 0) ? "0" : "-1", disabled }, h("span", { class: "radio", "aria-hidden": "true" }), h("span", { class: "wrap" }, str(option.label, option.value)));
    button.addEventListener("click", () => {
      widget.draft = { value: option.value };
      for (const other of buttons) other.setAttribute("aria-checked", String(other === button));
      confirm.disabled = false;
    });
    return button;
  });
  group.addEventListener("keydown", (event) => {
    const at = buttons.indexOf(document.activeElement);
    const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[event.key];
    if (at < 0 || !step) return;
    event.preventDefault();
    const next = buttons[(at + step + buttons.length) % buttons.length];
    for (const button of buttons) button.tabIndex = button === next ? 0 : -1;
    next.focus();
    next.click();
  });
  group.append(...buttons);
  const confirm = env.ui.button({ label: env.tr("chat.w.confirm"), variant: "suggested", disabled: disabled || !picked, onClick: () => widget.draft?.value && env.act(widget, "choose", { value: widget.draft.value }) });
  const footer = h("footer", null, widget.settled ? statusOf(env, "ok", env.tr("chat.w.noted")) : expired(widget, env) ? statusOf(env, "warn", env.tr("chat.w.expired")) : confirm);
  return shell(widget, env, { title: prompt, body: [group, errorLine(widget)], footer });
}

// ---- approval -----------------------------------------------------------------------------

const written = (value) => (isText(value) ? value : JSON.stringify(value) ?? "");

/** One entry of `args.writes`: its operation and everything else it holds. */
function writeRow(write) {
  if (!write || typeof write !== "object" || Array.isArray(write)) return { op: "", text: written(write) };
  const label = write.op !== undefined ? "op" : "kind";
  const { [label]: op, ...rest } = write;
  const [key, ...more] = Object.keys(rest);
  const plain = !more.length && ["text", "title", "summary"].includes(key) && isText(rest[key]);
  return { op: op === undefined ? "" : written(op), text: plain ? rest[key] : JSON.stringify(rest) };
}

/** Rows of what the bot wants to do: each argument, `writes` entry by entry. Nothing is cut or left
 *  out: the person answers for all of it. */
function approvalRows(args) {
  if (!args || typeof args !== "object") return [];
  return Object.entries(args).flatMap(([key, value]) => (key === "writes" && list(value).length ? value.map(writeRow) : [{ op: key, text: written(value) }]));
}

function approval(widget, env) {
  const p = widget.props;
  const rows = approvalRows(p.args);
  const disabled = locked(widget, env);
  const state = widget.settled === "allow" ? ["ok", env.tr("chat.w.approved")] : widget.settled === "deny" ? ["danger", env.tr("chat.w.refused")] : expired(widget, env) ? ["warn", env.tr("chat.w.expired")] : ["warn", env.tr(widget.pending ? "chat.w.sending" : "chat.w.waiting")];
  const body = [h("p", { class: "wrap" }, str(p.summary)), p.tool ? h("p", { class: "caption" }, env.tr("chat.w.tool"), " ", h("span", { class: "mono wrap" }, str(p.tool))) : null];
  if (rows.length) body.push(h("ul", { class: "diff" }, rows.map((row) => h("li", { class: "dl" }, row.op ? h("span", { class: "op" }, row.op) : null, h("span", { class: "dt" }, row.text)))));
  body.push(errorLine(widget));
  let footer;
  if (widget.settled || expired(widget, env) || env.hideActions) footer = null;
  else {
    footer = h("footer", { class: "split" },
      env.ui.button({ label: env.tr("chat.w.refuse"), disabled, onClick: () => env.act(widget, "deny", {}) }),
      env.ui.button({ label: env.tr("chat.w.approve"), variant: "suggested", disabled, onClick: () => env.act(widget, "allow", {}) }));
  }
  return shell(widget, env, { title: env.tr("chat.w.approval"), status: h("span", { class: "grow-end" }, statusOf(env, state[0], state[1])), body, footer });
}

// ---- ticket -------------------------------------------------------------------------------

const TICKET_STATES = ["open", "in_progress", "waiting", "needs_you", "needs_review", "done"];

function ticket(widget, env) {
  const p = widget.props;
  const disabled = widget.pending || expired(widget, env);
  const state = str(p.state, "open");
  const stateLabel = TICKET_STATES.includes(state) ? env.tr(`chat.w.state.${state}`) : state;
  const comments = list(p.comments).slice(-3);
  const body = [
    h("div", { class: "rt wrap" }, str(p.title)),
    h("div", { class: "chips" }, h("span", { class: "chip outline" }, h("span", null, stateLabel)), p.space ? h("span", { class: "chip", "data-tip": str(p.space) }, icon("folder"), h("span", null, str(p.space))) : null, p.claimed ? h("span", { class: "chip", "data-tip": str(p.claimed_by) }, h("span", null, str(p.claimed_by, env.tr("chat.w.claimed")))) : null),
  ];
  if (comments.length) body.push(h("ul", { class: "w-comments" }, comments.map((c) => h("li", null, c.author ? h("b", null, `${str(c.author)} `) : null, h("span", { class: "wrap" }, str(c.text))))));
  body.push(resultLine(widget), errorLine(widget));
  const footer = h("footer", null);
  const open = p.space && p.ticket_id ? h("a", { class: "btn flat", href: env.folderHref(str(p.space), "todo", [str(p.ticket_id)]) }, h("span", null, env.tr("chat.w.opentodo"))) : null;
  if (!p.claimed && state !== "done") footer.append(env.ui.button({ label: env.tr("chat.w.claim"), disabled, onClick: () => env.act(widget, "claim", {}) }));
  const note = h("input", { class: "entry", type: "text", maxlength: "600", "aria-label": env.tr("chat.w.comment"), placeholder: env.tr("chat.w.comment"), disabled });
  const send = env.ui.button({ label: env.tr("chat.w.send"), disabled, onClick: () => note.value.trim() && env.act(widget, "comment", { text: note.value.trim() }) });
  footer.append(h("div", { class: "w-inline" }, note, send));
  if (open) footer.append(open);
  return shell(widget, env, { title: env.tr("chat.w.ticket"), body, footer });
}

// ---- table --------------------------------------------------------------------------------

const NUMERIC = /^[-+]?[\d\s.,]+(%|\s?[a-zA-Z€$]{0,3})?$/;

function table(widget, env) {
  const p = widget.props;
  const columns = list(p.columns).map((c) => str(c));
  const rows = list(p.rows).slice(0, 50).map((r) => list(r).map((cell) => str(cell)));
  const numeric = columns.map((_, at) => rows.length > 0 && rows.every((row) => NUMERIC.test((row[at] ?? "").trim()) && (row[at] ?? "").trim() !== ""));
  const wrap = h("div", { class: "tbl-wrap", tabindex: "0", role: "region", "aria-label": str(p.title, env.tr("chat.w.table")) });
  wrap.append(h("table", { class: "tbl" },
    h("thead", null, h("tr", null, columns.map((c, at) => h("th", { scope: "col", class: numeric[at] ? "r" : "", "data-tip": c }, c)))),
    h("tbody", null, rows.map((row) => h("tr", null, columns.map((_, at) => h("td", { class: numeric[at] ? "r" : "" }, row[at] ?? "")))))));
  return shell(widget, env, { title: str(p.title, env.tr("chat.w.table")), body: wrap });
}

// ---- charts -------------------------------------------------------------------------------

function points(p) {
  return list(p.data).filter((d) => d && typeof d.value === "number" && Number.isFinite(d.value)).slice(0, 30).map((d) => ({ label: str(d.label), value: d.value }));
}

const fmt = (env, value) => env.number(value);

function textAlternative(env, p, data) {
  const unit = str(p.unit);
  return `${str(p.title)}. ${data.slice(0, 12).map((d) => `${d.label}: ${fmt(env, d.value)}${unit ? ` ${unit}` : ""}`).join("; ")}${data.length > 12 ? "…" : ""}`;
}

function barChart(widget, env) {
  const p = widget.props;
  const data = points(p);
  const max = Math.max(0, ...data.map((d) => d.value)) || 1;
  const unit = str(p.unit);
  const rows = data.map((d, at) => {
    const width = Math.max(0, Math.min(100, (d.value / max) * 100));
    const bar = svg("svg", { class: "bar-svg", viewBox: "0 0 100 12", preserveAspectRatio: "none", "aria-hidden": "true", focusable: "false" },
      svg("rect", { x: "0", y: "0", width: "100", height: "12", rx: "1.5", class: "track" }),
      svg("rect", { x: "0", y: "0", width: String(width), height: "12", rx: "1.5", class: `fill s${(at % 4) + 1}` }));
    return h("div", { class: "bar" }, h("span", { class: "bl wrap" }, d.label), bar, h("span", { class: "num bv" }, fmt(env, d.value), unit ? h("span", { class: "unit" }, ` ${unit}`) : null));
  });
  const chart = h("div", { class: "barchart", role: "img", "aria-label": textAlternative(env, p, data) }, rows);
  return shell(widget, env, { title: str(p.title, env.tr("chat.w.chart")), body: data.length ? chart : h("p", { class: "caption" }, env.tr("chat.w.nodata")) });
}

function lineChart(widget, env) {
  const p = widget.props;
  const data = points(p);
  if (!data.length) return shell(widget, env, { title: str(p.title, env.tr("chat.w.chart")), body: h("p", { class: "caption" }, env.tr("chat.w.nodata")) });
  const W = 300;
  const H = 120;
  const min = Math.min(0, ...data.map((d) => d.value));
  const max = Math.max(...data.map((d) => d.value));
  const span = max - min || 1;
  const x = (i) => 8 + (data.length === 1 ? (W - 16) / 2 : (i * (W - 16)) / (data.length - 1));
  const y = (v) => H - 10 - ((v - min) / span) * (H - 24);
  const path = data.map((d, i) => `${i ? "L" : "M"}${x(i).toFixed(1)} ${y(d.value).toFixed(1)}`).join(" ");
  const chart = svg("svg", { class: "line-svg", viewBox: `0 0 ${W} ${H}`, role: "img", "aria-label": textAlternative(env, p, data) },
    svg("line", { x1: "8", y1: String(y(0)), x2: String(W - 8), y2: String(y(0)), class: "axis" }),
    svg("path", { d: path, class: "series s1", fill: "none" }),
    ...data.map((d, i) => svg("circle", { cx: String(x(i)), cy: String(y(d.value)), r: "3", class: "pt s1" }, svg("title", null, `${d.label}: ${fmt(env, d.value)}`))));
  const first = data[0];
  const last = data[data.length - 1];
  const caption = h("div", { class: "caption line-cap" }, h("span", { class: "wrap" }, `${first.label}: ${fmt(env, first.value)}`), h("span", { class: "wrap" }, `${last.label}: ${fmt(env, last.value)}`));
  return shell(widget, env, { title: str(p.title, env.tr("chat.w.chart")), body: [chart, caption] });
}

// ---- form ---------------------------------------------------------------------------------

function fieldList(p) {
  return list(p.fields).filter((f) => f && isText(f.name)).slice(0, 8);
}

function form(widget, env) {
  const p = widget.props;
  const fields = fieldList(p);
  const disabled = locked(widget, env);
  const draft = (widget.draft ||= {});
  const controls = new Map();
  const errors = new Map();
  const box = h("div", { class: "w-form" });
  for (const f of fields) {
    const id = uid("wf");
    const label = str(f.label, f.name);
    let control;
    if (f.type === "select") {
      const options = list(f.options).map((o) => (o && typeof o === "object" ? { value: str(o.value), label: str(o.label, o.value) } : { value: str(o), label: str(o) }));
      control = h("select", { class: "entry", id, disabled }, options.map((o) => h("option", { value: o.value }, o.label)));
      control.value = draft[f.name] ?? str(f.default, options[0]?.value ?? "");
    } else if (f.type === "checkbox") {
      control = h("input", { type: "checkbox", id, disabled, class: "w-check" });
      control.checked = draft[f.name] ?? Boolean(f.default);
    } else {
      control = h("input", { class: "entry", type: "text", id, disabled, maxlength: typeof f.max === "number" ? String(f.max) : "600" });
      control.value = draft[f.name] ?? str(f.default);
    }
    controls.set(f.name, control);
    const message = h("span", { class: "err", id: `${id}-err`, role: "alert" });
    errors.set(f.name, message);
    control.addEventListener("input", () => {
      draft[f.name] = control.type === "checkbox" ? control.checked : control.value;
    });
    control.addEventListener("change", () => {
      draft[f.name] = control.type === "checkbox" ? control.checked : control.value;
    });
    const required = f.required ? h("span", { class: "req", "aria-hidden": "true" }, " *") : null;
    if (f.type === "checkbox") box.append(h("div", { class: "field check" }, control, h("label", { for: id }, label, required), message));
    else box.append(h("div", { class: "field" }, h("label", { for: id }, label, required), control, message));
  }
  const show = (name, text) => {
    const control = controls.get(name);
    const message = errors.get(name);
    if (!control || !message) return;
    message.replaceChildren(...(text ? [icon("warn"), text] : []));
    if (text) {
      control.setAttribute("aria-invalid", "true");
      control.setAttribute("aria-describedby", message.id);
    } else {
      control.removeAttribute("aria-invalid");
      control.removeAttribute("aria-describedby");
    }
  };
  const validate = () => {
    let firstBad = null;
    const values = {};
    for (const f of fields) {
      const control = controls.get(f.name);
      const value = control.type === "checkbox" ? control.checked : control.value.trim();
      values[f.name] = value;
      let problem = "";
      if (f.type === "checkbox") {
        if (f.required && !value) problem = env.tr("chat.w.form.check");
      } else if (f.required && !value) problem = env.tr("chat.w.form.required");
      else if (typeof f.min === "number" && value.length > 0 && value.length < f.min) problem = env.tr("chat.w.form.min", { n: f.min });
      else if (typeof f.max === "number" && value.length > f.max) problem = env.tr("chat.w.form.max", { n: f.max });
      show(f.name, problem);
      if (problem && !firstBad) firstBad = control;
    }
    firstBad?.focus();
    return firstBad ? null : values;
  };
  const submit = env.ui.button({ label: str(p.submit, env.tr("chat.w.send")), variant: "suggested", disabled, onClick: () => {
    const values = validate();
    if (values) env.act(widget, "submit", values);
  } });
  const el = shell(widget, env, { title: str(p.title, env.tr("chat.w.form")), body: [box, errorLine(widget)], footer: h("footer", null, widget.settled ? statusOf(env, "ok", env.tr("chat.w.sent")) : expired(widget, env) ? statusOf(env, "warn", env.tr("chat.w.expired")) : submit) });
  if (widget.field) queueMicrotask(() => show(widget.field, widget.error));
  return el;
}

// ---- note, tasks, code, attachment, image ----------------------------------------------

function note(widget, env) {
  const p = widget.props;
  const href = safePath(p.href);
  const body = [h("div", { class: "rt wrap" }, str(p.title)), p.space ? h("span", { class: "chip", "data-tip": str(p.space) }, icon("folder"), h("span", null, str(p.space))) : null, h("p", { class: "excerpt clamp-3 wrap" }, str(p.excerpt)), resultLine(widget), errorLine(widget)];
  const footer = h("footer", null, href ? h("a", { class: "btn flat", href }, h("span", null, env.tr("chat.w.open"))) : env.ui.button({ label: env.tr("chat.w.open"), variant: "flat", disabled: widget.pending || expired(widget, env), onClick: () => env.act(widget, "open", {}) }));
  return shell(widget, env, { title: env.tr("chat.w.note"), body, footer });
}

function tasks(widget, env) {
  const p = widget.props;
  const items = list(p.items).filter((i) => i && isText(i.label)).slice(0, 20);
  const done = items.filter((i) => i.done === true).length;
  const pct = items.length ? Math.round((done / items.length) * 100) : 0;
  const progress = h("div", { class: "progress", role: "progressbar", "aria-valuemin": "0", "aria-valuemax": String(items.length), "aria-valuenow": String(done), "aria-label": env.tr("chat.w.progress", { done, total: items.length }) }, h("span", { style: { width: `${pct}%` } }));
  const ul = h("ul", { class: "w-tasks" }, items.map((i) => h("li", { class: i.done ? "done" : "" }, icon(i.done ? "checkcircle" : "circle"), h("span", { class: "wrap" }, i.label), h("span", { class: "sr-only" }, env.tr(i.done ? "chat.w.task.done" : "chat.w.task.todo")))));
  return shell(widget, env, { title: str(p.title, env.tr("chat.w.tasks")), extra: h("span", { class: "num caption grow-end" }, env.tr("chat.w.progress", { done, total: items.length })), body: [progress, ul] });
}

function code(widget, env) {
  const p = widget.props;
  const text = str(p.code);
  const diff = str(p.lang) === "diff";
  const pre = h("pre", { class: "code", tabindex: "0", "aria-label": str(p.title, env.tr("chat.w.code")) });
  const lines = text.split("\n").slice(0, 400);
  const target = h("code", null);
  for (const line of lines) {
    const kind = diff ? (line.startsWith("@@") ? "hunk" : line.startsWith("+") ? "add" : line.startsWith("-") ? "del" : "") : "";
    target.append(h("span", { class: `cl${kind ? ` ${kind}` : ""}` }, line || " "), "\n");
  }
  pre.append(target);
  const copy = env.ui.iconButton({ icon: "copy", label: env.tr("chat.w.copy"), onClick: () => env.copy(text) });
  return shell(widget, env, { title: str(p.title, env.tr("chat.w.code")), extra: p.lang ? h("span", { class: "chip outline" }, h("span", null, clip(str(p.lang), 20))) : null, status: h("span", { class: "grow-end" }, copy), body: pre });
}

function attachment(widget, env) {
  const p = widget.props;
  const href = safePath(p.href);
  const body = h("div", { class: "w-file" }, icon("file", "lg"), h("div", { class: "grow" }, h("div", { class: "rt wrap" }, str(p.name)), h("div", { class: "caption wrap" }, [str(p.mime), str(p.size), str(p.space)].filter(Boolean).join(" · "))), href ? h("a", { class: "btn flat", href, download: "" }, h("span", null, env.tr("chat.w.download"))) : null);
  return shell(widget, env, { title: env.tr("chat.w.attachment"), body });
}

/** A screenshot taken by the browser tool: image, address, time, external-content marker. */
function image(widget, env) {
  const p = widget.props;
  const src = safePath(p.src);
  const href = safePath(p.href);
  const address = str(p.address);
  const when = typeof p.at === "number" ? env.time(p.at) : "";
  const picture = src ? h("img", { class: "shot", src, alt: str(p.alt, env.tr("chat.w.shot.alt")), loading: "lazy", decoding: "async" }) : h("p", { class: "caption" }, env.tr("chat.w.shot.none"));
  const meta = h("div", { class: "caption w-addr" }, address ? h("span", { class: "mono wrap" }, address) : null, when ? h("span", { class: "num" }, when) : null);
  const footer = h("footer", null, address ? env.ui.button({ label: env.tr("chat.w.copyaddress"), variant: "flat", icon: "copy", onClick: () => env.copy(address) }) : null, href ? h("a", { class: "btn flat", href }, h("span", null, env.tr("chat.w.open"))) : null);
  const marker = h("span", { class: "chip outline", "data-tip": env.tr("chat.w.external.tip") }, icon("warn"), h("span", null, env.tr("chat.w.external")));
  return shell(widget, env, { title: str(p.title, env.tr("chat.w.image")), extra: marker, body: [picture, meta], footer });
}

// ---- unknown ------------------------------------------------------------------------------

/** Unknown kind or props that did not fit: show what can be read, as text. */
function fallback(widget, env) {
  const p = widget.props || {};
  let text = ["title", "summary", "text", "excerpt", "prompt"].map((k) => p[k]).find(isText);
  if (!text) {
    try {
      text = clip(JSON.stringify(p) ?? "", 400);
    } catch {
      text = "";
    }
  }
  const el = h("section", { class: "widget w-unknown", "data-widget": widget.id, "aria-label": env.tr("chat.w.unknown") }, h("header", null, icon("info"), h("span", { class: "grow wrap" }, env.tr("chat.w.unknown"))), h("div", { class: "wb" }, h("p", { class: "caption" }, env.tr("chat.w.unknown.text", { kind: clip(widget.widgetKind || "?", 40) })), text ? h("p", { class: "wrap" }, text) : null));
  return el;
}

const RENDERERS = { choices, approval, ticket, table, bar_chart: barChart, line_chart: lineChart, form, note, tasks, code, attachment, image };

export const WIDGET_KINDS = Object.keys(RENDERERS);

export function renderWidget(widget, env) {
  const render = RENDERERS[widget.widgetKind];
  if (!render) return fallback(widget, env);
  try {
    return render(widget, env);
  } catch (error) {
    console.warn(`widget ${widget.widgetKind}: props do not fit`, error);
    return fallback(widget, env);
  }
}
