// SPDX-License-Identifier: AGPL-3.0-only
// Configuration panel (REST). The tickets board is the memory interface's own, shown in the pane.

import { api } from "./api.js";
import { h, text, list } from "./dom.js";
import { t } from "./i18n.js";

const failure = (e) => (e.offline ? t("err.offline") : e.message || t("err.request"));

export class ConfigPanel {
  constructor(root) {
    this.root = root;
  }

  async load(space) {
    this.root.replaceChildren(h("p", { class: "panel-status", role: "status", text: t("loading") }));
    let c;
    try {
      c = await api.config(space);
    } catch (e) {
      this.root.replaceChildren(h("p", { class: "panel-status", role: "status", text: failure(e) }));
      return;
    }
    const rows = [
      [t("config.provider"), c.provider], [t("config.model"), c.model], [t("config.effort"), c.effort], [t("config.template"), c.template],
      [t("config.repo"), c.repo_url], [t("config.key"), c.key_ref],
    ].filter(([, v]) => v);
    const own = list(c.instructions).filter((i) => i.text);
    this.root.replaceChildren(
      h("section", { class: "card" },
        h("h3", { class: "card-label", text: t("config.bot") }),
        rows.length
          ? h("dl", { class: "config" }, rows.flatMap(([k, v]) => [h("dt", { text: k }), h("dd", { text: text(v, 300), title: text(v, 300) })]))
          : h("p", { class: "w-note", text: t("config.none") })),
      h("p", { class: "w-note", text: t("config.note") }),
      ...(own.length ? [h("h3", { class: "section-label", text: t("config.own") }),
        ...own.map((i) => h("section", { class: "card" },
          h("h4", { class: "card-label", text: text(i.label ?? i.space, 80) }),
          h("p", { class: "txt", text: text(i.text, 4000) })))] : []),
      ...(c.key_ref ? [h("p", { class: "w-note", text: t("config.secret") })] : []));
  }
}
