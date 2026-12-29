// SPDX-License-Identifier: AGPL-3.0-only
// Laws and truths of a folder (docs/laws-and-truths.md). One panel per kind.
//
// The list shown is the effective one: the general items first, then each folder of the branch,
// with the source folder of every item. Inherited items are read-only here (a link takes you to
// their folder); the items of the folder itself can be added, edited, retired and reordered.

import { api } from "./api.js";
import { h, text, list, uid, safeHref } from "./dom.js";
import { t, tn } from "./i18n.js";

const failure = (e) => (e.offline ? t("err.offline") : e.message || t("err.request"));

const dateOf = (at) => (at ? new Date(at * 1000).toISOString().slice(0, 10) : "");

export class LawsPanel {
  /** @param {"law"|"truth"} kind */
  constructor(root, kind, navigate, onLoad) {
    this.onLoad = onLoad;
    this.root = root;
    this.kind = kind;
    this.navigate = navigate;
    this.space = null;
    this.data = null;
    this.status = h("p", { class: "panel-status", role: "status" });
    this.body = h("div", { class: "laws", "data-kind": kind });
    root.append(this.status, this.body);
  }

  /** Key of a string of this panel: "law.x" or "truth.x". */
  k(name) { return `${this.kind}.${name}`; }

  async load(space) {
    this.space = space;
    this.status.textContent = t("loading");
    try {
      const data = await api.laws(space);
      if (this.space !== space) return;
      this.data = data;
      if (this.onLoad) this.onLoad(data);
      this.status.textContent = "";
      this.render();
    } catch (e) {
      this.status.textContent = failure(e);
      this.body.replaceChildren();
    }
  }

  async #run(promise, ok) {
    try {
      await promise;
      await this.load(this.space);
      if (ok) this.status.textContent = ok;
    } catch (e) {
      this.status.textContent = failure(e);
    }
  }

  #label(space) {
    if (space && space === this.data.general) return t("tree.general");
    return text((this.data.labels && this.data.labels[space]) || space, 80);
  }

  #folderLink(space) {
    return h("a", { class: "folder-link", href: `#/s/${encodeURIComponent(space)}`, onclick: (e) => { e.preventDefault(); this.navigate(space); } },
      t("laws.open", { name: this.#label(space) }));
  }

  render() {
    const d = this.data;
    const eff = d.effective;
    const entries = list(this.kind === "law" ? eff.laws : eff.truths);
    const section = this.kind === "law" ? eff.size.laws : eff.size.truths;
    const own = entries.filter((e) => e.via === "own").length;
    const parts = [];

    if (d.is_general) {
      parts.push(h("p", { class: "w-note", "data-role": "general-banner", text: t(this.k("general")) }));
    }
    parts.push(h("p", { class: "w-note", "data-role": "size", text: tn(this.k("size"), section.entries, { tokens: section.tokens, budget: section.budget }) }));

    // Empty state, and the "follows" line when the folder adds nothing itself.
    if (!entries.length) {
      const where = d.parent_label || d.parent;
      parts.push(h("p", { class: "empty", "data-role": "empty" },
        where
          ? t(this.k("empty.parent"), { where: text(where, 80) })
          : t(this.k("empty"))));
    } else if (!own) {
      const from = eff.inherits_from ? this.#label(eff.inherits_from) : null;
      parts.push(h("p", { class: "w-note", "data-role": "follows", text: from ? t(this.k("follows.from"), { from }) : t(this.k("follows")) }));
    }

    // Grouped by the folder that contributes them, in the order of the chain (root first).
    const groups = new Map();
    for (const link of list(eff.chain)) groups.set(link.space, []);
    for (const entry of entries) {
      if (!groups.has(entry.shown_in)) groups.set(entry.shown_in, []);
      groups.get(entry.shown_in).push(entry);
    }
    for (const [space, items] of groups) {
      if (!items.length) continue;
      const inherited = space !== d.space;
      parts.push(h("section", { class: "law-group", "data-source": space, "aria-label": t(this.k("from"), { where: this.#label(space) }) },
        h("h3", {}, this.#label(space), inherited ? h("span", { class: "tag", text: t("laws.inherited") }) : h("span", { class: "tag", text: t("laws.here") }),
          space === d.general ? h("span", { class: "tag", text: t("laws.everywhere") }) : null),
        inherited ? this.#folderLink(space) : null,
        h("ol", { class: "law-list" }, items.map((entry, i) => this.#item(entry, i, items)))));
    }

    if (this.kind === "truth" && list(eff.excepted).length) {
      parts.push(h("section", { class: "law-group", "data-role": "excepted" },
        h("h3", { text: t("truth.excepted") }),
        h("ul", { class: "law-list" }, list(eff.excepted).map((x) => this.#excepted(x)))));
    }

    parts.push(this.#addForm());
    parts.push(this.#linkForm());
    parts.push(this.#legacy());
    const notices = list(eff.notices);
    if (notices.length) {
      parts.push(h("ul", { class: "w-note", "data-role": "notices", "aria-label": t("laws.notices") }, notices.map((n) => h("li", { text: text(n.message, 300) }))));
    }
    this.body.replaceChildren(...parts);
  }

  #item(entry, index, siblings) {
    const d = this.data;
    const mine = entry.via === "own" && entry.owner === d.space;
    const linked = entry.via === "linked";
    const badges = [];
    if (linked) badges.push(h("span", { class: "tag", "data-role": "linked", text: t("laws.linked", { name: this.#label(entry.owner) }) }));
    if (!entry.included) badges.push(h("span", { class: "tag", "data-role": "over-budget", text: t("laws.over") }));
    const source = entry.source && d.sources && d.sources[entry.source];
    const sourceNote = source
      ? h("a", { class: "source", href: safeHref(`/app/note/${encodeURIComponent(source.space)}/${encodeURIComponent(source.note_id)}`) || "#", target: "_blank", rel: "noopener" }, t("laws.fromnote", { id: text(source.note_id, 8), v: source.version }))
      : entry.source ? h("span", { class: "source", text: t("laws.from", { name: text(entry.source, 60) }) }) : null;
    const status = h("p", { class: "panel-status", role: "status" });
    const actions = h("div", { class: "w-actions" });
    const li = h("li", { class: "law-item", "data-id": entry.id, "data-via": entry.via, "data-owner": entry.owner },
      entry.title ? h("strong", { class: "law-title", text: text(entry.title, 120) }) : null,
      h("p", { class: "law-text", text: text(entry.text, 1200) }),
      h("p", { class: "w-meta" }, ...badges, sourceNote, ` v${entry.version}${entry.changed_at ? `, ${dateOf(entry.changed_at)}` : ""}`),
      actions, status);

    if (mine) {
      const first = index === 0;
      const last = index === siblings.length - 1;
      const move = (delta) => {
        const ids = siblings.filter((s) => s.via === "own").map((s) => s.id);
        const at = ids.indexOf(entry.id);
        const to = at + delta;
        if (to < 0 || to >= ids.length) return;
        ids.splice(to, 0, ids.splice(at, 1)[0]);
        const rest = list(this.kind === "law" ? this.data.effective.laws : this.data.effective.truths).filter((s) => s.via === "own" && !ids.includes(s.id)).map((s) => s.id);
        this.#run(api.reorderLaws(d.space, this.kind, [...ids, ...rest]), t("laws.saved.order"));
      };
      actions.append(
        h("button", { type: "button", class: "btn", "aria-label": t("laws.up.long"), disabled: first || undefined, onclick: () => move(-1) }, t("laws.up")),
        h("button", { type: "button", class: "btn", "aria-label": t("laws.down.long"), disabled: last || undefined, onclick: () => move(1) }, t("laws.down")),
        h("button", { type: "button", class: "btn", "data-action": "edit", onclick: () => this.#edit(li, entry) }, t("edit")),
        h("button", { type: "button", class: "btn", "data-action": "retire", onclick: () => this.#run(api.retireLaw(d.space, entry.id), t("laws.saved.retired")) }, t("laws.retire")));
    } else if (linked && entry.shown_in === d.space) {
      actions.append(h("button", { type: "button", class: "btn", "data-action": "unlink", onclick: () => this.#run(api.unlinkLaw(d.space, entry.link), t("laws.saved.unlinked")) }, t("laws.unlink")));
    } else {
      actions.append(h("span", { class: "w-note", "data-role": "readonly", text: t("laws.readonly") }));
    }
    if (this.kind === "truth" && !mine && !(linked && entry.shown_in === d.space)) {
      actions.append(h("button", { type: "button", class: "btn", "data-action": "except", onclick: () => this.#exceptForm(li, entry) }, t("truth.excepted")));
    }
    return li;
  }

  #excepted(x) {
    const d = this.data;
    const mine = x.declared_in === d.space;
    return h("li", { class: "law-item", "data-id": x.entry.id, "data-role": "excepted-item" },
      h("p", { class: "law-text struck", text: text(x.entry.text, 1200) }),
      h("p", { class: "w-meta", text: t(mine ? "truth.except.here" : "truth.except.below", { from: this.#label(x.entry.owner), where: this.#label(x.declared_in), reason: text(x.reason, 300) }) }),
      mine ? h("button", { type: "button", class: "btn", "data-action": "restore", onclick: () => this.#run(api.removeException(d.space, x.exception), t("truth.saved.holds")) }, t("truth.holds")) : null);
  }

  #exceptForm(li, entry) {
    const id = uid("rs");
    const input = h("input", { id, class: "input", type: "text", maxlength: 300, autocomplete: "off" });
    const form = h("form", { class: "w-row", onsubmit: (e) => {
      e.preventDefault();
      this.#run(api.addException(this.data.space, entry.owner, entry.id, input.value.trim()), t("truth.saved.except"));
    } }, h("label", { for: id, text: t("truth.reason") }), input, h("button", { type: "submit", class: "btn btn-primary", text: t("truth.record") }));
    li.append(form);
    input.focus();
  }

  #edit(li, entry) {
    const tid = uid("et");
    const x = uid("ex");
    const title = h("input", { id: tid, class: "input", type: "text", maxlength: 120, value: entry.title, autocomplete: "off" });
    const body = h("textarea", { id: x, class: "input", rows: 3, maxlength: 1200 });
    body.value = entry.text;
    const form = h("form", { class: "law-edit", onsubmit: (e) => {
      e.preventDefault();
      this.#run(api.updateLaw(this.data.space, entry.id, { title: title.value.trim(), text: body.value.trim() }), t("saved"));
    } },
      h("label", { for: tid, text: t("laws.title") }), title, h("label", { for: x, text: t("laws.text") }), body,
      h("div", { class: "w-actions" }, h("button", { type: "submit", class: "btn btn-primary", text: t("save") }),
        h("button", { type: "button", class: "btn", onclick: () => this.render() }, t("cancel"))));
    li.replaceChildren(form);
    body.focus();
  }

  #addForm() {
    const tid = uid("nt");
    const x = uid("nx");
    const title = h("input", { id: tid, class: "input", type: "text", maxlength: 120, autocomplete: "off" });
    const body = h("textarea", { id: x, class: "input", rows: 2, maxlength: 1200 });
    return h("form", { class: "law-add", "data-role": "add", onsubmit: (e) => {
      e.preventDefault();
      const value = body.value.trim();
      if (!value) { this.status.textContent = t(this.k("write")); body.focus(); return; }
      this.#run(api.createLaw(this.data.space, { kind: this.kind, title: title.value.trim(), text: value }), t("laws.saved.added"));
    } },
      h("h3", { text: t(this.k("add")) }),
      h("label", { for: tid, text: t("laws.title") }), title,
      h("label", { for: x, text: t(this.k("body")) }), body,
      h("button", { type: "submit", class: "btn btn-primary", text: t(this.k("add.btn")) }));
  }

  #linkForm() {
    const box = h("details", { class: "law-link", "data-role": "link" },
      h("summary", { text: t(this.k("link")) }));
    const select = h("select", { class: "input", "aria-label": t("laws.link.item") });
    const go = h("button", { type: "button", class: "btn", text: t("laws.link.go"), onclick: () => {
      const value = select.value;
      if (!value) return;
      const [space, id] = JSON.parse(value);
      this.#run(api.linkLaw(this.data.space, space, id), t("laws.saved.linked"));
    } });
    let loaded = false;
    box.addEventListener("toggle", async () => {
      if (!box.open || loaded) return;
      loaded = true;
      try {
        const data = await api.lawCatalogue(this.data.space);
        const options = list(data.items).filter((i) => i.kind === this.kind);
        select.replaceChildren(...(options.length
          ? options.map((i) => h("option", { value: JSON.stringify([i.space, i.id]), text: `${text(i.space_label, 40)}: ${text(i.title || i.text, 80)}` }))
          : [h("option", { value: "", text: t(this.k("link.none")) })]));
      } catch (e) {
        this.status.textContent = failure(e);
      }
    });
    box.append(h("div", { class: "w-row" }, select, go));
    return box;
  }

  /** Legacy pinned notes: shown as they are, collapsed, with the source id. Never rewritten. */
  #legacy() {
    const eff = this.data.effective;
    const notes = [...list(eff.legacy), ...list(eff.todo)];
    const wrap = h("section", { class: "law-group", "data-role": "legacy" }, h("h3", { text: t("laws.legacy") }),
      h("p", { class: "w-note", text: t("laws.legacy.note") }));
    if (!notes.length) {
      wrap.append(h("p", { class: "empty", text: t("laws.legacy.none") }));
      return wrap;
    }
    const kindSelect = (id) => h("select", { id, class: "input", "aria-label": t("laws.promote.as") },
      ["law", "truth"].map((k) => h("option", { value: k, selected: k === this.kind || undefined, text: t(`${k}.name`) })));
    for (const note of notes) {
      const pre = h("pre", { class: "legacy-text", tabindex: 0, text: text(note.text, 20000) });
      const sel = uid("pk");
      const status = h("p", { class: "panel-status", role: "status" });
      const promote = note.kind === "todo" ? null : h("div", { class: "w-row" },
        h("label", { class: "sr-only", for: sel, text: t("laws.promote.as") }), kindSelect(sel),
        h("button", { type: "button", class: "btn", "data-action": "promote", onclick: () => {
          const selection = window.getSelection();
          const passage = selection && selection.rangeCount && pre.contains(selection.anchorNode) ? selection.toString().trim() : "";
          if (!passage) { status.textContent = t("laws.promote.select"); return; }
          const kind = document.getElementById(sel).value;
          this.#run(api.promoteLaw(this.data.space, { note_id: note.note_id, kind, passage }), t("laws.saved.promoted"));
        } }, t("laws.promote")));
      const href = safeHref(`/app/note/${encodeURIComponent(note.space)}/${encodeURIComponent(note.note_id)}`);
      wrap.append(h("details", { class: "legacy-note", "data-note": note.note_id, "data-kind": note.kind },
        h("summary", {}, text(note.title, 120), h("span", { class: "tag", text: note.kind }),
          h("span", { class: "tag", text: note.via === "own" ? t("laws.here") : t("laws.fromfolder", { name: this.#label(note.space) }) }),
          note.truncated ? h("span", { class: "tag", text: t("laws.cut") }) : null),
        h("p", { class: "w-meta" }, t("laws.note"), " ", href ? h("a", { href, target: "_blank", rel: "noopener" }, text(note.note_id, 12)) : text(note.note_id, 12), " ", t("laws.note.size", { v: note.version, tokens: note.full_tokens })),
        pre, promote, status));
    }
    return wrap;
  }
}
