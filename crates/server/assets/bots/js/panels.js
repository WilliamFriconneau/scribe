// SPDX-License-Identifier: AGPL-3.0-only
// Configuration panel (REST). The tickets board is the memory interface's own, shown in the pane.

import { api } from "./api.js";
import { h, text, list } from "./dom.js";

const failure = (e) => (e.offline ? "The server cannot be reached." : e.message || "Request failed.");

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
