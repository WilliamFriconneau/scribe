// SPDX-License-Identifier: AGPL-3.0-only
// Global page "À valider": every approval waiting for the owner, across folders, grouped by folder.
// Each request is shown in full (what the bot wants to write), Refuse on the left, View in the chat
// and Approve on the right. The answer goes through the chat socket of the folder, like in the chat,
// so the perimeter, the journal and the bot's follow-up are the same.
import { h } from "../core/dom.js";
import { icon } from "../icons.js";
import { STRINGS } from "../../locales/chat.js";
import { renderWidget } from "./chat/widgets.js";
import { applyAction } from "./chat/events.js";
import { oneShot, sessionBearer } from "./chat/socket.js";
import { createFormatters } from "./chat/rules.js";

/** Group `[{space, label, ...}]` by folder, keeping the order of first appearance (newest first). */
export function groupByFolder(approvals) {
  const groups = new Map();
  for (const item of approvals) {
    if (!groups.has(item.space)) groups.set(item.space, { space: item.space, label: item.label || item.space, items: [] });
    groups.get(item.space).items.push(item);
  }
  return [...groups.values()];
}

function widgetFrom(entry) {
  const w = entry.widget || {};
  return { kind: "widget", id: String(w.id), widgetKind: "approval", props: w.props && typeof w.props === "object" ? w.props : {}, expires: typeof w.expires === "number" ? w.expires : null, settled: null, result: null, error: null, field: null, pending: false, rev: 0 };
}

export default {
  id: "approvals",
  kind: "page",
  icon: "shield",
  titleKey: "page.approvals.title",
  async mount(container, ctx) {
    ctx.i18n.add(STRINGS);
    ctx.useStyle(new URL("./chat/chat.css", import.meta.url));
    const { ui } = ctx;
    const tr = ctx.t;
    const fmt = createFormatters(ctx.i18n);
    const root = h("div", { class: "module-root page approvals" });
    container.append(root);
    root.append(ui.skeleton({ rows: 3, label: tr("approvals.loading") }));
    let pending = 0;
    const cards = new Map(); // widget id to { entry, widget, el, footer }

    const env = {
      tr,
      ui,
      hideActions: true,
      folderHref: (space, tab, rest = []) => ctx.router.href({ view: "folder", folder: space, tab, rest }),
      copy: () => {},
      now: () => Math.floor(Date.now() / 1000),
      number: fmt.number,
      time: fmt.time,
      act() {},
    };

    function paintCount() {
      ctx.setBadge(pending);
      const sub = root.querySelector("[data-count]");
      if (sub) sub.textContent = tr("approvals.sub", { n: pending });
    }

    /** The widget with the page's own footer inside its frame. */
    function paintCard(card) {
      const fresh = renderWidget(card.widget, env);
      fresh.append(h("footer", { class: "split" }, ...footerNodes(card)));
      card.host.replaceChildren(fresh);
    }

    function footerNodes(card) {
      const { widget, entry } = card;
      if (widget.settled) {
        return [h("span", { class: "ap-done status" }, h("span", { class: `dot ${widget.settled === "allow" ? "ok" : "danger"}`, "aria-hidden": "true" }, ""), tr(widget.settled === "allow" ? "approvals.done.approved" : "approvals.done.refused")), h("a", { class: "btn flat", href: env.folderHref(entry.space, "chat") }, h("span", null, tr("approvals.view")))];
      }
      const busy = widget.pending;
      return [
        ui.button({ label: tr("approvals.refuse"), disabled: busy, onClick: () => answer(card, "deny") }),
        h("span", { class: "end" },
          h("a", { class: "btn flat", href: env.folderHref(entry.space, "chat") }, h("span", null, tr("approvals.view"))),
          ui.button({ label: tr("approvals.approve"), variant: "suggested", disabled: busy, pending: busy, onClick: () => answer(card, "allow") })),
      ];
    }

    async function answer(card, action) {
      const { widget, entry } = card;
      widget.pending = true;
      widget.error = null;
      paintCard(card);
      const values = widget.props.version !== undefined ? { version: widget.props.version } : {};
      try {
        const frame = await oneShot(entry.space, { type: "widget_action", widget: widget.id, action, values }, (f) => (f.type === "widget_action" && String(f.widget) === widget.id ? f : undefined), { bearer: sessionBearer() });
        applyAction({ items: [widget] }, frame);
        if (frame.ok !== false && widget.settled) {
          pending = Math.max(0, pending - 1);
          paintCount();
        }
      } catch {
        widget.pending = false;
        widget.error = tr("approvals.failed");
      }
      paintCard(card);
    }

    function draw(list) {
      pending = list.length;
      root.replaceChildren();
      ctx.setBadge(pending);
      if (!list.length) {
        root.className = "module-root page approvals approvals-empty";
        root.append(ui.statusPage({ icon: "shield", title: tr("approvals.empty.t"), text: tr("approvals.empty.s"), action: { label: tr("approvals.empty.a"), href: "#/", variant: "default" } }));
        return;
      }
      root.append(h("p", { class: "page-lead", "data-count": "" }, tr("approvals.sub", { n: pending })));
      for (const group of groupByFolder(list)) {
        const ul = h("ul", { class: "ap-list", "aria-label": tr("approvals.list") });
        for (const entry of group.items) {
          const widget = widgetFrom(entry);
          const host = h("li", { class: "ap-card" });
          const card = { entry, widget, host };
          cards.set(widget.id, card);
          paintCard(card);
          ul.append(host);
        }
        root.append(h("section", { class: "ap-folder" },
          h("header", null, icon("folder"), h("h2", null, h("a", { href: env.folderHref(group.space, "chat") }, group.label)), h("span", { class: "caption" }, tr("approvals.folder.count", { n: group.items.length }))),
          ul));
      }
    }

    try {
      const data = await ctx.api.get("approvals", { signal: ctx.signal });
      if (ctx.signal.aborted) return;
      draw(Array.isArray(data?.approvals) ? data.approvals : []);
    } catch (error) {
      if (error?.name === "AbortError") return;
      root.replaceChildren(ui.statusPage({ icon: "offline", title: tr("approvals.error.t"), text: tr("approvals.error.s"), action: { label: tr("a.retry"), onClick: () => ctx.router.go("#/approvals") } }));
    }
  },
};
