// SPDX-License-Identifier: AGPL-3.0-only
// "Add a client": choose the assistant, copy and run the connection steps, wait until it shows up
// as Connected, then choose which sources it may reach (none is ticked, mail least of all).
// The connection itself is the real OAuth flow of the server; the per-client reach is a fixture
// until the gateway grants per client exist (#270).

import { openWizard } from "./wizard.js";

const MAIL = /mail|courrier|imap|smtp|gmail|outlook/i;
const FIXTURE = "scribe.fixture.client-reach";

function saveReach(kind, names) {
  try {
    const all = JSON.parse(localStorage.getItem(FIXTURE) || "{}");
    all[kind] = names;
    localStorage.setItem(FIXTURE, JSON.stringify(all));
  } catch {
    /* kept for this page only */
  }
}

export function openAddClient(ctx, { nodes, done }) {
  const { ui } = ctx;
  const { h, button, icon, toggleSwitch, banner } = ui;
  const tr = ctx.t;
  const wizard = openWizard(ctx, { title: tr("conn.cli.title"), total: 3 });
  const state = { kind: "claude", connected: null };
  const known = new Set(nodes.filter((n) => n.side === "clients").map((n) => n.id));
  let stopWaiting = () => {};
  wizard.dialog.closed.then(() => stopWaiting());
  const cancel = button({ label: tr("conn.action.cancel"), onClick: () => wizard.dialog.close() });
  const endpoint = `${location.origin}/mcp`;

  function codeBlock(text) {
    const pre = h("pre", { class: "conn-code", tabindex: "0", "aria-label": text }, text);
    const copy = button({ label: tr("conn.cli.copy"), icon: "copy", variant: "flat", size: "sm", onClick: async () => {
      try {
        await navigator.clipboard.writeText(text);
        copy.querySelector("span").textContent = tr("conn.cli.copied");
      } catch {
        const range = document.createRange();
        range.selectNodeContents(pre);
        getSelection().removeAllRanges();
        getSelection().addRange(range);
        ctx.toast({ message: tr("conn.cli.copy.failed") });
      }
    } });
    return h("div", { class: "conn-codewrap" }, pre, copy);
  }

  function stepChoose() {
    const CHOICES = [["claude", "terminal", "conn.cli.claude"], ["other", "bot", "conn.cli.other"], ["key", "key", "conn.cli.key"]];
    const list = h("ul", { class: "boxed conn-choices", role: "radiogroup", "aria-label": tr("conn.cli.choose") });
    const buttons = [];
    const paint = () => buttons.forEach((b) => { b.setAttribute("aria-checked", String(b.dataset.value === state.kind)); b.tabIndex = b.dataset.value === state.kind ? 0 : -1; });
    for (const [value, iconName, key] of CHOICES) {
      const b = h("button", { type: "button", role: "radio", class: "row-hit", "data-value": value, onclick: () => { state.kind = value; paint(); } },
        h("span", { class: "prefix" }, icon(iconName)), h("span", { class: "body" }, h("span", { class: "rt" }, tr(key)), h("span", { class: "rs" }, tr(`${key}.text`))));
      buttons.push(b);
      list.append(h("li", { class: "row activatable", role: "none" }, b));
    }
    list.addEventListener("keydown", (event) => {
      const at = buttons.findIndex((b) => b === document.activeElement);
      const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[event.key];
      if (at < 0 || !step) return;
      event.preventDefault();
      const next = (at + step + buttons.length) % buttons.length;
      state.kind = buttons[next].dataset.value;
      paint();
      buttons[next].focus();
    });
    paint();
    wizard.set(1, [h("p", { class: "conn-lead" }, tr("conn.cli.choose")), list], [cancel, button({ label: tr("conn.next"), variant: "suggested", onClick: stepConnect })]);
  }

  async function stepConnect() {
    const status = h("p", { class: "conn-waiting", role: "status", "aria-live": "polite" });
    let steps;
    if (state.kind === "claude") {
      steps = [h("p", null, tr("conn.cli.step.run")), codeBlock(`claude mcp add --transport http scribe ${endpoint}`), h("p", null, tr("conn.cli.step.sign")), h("p", null, tr("conn.cli.step.wait")), h("p", { class: "conn-note" }, tr("conn.cli.desktop"))];
    } else if (state.kind === "other") {
      steps = [h("p", null, tr("conn.cli.other.step.url")), codeBlock(endpoint), h("p", null, tr("conn.cli.other.step.sign")), h("p", null, tr("conn.cli.step.wait"))];
    } else {
      let account = "<account>";
      try {
        account = (await ctx.api.get("session", { signal: ctx.signal })).user?.id || account;
      } catch {
        /* placeholder kept */
      }
      steps = [h("p", null, tr("conn.cli.key.step.create")), codeBlock(`scribe key create ${account} --label assistant`), h("p", null, tr("conn.cli.key.step.use")), codeBlock(endpoint)];
    }
    const next = button({ label: tr("conn.next"), variant: "suggested", disabled: state.kind !== "key", onClick: stepReach });
    const later = button({ label: tr("conn.cli.later"), onClick: () => { wizard.dialog.close(); done(); } });
    wizard.set(2, [...steps, state.kind === "key" ? null : status], [button({ label: tr("conn.back"), onClick: stepChoose }), later, next]);
    if (state.kind === "key") return;
    status.textContent = tr("conn.cli.waiting");
    let stopped = false;
    const started = Date.now();
    const tick = async () => {
      if (stopped) return;
      try {
        const data = await ctx.api.get(`connections?lang=${ctx.i18n.lang}`, { signal: ctx.signal });
        const fresh = (data.nodes || []).find((n) => n.side === "clients" && n.kind === "assistant" && !known.has(n.id));
        if (fresh) {
          state.connected = fresh;
          status.replaceChildren(banner({ kind: "info", inline: true, text: tr("conn.cli.connected", { name: fresh.label }) }));
          next.disabled = false;
          next.focus();
          return;
        }
      } catch {
        /* try again */
      }
      if (Date.now() - started > 10 * 60 * 1000) return void (status.textContent = tr("conn.cli.timeout"));
      setTimeout(tick, 3000);
    };
    stopWaiting = () => { stopped = true; };
    setTimeout(tick, 1500);
  }

  function stepReach() {
    stopWaiting();
    const sources = nodes.filter((n) => n.side === "sources" && n.kind === "mcp");
    const chosen = new Set();
    const rows = sources.map((node) => {
      const sw = toggleSwitch({ label: tr("conn.cli.reach.switch", { name: node.label }), checked: false, onChange: (on) => (on ? chosen.add(node.label) : chosen.delete(node.label)) });
      return ui.row({ icon: "plug", title: node.label, subtitle: MAIL.test(node.label) ? tr("conn.cli.reach.mail") : undefined, clamp: 1, suffix: sw });
    });
    const list = rows.length ? ui.boxedList(rows, { label: tr("conn.cli.reach") }) : h("p", { class: "conn-note" }, tr("conn.cli.reach.none"));
    const finish = button({ label: tr("conn.done"), variant: "suggested", onClick: () => { saveReach(state.kind, [...chosen]); wizard.dialog.close(); done(); } });
    wizard.set(3, [h("h4", null, tr("conn.cli.reach")), h("p", { class: "conn-note" }, tr("conn.cli.reach.text")), list, banner({ kind: "info", inline: true, text: tr("conn.cli.reach.soon") })], [button({ label: tr("conn.back"), onClick: stepConnect }), finish]);
  }

  stepChoose();
}
