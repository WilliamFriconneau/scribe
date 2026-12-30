// SPDX-License-Identifier: AGPL-3.0-only
// First run: one calm screen per decision, no sidebar, "Skip" on every step. Welcome, choose an
// assistant (engine and key details stay behind an advanced section), the first folder, the first
// question. Route `#/onboarding/<n>`.

import harnessStrings from "../harness/strings.js";
import { harnessApi, loadServerStrings, quietAbort } from "../harness/data.js";
import connStrings from "../connections/strings.js";
import setStrings from "../settings/strings.js";
import { openAddAccount } from "../settings/accounts.js";
import { openInstall } from "../settings/install.js";
import strings from "./strings.js";

const TOTAL = 4;
/** What the person chose so far; kept while the screens change. */
const state = { choice: "demo", folder: null };
const KIND_OF = { claude: "claude", pi: "pi" };

export default {
  id: "onboarding",
  kind: "page",
  icon: "quill",
  titleKey: "page.onboarding.title",
  mount: quietAbort(async (container, ctx) => {
    const { ui } = ctx;
    const { h, icon, button, field, select, banner, status } = ui;
    ctx.i18n.add(harnessStrings);
    ctx.i18n.add(connStrings);
    ctx.i18n.add(setStrings);
    ctx.i18n.add(strings);
    ctx.useStyle(new URL("../connections/connections.css", import.meta.url));
    ctx.useStyle(new URL("../settings/settings.css", import.meta.url));
    ctx.useStyle(new URL("./onboarding.css", import.meta.url));
    const tr = ctx.t;
    const api = harnessApi(ctx.api);
    const n = Math.min(TOTAL, Math.max(1, Number(ctx.route.rest?.[0]) || 1));
    const go = (step) => ctx.router.go(`#/onboarding/${step}`);
    const leave = (hash = "#/") => {
      try { localStorage.setItem("scribe.ui.onboarding", "done"); } catch { /* the gate then asks again next time */ }
      ctx.router.go(hash);
    };
    const skip = () => (n < TOTAL ? go(n + 1) : leave());

    const bar = h("div", { class: "onb-progress", role: "progressbar", "aria-valuemin": "1", "aria-valuemax": String(TOTAL), "aria-valuenow": String(n), "aria-valuetext": tr("onb.progress", { n, total: TOTAL }), "aria-label": tr("onb.label") });
    for (let i = 1; i <= TOTAL; i += 1) bar.append(h("span", { class: i <= n ? "on" : "" }));
    const shell = (title, text, content, buttons) => h("section", { class: "onb-card", "aria-labelledby": "onb-title" },
      bar, h("p", { class: "onb-step" }, tr("onb.progress", { n, total: TOTAL })),
      h("h1", { id: "onb-title", tabindex: "-1" }, title), h("p", { class: "onb-text" }, text), content,
      h("div", { class: "onb-actions" }, button({ label: tr("onb.skip"), variant: "flat", onClick: skip }), h("span", { class: "onb-spacer" }), ...buttons));
    const root = h("div", { class: "module-root onb" });
    container.append(root);
    const back = () => button({ label: tr("onb.back"), onClick: () => go(n - 1) });
    const next = (label = tr("onb.next"), run = () => go(n + 1), disabled = false) => button({ label, variant: "suggested", disabled, onClick: run });

    // ---- 1: welcome ----
    if (n === 1) {
      const example = (kind) => h("div", { class: "onb-example" }, h("span", { class: "prefix" }, icon(kind === "law" ? "law" : "truth")),
        h("div", { class: "body" }, h("span", { class: "rs" }, tr(`onb.1.${kind}`)), h("p", { class: "onb-quote", "aria-label": tr(`onb.1.${kind}.name`) }, tr(`onb.1.${kind}.example`))));
      root.append(shell(tr("onb.1.title"), tr("onb.1.text"), h("div", { class: "onb-examples" }, example("law"), example("truth")), [next()]));
    }

    // ---- 2: choose an assistant ----
    if (n === 2) {
      const S = await loadServerStrings(ctx.api, ctx.i18n.lang, { signal: ctx.signal });
      let overview = null;
      const prepare = h("div", { class: "onb-prepare", "aria-live": "polite" });
      const nextSlot = h("span");
      const list = h("ul", { class: "boxed conn-choices", role: "radiogroup", "aria-label": tr("onb.2.choices") });
      const buttons = [];
      const refresh = async () => {
        try { overview = await api.overview({ signal: ctx.signal }); } catch (error) { if (error?.name === "AbortError") return; overview = null; }
        drawPrepare();
      };
      const kind = () => KIND_OF[state.choice];
      const def = () => overview?.harnesses?.find((e) => e.kind === kind());
      const account = () => overview?.accounts?.find((a) => a.kind === kind() && a.credentials_present);
      const ready = () => state.choice === "demo" || (def()?.current_ready && account());
      function drawPrepare() {
        prepare.replaceChildren();
        if (state.choice !== "demo" && overview) {
          const d = def();
          const rows = [
            h("div", { class: "onb-need" }, h("span", null, tr("onb.2.program")), d?.current_ready ? status({ kind: "ok", label: tr("onb.2.program.ready") }) : button({ label: `${tr("onb.2.install")} ${d?.name || ""}`.trim(), size: "sm", onClick: () => d && openInstall(ctx, S, d, { version: null, onDone: refresh }) })),
            h("div", { class: "onb-need" }, h("span", null, tr("onb.2.access")), account() ? status({ kind: "ok", label: tr("onb.2.access.ready") }) : button({ label: tr("onb.2.account"), size: "sm", disabled: !d?.current_ready, onClick: () => openAddAccount(ctx, S, overview, { onDone: refresh }) })),
          ];
          prepare.append(h("h2", { class: "onb-sub" }, tr("onb.2.prepare")), ...rows);
          if (ready()) prepare.append(banner({ kind: "info", inline: true, text: tr("onb.2.ready") }));
        }
        nextSlot.replaceChildren(next(tr("onb.next"), proceed, !ready()));
      }
      async function proceed() {
        if (state.choice !== "demo") {
          try {
            const d = def();
            await api.bind({ harness: d.id, account: account().id });
            ctx.toast({ message: tr("onb.2.bound") });
          } catch {
            ctx.toast({ message: tr("onb.2.failed") });
            return;
          }
        }
        go(3);
      }
      const paint = () => buttons.forEach((b) => { b.setAttribute("aria-checked", String(b.dataset.value === state.choice)); b.tabIndex = b.dataset.value === state.choice ? 0 : -1; });
      for (const [value, iconName] of [["demo", "bot"], ["claude", "terminal"], ["pi", "key"]]) {
        const b = h("button", { type: "button", role: "radio", class: "row-hit", "data-value": value, onclick: () => { state.choice = value; paint(); drawPrepare(); } },
          h("span", { class: "prefix" }, icon(iconName)), h("span", { class: "body" }, h("span", { class: "rt" }, tr(`onb.2.${value}`)), h("span", { class: "rs" }, tr(`onb.2.${value}.text`))));
        buttons.push(b);
        list.append(h("li", { class: "row activatable", role: "none" }, b));
      }
      list.addEventListener("keydown", (event) => {
        const at = buttons.findIndex((b) => b === document.activeElement);
        const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[event.key];
        if (at < 0 || !step) return;
        event.preventDefault();
        const to = (at + step + buttons.length) % buttons.length;
        state.choice = buttons[to].dataset.value;
        paint();
        drawPrepare();
        buttons[to].focus();
      });
      paint();
      const advanced = h("details", { class: "set-details onb-advanced" }, h("summary", null, tr("onb.2.advanced")), h("p", { class: "conn-note" }, tr("onb.2.advanced.text")), button({ label: tr("onb.2.advanced.link"), variant: "flat", size: "sm", href: "#/settings/harnesses" }));
      root.append(shell(tr("onb.2.title"), tr("onb.2.text"), h("div", { class: "onb-body" }, list, prepare, advanced), [back(), nextSlot]));
      drawPrepare();
      refresh();
    }

    // ---- 3: first folder ----
    if (n === 3) {
      const tree = await ctx.api.tree({ signal: ctx.signal }).catch(() => ({ tree: [] }));
      const roots = tree.tree || [];
      // Nothing is chosen for the person. No route creates a folder yet, so no name is asked for:
      // the screen says so and links to the way that exists.
      const existing = select([{ value: "", label: tr("onb.3.existing.none") }, ...roots.map((r) => ({ value: r.id, label: r.label }))], { value: state.folder?.id || "" });
      const proceed = () => {
        const chosen = roots.find((r) => r.id === existing.value);
        state.folder = chosen ? { id: chosen.id, label: chosen.label } : null;
        go(4);
      };
      const choice = roots.length ? field({ label: tr("onb.3.existing"), control: existing }) : h("p", { class: "conn-note" }, tr("onb.3.none"));
      const create = h("div", { class: "onb-create" }, h("p", { class: "conn-note" }, tr("onb.3.create")),
        button({ label: tr("onb.3.create.link"), size: "sm", onClick: () => leave("#/connections?add=client") }));
      root.append(shell(tr("onb.3.title"), tr("onb.3.text"), h("div", { class: "onb-body" }, choice, create), [back(), next(tr("onb.next"), proceed)]));
    }

    // ---- 4: first question ----
    if (n === 4) {
      let folder = state.folder;
      if (!folder) {
        const tree = await ctx.api.tree({ signal: ctx.signal }).catch(() => ({ tree: [] }));
        folder = tree.tree?.[0] ? { id: tree.tree[0].id, label: tree.tree[0].label } : null;
      }
      const ideas = [1, 2, 3].map((i) => button({ label: tr(`onb.4.idea${i}`), onClick: () => leave(folder ? `#/f/${encodeURIComponent(folder.id)}/chat?ask=${encodeURIComponent(tr(`onb.4.idea${i}`))}` : "#/") }));
      root.append(shell(tr("onb.4.title"), tr("onb.4.text"), h("div", { class: "onb-ideas" }, ...ideas), [back(), button({ label: folder ? tr("onb.4.open", { name: folder.label }) : tr("onb.4.later"), variant: "suggested", onClick: () => leave(folder ? `#/f/${encodeURIComponent(folder.id)}/chat` : "#/") })]));
      try { localStorage.setItem("scribe.ui.onboarding", "done"); } catch { /* the gate asks again */ }
    }
    root.querySelector("h1")?.focus({ preventScroll: true });
  }),
};
