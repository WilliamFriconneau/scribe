// SPDX-License-Identifier: AGPL-3.0-only
// Tickets and configuration panels (REST).

import { api } from "./api.js";
import { h, text, list, uid } from "./dom.js";
import { STATE_LABELS, TICKET_STATES, stateLabel } from "./widgets.js";

const failure = (e) => (e.offline ? "The server cannot be reached." : e.message || "Request failed.");

/** The message of a refusal, with what blocks a close when the server says so. */
function ticketFailure(e) {
  if (e.code === "close_guard") {
    const blockers = list(e.detail && e.detail.blockers).map((b) => (b.kind === "open_child" ? `open child "${text(b.title, 60)}"` : "unanswered question"));
    return `Cannot close: ${blockers.join(", ")}.`;
  }
  if (e.code === "stale_version") return "This ticket changed elsewhere. It has been reloaded: try again.";
  if (e.code === "held") return `Held by ${text(e.detail && e.detail.holder, 40)}.`;
  return failure(e);
}

export class TicketsPanel {
  constructor(root, onCount) {
    this.root = root;
    this.onCount = onCount;
    this.space = null;
    const id = uid("nt");
    const doneId = uid("sd");
    this.status = h("p", { class: "panel-status", role: "status" });
    this.input = h("input", { id, class: "input", type: "text", maxlength: 240, autocomplete: "off", placeholder: "Describe the work" });
    this.form = h("form", { class: "ticket-form" },
      h("label", { for: id, text: "New ticket" }),
      h("div", { class: "w-row" }, this.input, h("button", { type: "submit", class: "btn btn-primary", text: "Create" })));
    this.showDone = h("input", { id: doneId, type: "checkbox", onchange: () => this.load(this.space) });
    this.list = h("div", { class: "tickets" });
    root.append(this.form, h("p", { class: "w-row" }, this.showDone, h("label", { for: doneId, text: "Show done" })), this.status, this.list);
    this.form.addEventListener("submit", (e) => { e.preventDefault(); this.#create(); });
  }

  async load(space) {
    this.space = space;
    this.status.textContent = "Loading…";
    try {
      const data = await api.tickets(space, this.showDone.checked);
      if (this.space !== space) return;
      this.status.textContent = "";
      this.render(list(data.tickets));
    } catch (e) {
      this.status.textContent = failure(e);
      this.list.replaceChildren();
    }
  }

  async #create() {
    const title = this.input.value.trim();
    if (!title) { this.status.textContent = "Enter a title first."; this.input.focus(); return; }
    try {
      await api.createTicket(this.space, title);
      this.input.value = "";
      await this.load(this.space);
      this.status.textContent = "Ticket created.";
    } catch (e) {
      this.status.textContent = failure(e);
    }
  }

  render(tickets) {
    this.onCount(tickets.filter((t) => t.state !== "done").length);
    if (!tickets.length) { this.list.replaceChildren(h("p", { class: "empty", text: "No tickets in this space yet." })); return; }
    this.list.replaceChildren(...tickets.map((t) => this.#card(t, tickets)));
  }

  #card(t, all) {
    const sel = uid("ts");
    const cm = uid("tc");
    const extra = uid("tx");
    const badge = h("span", { class: "badge", "data-state": t.state, text: stateLabel(t.state) });
    const claimed = h("span", { class: "claimed", text: t.claimed_by ? `Claimed by ${text(t.claimed_by, 40)}` : "Unclaimed" });
    const where = t.space && t.space !== this.space ? h("span", { class: "tag", text: `in ${text(t.space, 40)}` }) : null;
    const log = h("ul", { class: "w-comments", "aria-label": "Comments" }, list(t.comments).map((c) =>
      h("li", { text: c.author ? `${text(c.author, 40)}: ${text(c.text, 600)}` : text(c.text ?? c, 600) })));
    const note = t.question ? h("p", { class: "w-note", text: `Question: ${text(t.question, 600)}` })
      : list(t.waiting_on).length ? h("p", { class: "w-note", text: `Waiting on: ${list(t.waiting_on).map((w) => text(w.title, 60)).join("; ")}` }) : null;
    const status = h("p", { class: "panel-status", role: "status" });
    const run = async (promise, ok) => {
      try { await promise; await this.load(this.space); if (ok) this.status.textContent = ok; }
      catch (e) {
        status.textContent = ticketFailure(e);
        if (e.code === "stale_version") await this.load(this.space);
      }
    };
    const select = h("select", { id: sel, class: "input", onchange: () => drawExtra() },
      TICKET_STATES.map((s) => h("option", { value: s, selected: s === t.state || undefined, text: STATE_LABELS[s] })));
    // The two states that need more than a name: a question for the person, a ticket to wait on.
    const extraBox = h("div", { class: "w-row" });
    const others = all.filter((o) => o.id !== t.id && o.state !== "done");
    const question = h("input", { id: extra, class: "input", type: "text", maxlength: 600, autocomplete: "off" });
    const waitOn = h("select", { id: extra, class: "input" }, others.map((o) => h("option", { value: o.id, text: text(o.title, 60) })));
    const drawExtra = () => {
      extraBox.replaceChildren();
      if (select.value === "needs_you") extraBox.append(h("label", { class: "sr-only", for: extra, text: "Question for you" }), question);
      if (select.value === "waiting") extraBox.append(h("label", { class: "sr-only", for: extra, text: "Waiting on" }), others.length ? waitOn : h("span", { text: "No other open ticket to wait on." }));
    };
    const setState = () => {
      const body = { state: select.value, expected_version: t.version };
      if (select.value === "needs_you") body.question = question.value.trim();
      if (select.value === "waiting") body.waiting_on = waitOn.value ? [waitOn.value] : [];
      return run(api.transitionTicket(this.space, t.id, body));
    };
    const input = h("input", { id: cm, class: "input", type: "text", maxlength: 600, autocomplete: "off" });
    const claim = t.claimed_by
      ? h("button", { type: "button", class: "btn", onclick: () => run(api.releaseTicket(this.space, t.id, t.version)) }, "Release")
      : h("button", { type: "button", class: "btn", disabled: t.state === "done" || undefined, onclick: () => run(api.claimTicket(this.space, t.id, t.version)) }, "Claim");
    return h("article", { class: "ticket", "aria-label": text(t.title, 160) },
      h("h3", { class: "ticket-title", text: text(t.title, 240) }),
      h("p", { class: "w-meta" }, `#${text(t.id, 40).slice(0, 8)} `, badge, " ", claimed, " ", where),
      note,
      log,
      h("div", { class: "w-actions" }, claim, h("label", { class: "sr-only", for: sel, text: "State" }), select,
        h("button", { type: "button", class: "btn", onclick: setState }, "Set state")),
      extraBox,
      h("form", { class: "w-row", onsubmit: (e) => {
        e.preventDefault();
        const v = input.value.trim();
        if (v) run(api.commentTicket(this.space, t.id, v));
      } }, h("label", { class: "sr-only", for: cm, text: "Comment" }), input, h("button", { type: "submit", class: "btn", text: "Comment" })),
      status);
  }
}

export class ConfigPanel {
  constructor(root) {
    this.root = root;
  }

  async load(space) {
    this.root.replaceChildren(h("p", { class: "panel-status", role: "status", text: "Loading…" }));
    let c;
    try {
      c = await api.config(space);
    } catch (e) {
      this.root.replaceChildren(h("p", { class: "panel-status", role: "status", text: failure(e) }));
      return;
    }
    const rows = [
      ["Provider", c.provider], ["Model", c.model], ["Effort", c.effort], ["Template", c.template],
      ["Repository", c.repo_url], ["Key reference", c.key_ref],
    ].filter(([, v]) => v);
    this.root.replaceChildren(
      h("dl", { class: "config" }, rows.flatMap(([k, v]) => [h("dt", { text: k }), h("dd", { text: text(v, 300) })])),
      h("p", { class: "w-note", text: "Laws and truths are edited in their own tabs. The bot reads the effective list of its folder." }),
      ...(list(c.instructions).some((i) => i.text) ? [h("h3", { text: "Text set on the bot itself" }),
        h("ol", { class: "chain" }, list(c.instructions).filter((i) => i.text).map((i) => h("li", {},
          h("strong", { text: text(i.label ?? i.space, 80) }), h("p", { class: "txt", text: text(i.text, 4000) }))))] : []),
      ...(c.key_ref ? [h("p", { class: "w-note", text: "Secrets stay in the key vault; only the reference name is shown." })] : []));
  }
}
