// SPDX-License-Identifier: AGPL-3.0-only
// Tickets and configuration panels (REST).

import { api } from "./api.js";
import { h, text, list, uid } from "./dom.js";
import { STATE_LABELS, TICKET_STATES, stateLabel } from "./widgets.js";

const failure = (e) => (e.offline ? "The server cannot be reached." : e.message || "Request failed.");

export class TicketsPanel {
  constructor(root, onCount) {
    this.root = root;
    this.onCount = onCount;
    this.space = null;
    const id = uid("nt");
    this.status = h("p", { class: "panel-status", role: "status" });
    this.input = h("input", { id, class: "input", type: "text", maxlength: 240, autocomplete: "off", placeholder: "Describe the work" });
    this.form = h("form", { class: "ticket-form" },
      h("label", { for: id, text: "New ticket" }),
      h("div", { class: "w-row" }, this.input, h("button", { type: "submit", class: "btn btn-primary", text: "Create" })));
    this.list = h("div", { class: "tickets" });
    root.append(this.form, this.status, this.list);
    this.form.addEventListener("submit", (e) => { e.preventDefault(); this.#create(); });
  }

  async load(space) {
    this.space = space;
    this.status.textContent = "Loading…";
    try {
      const data = await api.tickets(space);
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
      this.status.textContent = "Ticket created.";
      await this.load(this.space);
      this.status.textContent = "Ticket created.";
    } catch (e) {
      this.status.textContent = failure(e);
    }
  }

  render(tickets) {
    this.onCount(tickets.filter((t) => t.state !== "done").length);
    if (!tickets.length) { this.list.replaceChildren(h("p", { class: "empty", text: "No tickets in this space yet." })); return; }
    this.list.replaceChildren(...tickets.map((t) => this.#card(t)));
  }

  #card(t) {
    const sel = uid("ts");
    const cm = uid("tc");
    const badge = h("span", { class: "badge", "data-state": t.state, text: stateLabel(t.state) });
    const claimed = h("span", { class: "claimed", text: t.claimed_by ? `Claimed by ${text(t.claimed_by, 40)}` : "Unclaimed" });
    const log = h("ul", { class: "w-comments", "aria-label": "Comments" }, list(t.comments).map((c) => h("li", { text: text(c.text ?? c, 600) })));
    const status = h("p", { class: "panel-status", role: "status" });
    const run = async (promise, done) => {
      try { await promise; done(); } catch (e) { status.textContent = failure(e); }
    };
    const select = h("select", { id: sel, class: "input", onchange: () => run(api.updateTicket(this.space, t.id, { state: select.value }), () => this.load(this.space)) },
      TICKET_STATES.map((s) => h("option", { value: s, selected: s === t.state || undefined, text: STATE_LABELS[s] })));
    const input = h("input", { id: cm, class: "input", type: "text", maxlength: 600, autocomplete: "off" });
    const claim = h("button", { type: "button", class: "btn", disabled: !!t.claimed_by, onclick: () => run(api.updateTicket(this.space, t.id, { claim: true }), () => this.load(this.space)) }, "Claim");
    return h("article", { class: "ticket", "aria-label": text(t.title, 160) },
      h("h3", { class: "ticket-title", text: text(t.title, 240) }),
      h("p", { class: "w-meta" }, `#${text(t.id, 20)} `, badge, " ", claimed),
      log,
      h("div", { class: "w-actions" }, claim, h("label", { class: "sr-only", for: sel, text: "State" }), select),
      h("form", { class: "w-row", onsubmit: (e) => {
        e.preventDefault();
        const v = input.value.trim();
        if (v) run(api.commentTicket(this.space, t.id, v), () => this.load(this.space));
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
      h("h3", { text: "Instructions" }),
      h("p", { class: "w-note", text: "Inherited from the top of the tree down to this space. Read-only here." }),
      h("ol", { class: "chain" }, list(c.instructions).map((i) => h("li", {},
        h("strong", { text: text(i.label ?? i.space, 80) }),
        h("p", { class: "txt", text: text(i.text, 4000) || "(none)" })))),
      ...(c.key_ref ? [h("p", { class: "w-note", text: "Secrets stay in the key vault; only the reference name is shown." })] : []));
  }
}
