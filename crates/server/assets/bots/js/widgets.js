// SPDX-License-Identifier: AGPL-3.0-only
// Widget catalogue (#241): declarative JSON in, DOM out.
//
// Rules: every piece of message data goes through textContent / attributes
// (see dom.js); no HTML is parsed; the only links are same-origin paths
// (safeHref); an unknown kind or a malformed payload falls back to readable text.

import { h, svg, text, list, uid, safeHref, sr } from "./dom.js";
import { t as tr } from "./i18n.js";

export const STATE_LABELS = {
  open: tr("w.state.open"), in_progress: tr("w.state.in_progress"), waiting: tr("w.state.waiting"), needs_you: tr("w.state.needs_you"), needs_review: tr("w.state.needs_review"), done: tr("w.state.done"),
};
export const TICKET_STATES = Object.keys(STATE_LABELS);
/** States a widget can set on its own: the other two need a question or a ticket to wait on (Tickets panel). */
export const WIDGET_STATES = ["open", "in_progress", "needs_review", "done"];
export const stateLabel = (s) => STATE_LABELS[s] || text(s, 40);

/** Actions after which a widget is settled (the server also enforces this). */
const FINAL = new Set(["choices:choose", "approval:allow", "approval:deny", "form:submit"]);

export const KINDS = [
  "choices", "approval", "ticket", "table", "bar_chart", "line_chart",
  "form", "note", "tasks", "code", "attachment",
];

/**
 * renderWidget(event, ctx) -> { el, apply(actionEvent) }
 * ctx.send(action, values) -> boolean (false: not sent, e.g. offline)
 * ctx.refreshTickets() optional.
 */
export function renderWidget(event, ctx = {}) {
  const id = text(event.id, 200);
  const kind = text(event.kind, 40);
  const props = event.props && typeof event.props === "object" && !Array.isArray(event.props) ? event.props : {};
  const draw = RENDERERS[kind];
  if (!draw) return fallback(id, kind, props, tr("w.unsupported", { kind }));

  const titleId = uid("wt");
  const root = h("section", { class: `widget wk-${kind}`, role: "group", "aria-labelledby": titleId, "data-widget": id, "data-kind": kind });
  const status = h("p", { class: "w-status", role: "status" });
  const body = h("div", { class: "w-body" });
  const heading = h("h3", { class: "w-title", id: titleId, text: headingFor(kind, props) });
  root.append(heading, body, status);

  const controls = new Set();
  let settled = false;
  let pending = false;
  let patchHandler = () => {};
  const expired = typeof event.expires === "number" && event.expires * 1000 < Date.now();

  const w = {
    id, root, body, props,
    control(el) { controls.add(el); if (expired || settled) el.disabled = true; return el; },
    say(message, tone = "info") { status.textContent = message || ""; status.dataset.tone = tone; },
    onPatch(fn) { patchHandler = fn; },
    act(action, values = {}) {
      if (settled || pending || expired) return false;
      // Mark as pending first: a reply may arrive before send() returns.
      pending = true;
      root.setAttribute("aria-busy", "true");
      for (const c of controls) c.disabled = true;
      w.say(tr("w.sending"));
      const sent = ctx.send ? ctx.send(action, values) : false;
      if (!sent) {
        unlock();
        w.say(tr("w.notsent"), "error");
        return false;
      }
      return true;
    },
  };

  function unlock() {
    pending = false;
    root.removeAttribute("aria-busy");
    if (!settled && !expired) for (const c of controls) c.disabled = false;
  }

  try {
    draw(props, w);
  } catch {
    return fallback(id, kind, props, tr("w.failed", { kind }));
  }
  if (expired) { root.dataset.state = "expired"; w.say(tr("w.expired")); }

  return {
    el: root,
    /** The connection dropped while waiting for a reply: let the user retry. */
    reset() {
      if (pending && !settled) { unlock(); w.say(tr("w.dropped"), "error"); }
    },
    apply(ev) {
      if (ev.ok) {
        const final = ev.final ?? FINAL.has(`${kind}:${ev.action}`);
        if (final) {
          settled = true;
          root.dataset.state = "done";
          root.removeAttribute("aria-busy");
          for (const c of controls) c.disabled = true;
        } else unlock();
        if (ev.patch && typeof ev.patch === "object") patchHandler(ev.patch);
        w.say(text(ev.result, 400) || tr("w.done"), "ok");
        if (kind === "ticket" && ctx.refreshTickets) ctx.refreshTickets();
      } else {
        unlock();
        w.say(text(ev.error, 400) || tr("w.refused"), "error");
        if (ev.field && w.fieldError) w.fieldError(ev.field, text(ev.error, 400));
      }
    },
  };
}

function headingFor(kind, props) {
  const t = (k) => text(props[k], 160);
  switch (kind) {
    case "choices": return t("prompt") || tr("w.choose");
    case "approval": return tr("w.approval");
    case "ticket": return t("title") || tr("w.ticket");
    case "note": return t("title") || tr("w.note");
    case "attachment": return t("name") || tr("w.attachment");
    default: return t("title") || kind;
  }
}

function fallback(id, kind, props, label) {
  const shown = text(props.text ?? props.summary ?? props.title ?? props.prompt ?? props, 2000);
  const el = h("section", { class: "widget w-fallback", role: "group", "aria-label": label, "data-widget": id, "data-kind": kind },
    h("p", { class: "w-note", text: label }),
    h("pre", { class: "w-pre", text: shown }));
  return { el, apply() {} };
}

// ---- helpers ---------------------------------------------------------------

const button = (w, label, onclick, cls = "") =>
  w.control(h("button", { type: "button", class: `btn ${cls}`.trim(), onclick }, label));

function optionParts(option) {
  if (option && typeof option === "object") return [text(option.label ?? option.value, 80), text(option.value ?? option.label, 200)];
  return [text(option, 80), text(option, 200)];
}

// ---- renderers --------------------------------------------------------------

const RENDERERS = {
  choices(props, w) {
    const group = h("div", { class: "w-actions", role: "group", "aria-labelledby": w.root.getAttribute("aria-labelledby") });
    for (const option of list(props.options).slice(0, 12)) {
      const [label, value] = optionParts(option);
      group.append(button(w, label, () => w.act("choose", { value })));
    }
    w.body.append(group);
  },

  approval(props, w) {
    w.body.append(
      h("p", {}, h("code", { class: "w-tool", text: text(props.tool, 80) })),
      h("p", { text: text(props.summary, 400) }),
    );
    const args = props.args && typeof props.args === "object" ? Object.entries(props.args) : [];
    if (args.length) {
      w.body.append(h("dl", { class: "w-args" }, args.slice(0, 20).flatMap(([k, v]) => [
        h("dt", { text: text(k, 60) }), h("dd", {}, h("code", { text: text(v, 300) })),
      ])));
    }
    w.body.append(h("div", { class: "w-actions" },
      button(w, tr("w.allow"), () => w.act("allow"), "btn-primary"),
      button(w, tr("w.deny"), () => w.act("deny"), "btn-danger")));
  },

  ticket(props, w) {
    let state = text(props.state, 20) || "open";
    let claimed = props.claimed === true;
    let claimedBy = text(props.claimed_by, 60);
    // The version the widget last showed: the server refuses a change made from an older one.
    let version = Number.isInteger(props.version) ? props.version : undefined;
    const withVersion = (values = {}) => (version === undefined ? values : { ...values, version });
    const badge = h("span", { class: "badge", "data-state": state, text: stateLabel(state) });
    const claimLabel = () => (claimed ? (claimedBy ? tr("w.claimed.by", { name: claimedBy }) : tr("w.claimed")) : tr("w.unclaimed"));
    const meta = h("p", { class: "w-meta" }, `#${text(props.ticket_id, 40).slice(0, 8)} `, badge, " ", h("span", { class: "claimed", text: claimLabel() }));
    const log = h("ul", { class: "w-comments", "aria-label": tr("w.comments") });
    const addComment = (c) => log.append(h("li", { text: typeof c === "string" ? text(c, 600) : text(c && c.text, 600) }));
    list(props.comments).slice(-20).forEach(addComment);

    const claim = button(w, tr("w.claim"), () => w.act("claim", withVersion()));
    if (claimed) claim.disabled = true;
    const selId = uid("ts");
    const choices = WIDGET_STATES.includes(state) ? WIDGET_STATES : [state, ...WIDGET_STATES];
    const select = w.control(h("select", { id: selId, class: "input" },
      choices.map((s) => h("option", { value: s, selected: s === state || undefined, text: stateLabel(s) }))));
    const change = button(w, tr("w.setstate"), () => w.act("state", withVersion({ state: select.value })));
    const cId = uid("tc");
    const input = w.control(h("input", { id: cId, class: "input", type: "text", maxlength: 600, autocomplete: "off" }));
    const post = button(w, tr("w.addcomment"), () => {
      const value = input.value.trim();
      if (value) w.act("comment", withVersion({ text: value }));
    });

    w.body.append(meta, log,
      h("div", { class: "w-actions" }, claim,
        h("label", { class: "sr-only", for: selId, text: tr("w.newstate") }), select, change),
      h("div", { class: "w-row" },
        h("label", { class: "sr-only", for: cId, text: tr("w.comment") }), input, post));

    // The server answers with the ticket as it is now: the widget shows that, not what it guessed.
    w.onPatch((patch) => {
      if (typeof patch.state === "string") {
        state = patch.state; badge.dataset.state = state; badge.textContent = stateLabel(state);
        if (![...select.options].some((o) => o.value === state)) select.prepend(h("option", { value: state, text: stateLabel(state) }));
        select.value = state;
      }
      if (typeof patch.claimed === "boolean") { claimed = patch.claimed; claim.disabled = claimed; }
      if (patch.claimed_by !== undefined) claimedBy = text(patch.claimed_by, 60);
      meta.querySelector(".claimed").textContent = claimLabel();
      if (Number.isInteger(patch.version)) version = patch.version;
      if (Array.isArray(patch.comments)) { log.replaceChildren(); patch.comments.slice(-20).forEach(addComment); input.value = ""; }
      else if (patch.comment !== undefined) { addComment(patch.comment); input.value = ""; }
    });
  },

  table(props, w) {
    const columns = list(props.columns).slice(0, 12);
    const rows = list(props.rows).slice(0, 100);
    const table = h("table", { class: "w-table" },
      h("caption", { class: "sr-only", text: text(props.title, 160) }),
      h("thead", {}, h("tr", {}, columns.map((c) => h("th", { scope: "col", text: text(c, 80) })))),
      h("tbody", {}, rows.map((row) => h("tr", {}, columns.map((_, i) => h("td", { text: text(list(row)[i], 200) }))))));
    w.body.append(h("div", { class: "table-scroll", role: "region", tabindex: 0, "aria-label": `${text(props.title, 160)} (${tr("w.table")})` }, table));
    if (!rows.length) w.say(tr("w.norows"));
  },

  bar_chart(props, w) {
    const data = chartData(props);
    const max = Math.max(0, ...data.map((d) => d.value));
    const unit = text(props.unit, 20);
    w.body.append(h("ul", { class: "w-bars", "aria-label": text(props.title, 160) }, data.map((d) => {
      const pct = max > 0 ? Math.max(0, (d.value / max) * 100) : 0;
      return h("li", {},
        h("span", { class: "bar-label", text: d.label }),
        h("span", { class: "bar-value", text: `${d.value}${unit ? " " + unit : ""}` }),
        svg("svg", { class: "bar", width: "100%", height: 12, "aria-hidden": "true", focusable: "false" },
          svg("rect", { x: 0, y: 0, width: "100%", height: 12, rx: 3, class: "bar-track" }),
          svg("rect", { x: 0, y: 0, width: `${pct}%`, height: 12, rx: 3, class: "bar-fill" })));
    })));
  },

  line_chart(props, w) {
    const data = chartData(props);
    const W = 320, H = 140, pad = 12;
    const max = Math.max(1e-9, ...data.map((d) => d.value));
    const min = Math.min(0, ...data.map((d) => d.value));
    const x = (i) => pad + (data.length > 1 ? (i * (W - 2 * pad)) / (data.length - 1) : (W - 2 * pad) / 2);
    const y = (v) => H - pad - ((v - min) / (max - min || 1)) * (H - 2 * pad);
    const points = data.map((d, i) => `${x(i).toFixed(1)},${y(d.value).toFixed(1)}`).join(" ");
    const summary = `${text(props.title, 160)}: ${data.map((d) => `${d.label} ${d.value}`).join(", ")}`;
    w.body.append(
      svg("svg", { class: "w-line", viewBox: `0 0 ${W} ${H}`, role: "img", "aria-label": summary, preserveAspectRatio: "xMidYMid meet" },
        svg("line", { x1: pad, y1: y(0), x2: W - pad, y2: y(0), class: "axis" }),
        svg("polyline", { points, class: "line", fill: "none" }),
        data.map((d, i) => svg("circle", { cx: x(i), cy: y(d.value), r: 3.5, class: "dot" }))),
      h("details", { class: "w-data" }, h("summary", { text: tr("w.values") }),
        h("ul", {}, data.map((d) => h("li", { text: `${d.label}: ${d.value}${props.unit ? " " + text(props.unit, 20) : ""}` })))));
  },

  form(props, w) {
    const fields = list(props.fields).slice(0, 12);
    const errors = new Map();
    const inputs = new Map();
    const form = h("form", { class: "w-form", novalidate: true });
    for (const f of fields) {
      const name = text(f.name, 40);
      const id = uid("wf");
      const errId = `${id}-err`;
      const label = text(f.label, 160) + (f.required ? ` (${tr("w.required")})` : "");
      const err = h("span", { class: "field-error", id: errId });
      errors.set(name, err);
      let input;
      if (f.type === "select") {
        input = h("select", { id, class: "input", name }, list(f.options).slice(0, 20).map((o) => {
          const [l, v] = optionParts(o);
          return h("option", { value: v, selected: v === f.default || undefined, text: l });
        }));
      } else if (f.type === "checkbox") {
        input = h("input", { id, type: "checkbox", name, checked: f.default === true || undefined });
      } else {
        input = h("input", { id, class: "input", type: "text", name, autocomplete: "off", value: f.default !== undefined ? text(f.default, 400) : undefined, maxlength: f.max ? Math.min(Number(f.max) || 400, 4000) : 400 });
      }
      input.setAttribute("aria-describedby", errId);
      w.control(input);
      inputs.set(name, { input, f });
      form.append(f.type === "checkbox"
        ? h("div", { class: "field field-check" }, input, h("label", { for: id, text: label }), err)
        : h("div", { class: "field" }, h("label", { for: id, text: label }), input, err));
    }
    const mark = (name, message) => {
      const { input } = inputs.get(name) || {};
      if (!input) return;
      errors.get(name).textContent = message || "";
      if (message) input.setAttribute("aria-invalid", "true"); else input.removeAttribute("aria-invalid");
    };
    w.fieldError = (name, message) => { mark(name, message); inputs.get(name)?.input.focus(); };
    form.append(h("div", { class: "w-actions" }, w.control(h("button", { type: "submit", class: "btn btn-primary", text: text(props.submit, 40) || tr("w.submit") }))));
    form.addEventListener("submit", (e) => {
      e.preventDefault();
      const values = {};
      let first = null;
      for (const [name, { input, f }] of inputs) {
        let message = "";
        let value;
        if (f.type === "checkbox") {
          value = input.checked;
          if (f.required && !value) message = tr("w.err.check");
        } else {
          value = input.value.trim();
          const n = [...value].length;
          if (f.required && !n) message = tr("w.err.required");
          else if (f.min && n && n < f.min) message = tr("w.err.min", { n: f.min });
          else if (f.max && n > f.max) message = tr("w.err.max", { n: f.max });
        }
        mark(name, message);
        if (message && !first) first = input;
        values[name] = value;
      }
      if (first) { first.focus(); w.say(tr("w.err.fix"), "error"); return; }
      w.act("submit", values);
    });
    w.body.append(form);
  },

  note(props, w) {
    w.body.append(
      h("p", { class: "w-meta", text: text(props.space, 80) }),
      h("p", { class: "w-excerpt", text: text(props.excerpt, 800) }));
    const href = safeHref(props.href);
    w.body.append(h("div", { class: "w-actions" }, href
      ? h("a", { class: "btn", href }, tr("w.opennote"))
      : button(w, tr("w.opennote"), () => w.act("open"))));
  },

  tasks(props, w) {
    const items = list(props.items).slice(0, 50);
    const done = items.filter((i) => i && i.done === true).length;
    const pid = uid("wp");
    w.body.append(
      h("p", { class: "w-meta" }, h("label", { for: pid, text: tr("w.tasks.done", { done, total: items.length }) })),
      h("progress", { id: pid, max: Math.max(items.length, 1), value: done }),
      h("ul", { class: "w-tasks" }, items.map((i) => h("li", { "data-done": i && i.done === true ? "true" : "false" },
        h("span", { "aria-hidden": "true", class: "tick", text: i && i.done === true ? "✓" : "○" }),
        sr(i && i.done === true ? tr("w.task.done") : tr("w.task.todo")), text(i && i.label, 200)))));
  },

  code(props, w) {
    const lang = text(props.lang, 20);
    const lines = text(props.code, 20000).split("\n").map((line) => {
      let cls = "";
      if (lang === "diff") cls = line.startsWith("+") ? "add" : line.startsWith("-") ? "del" : line.startsWith("@@") ? "hunk" : "";
      return h("span", { class: `line ${cls}`.trim(), text: line + "\n" });
    });
    w.body.append(
      lang ? h("p", { class: "w-meta", text: lang }) : null,
      h("pre", { class: "w-code", tabindex: 0, "aria-label": `${text(props.title, 160)} (${tr("w.code")})` }, h("code", {}, lines)));
  },

  attachment(props, w) {
    const href = safeHref(props.href);
    const name = text(props.name, 160);
    w.body.append(
      h("p", { class: "w-meta" }, `${text(props.mime, 80)} · ${text(props.size, 20)} · ${text(props.space, 80)}`),
      h("div", { class: "w-actions" }, href ? h("a", { class: "btn", href, download: name }, tr("w.download")) : null));
  },
};

function chartData(props) {
  return list(props.data).slice(0, 40).map((d) => ({ label: text(d && d.label, 40), value: Number(d && d.value) || 0 }));
}
