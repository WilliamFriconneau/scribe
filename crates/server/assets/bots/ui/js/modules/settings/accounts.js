// SPDX-License-Identifier: AGPL-3.0-only
// Add an account: an API key (write only), an uploaded pi auth file, or the guided sign-in of a
// subscription (Claude Code, Codex). A secret leaves the page as soon as it is sent.

import { explain, harnessApi, poll, slugId } from "../harness/data.js";

export function openAddAccount(ctx, S, overview, { onDone, method, kind: wanted }) {
  const { ui } = ctx;
  const { h, button, field, input, select, segmented, banner, openDialog } = ui;
  const tr = ctx.t;
  const api = harnessApi(ctx.api);
  const taken = (overview.accounts || []).map((a) => a.id);
  // Claude Code and Codex sign in with a subscription: start there when one of them waits for its account.
  const signIn = (overview.harnesses || []).filter((entry) => ["claude", "codex"].includes(entry.kind) && entry.current && entry.current_ready);
  const waiting = signIn.some((entry) => !(overview.accounts || []).some((a) => a.kind === entry.kind));
  const state = { method: method || (waiting ? "login" : "key") };
  const content = h("div", { class: "conn-wizard-body" });
  const foot = h("div", { class: "conn-wizard-foot" });
  const dialog = openDialog({ title: tr("set.acc.title"), body: content, footer: foot });
  let stop = () => {};
  dialog.closed.then(() => stop());
  const note = h("div", { "aria-live": "polite" });
  const fail = (error) => {
    const e = explain(S, error);
    note.replaceChildren(banner({ kind: "danger", inline: true, text: [e.title, error?.field ? `(${error.field})` : "", e.detail, e.hint].filter(Boolean).join(" ") }));
  };
  const cancel = () => button({ label: tr("set.acc.cancel"), onClick: () => dialog.close() });
  const methods = segmented({ label: tr("set.acc.method"), value: state.method, options: [
    { value: "key", label: S("account.tab_key") }, { value: "import", label: S("account.tab_import") }, { value: "login", label: S("account.tab_login") },
  ], onChange: (value) => { state.method = value; draw(); } });

  function done(message) {
    dialog.close();
    ctx.toast({ message });
    onDone();
  }

  function keyForm() {
    const kind = select([{ value: "pi", label: "pi" }, { value: "opencode", label: "OpenCode" }], { value: "pi" });
    const label = input("text", { value: "", maxlength: "80", autocomplete: "off" });
    const provider = input("text", { value: "opencode-go", list: "set-providers", maxlength: "40", autocomplete: "off", spellcheck: "false" });
    const list = h("datalist", { id: "set-providers" }, (overview.preset_providers || []).map((p) => h("option", { value: p.id }, p.name)));
    const key = input("password", { autocomplete: "new-password", spellcheck: "false", autocapitalize: "off", maxlength: "4096" });
    const save = button({ label: S("account.save_key"), variant: "suggested", onClick: async () => {
      note.replaceChildren();
      save.disabled = true;
      try {
        const name = label.value.trim() || provider.value;
        await api.putKey({ id: slugId(name, taken), label: name, kind: kind.value, provider: provider.value.trim(), key: key.value });
        key.value = "";
        done(S("account.key_saved", { name }));
      } catch (error) {
        fail(error);
        save.disabled = false;
      }
    } });
    foot.replaceChildren(cancel(), save);
    return [field({ label: S("account.for"), control: kind }), field({ label: S("account.label"), control: label }), field({ label: S("account.provider"), control: provider, hint: S("account.provider_hint") }), list, field({ label: S("account.key"), control: key, hint: S("account.key_hint") })];
  }

  function importForm() {
    const label = input("text", { value: S("account.imported_label"), maxlength: "80", autocomplete: "off" });
    const file = input("file", { accept: ".json,application/json" });
    const go = button({ label: S("account.import"), variant: "suggested", onClick: async () => {
      note.replaceChildren();
      const chosen = file.files?.[0];
      if (!chosen) return void note.replaceChildren(banner({ kind: "danger", inline: true, text: S("account.no_file") }));
      if (chosen.size > 1024 * 1024) return void note.replaceChildren(banner({ kind: "danger", inline: true, text: S("account.file_big") }));
      go.disabled = true;
      try {
        const content = await chosen.text();
        await api.importPi({ id: slugId(label.value, taken), label: label.value.trim(), content });
        file.value = "";
        done(S("account.imported", { name: label.value.trim(), providers: "" }));
      } catch (error) {
        fail(error);
        go.disabled = false;
      }
    } });
    foot.replaceChildren(cancel(), go);
    return [h("p", { class: "conn-note" }, S("account.import_hint")), field({ label: S("account.label"), control: label }), field({ label: S("account.file"), control: file })];
  }

  function loginForm() {
    const ready = signIn;
    if (!ready.length) {
      foot.replaceChildren(cancel());
      return [banner({ kind: "info", inline: true, text: tr("set.acc.login.none") })];
    }
    const first = ready.find((entry) => entry.kind === wanted) || ready[0];
    const kind = select(ready.map((entry) => ({ value: entry.kind, label: entry.name })), { value: first.kind });
    const label = input("text", { value: first.name, maxlength: "80", autocomplete: "off" });
    const intro = h("p", { class: "conn-note" }, S(`login.intro.${first.kind}`));
    kind.addEventListener("change", () => { intro.textContent = S(`login.intro.${kind.value}`); label.value = ready.find((e) => e.kind === kind.value)?.name || ""; });
    const go = button({ label: S("login.start", { name: first.name }), variant: "suggested", onClick: async () => {
      go.disabled = true;
      try {
        const data = await api.loginStart({ id: slugId(label.value, taken), label: label.value.trim(), kind: kind.value });
        follow(data.login);
      } catch (error) {
        fail(error);
        go.disabled = false;
      }
    } });
    foot.replaceChildren(cancel(), go);
    return [intro, field({ label: S("account.for"), control: kind }), field({ label: S("account.label"), control: label })];
  }

  function follow(first) {
    const slot = h("div", { "aria-live": "polite", class: "conn-wizard-body" });
    content.replaceChildren(slot);
    const code = input("text", { autocomplete: "off", spellcheck: "false", maxlength: "512" });
    const send = button({ label: S("login.send_code"), onClick: async () => { send.disabled = true; try { await api.loginCode(first.id, code.value.trim()); code.value = ""; } catch (error) { fail(error); } send.disabled = false; } });
    const stopButton = button({ label: S("login.cancel"), onClick: () => api.loginCancel(first.id).catch(() => {}) });
    foot.replaceChildren(stopButton);
    stop = poll(() => api.login(first.id, { signal: ctx.signal }), (data, error) => {
      if (error) return slot.replaceChildren(banner({ kind: "danger", inline: true, text: explain(S, error).title }));
      const login = data.login;
      const parts = [h("p", { class: "conn-note" }, `${S("login.command")} `, h("code", null, login.command))];
      if (login.status === "starting") parts.push(h("p", null, S("login.starting")));
      if (login.url) parts.push(h("p", null, S("login.open_url")), h("p", null, h("a", { href: login.url, target: "_blank", rel: "noopener noreferrer", class: "set-wrap" }, login.url)));
      if (login.device_code) parts.push(h("p", null, S("login.enter_code")), h("p", null, h("code", { class: "set-code" }, login.device_code)));
      if (login.wants_code) parts.push(field({ label: S("login.code"), control: code, hint: S("login.code_hint") }), send);
      if (login.status === "succeeded") parts.push(banner({ kind: "info", inline: true, text: S("login.done") }));
      if (login.status === "failed") parts.push(banner({ kind: "danger", inline: true, text: login.message || S("login.failed") }));
      if (login.status === "cancelled") parts.push(banner({ kind: "info", inline: true, text: S("login.cancelled") }));
      if (login.lines?.length) parts.push(h("details", { class: "set-details" }, h("summary", null, S("login.output")), h("pre", { class: "set-log" }, login.lines.join("\n"))));
      slot.replaceChildren(...parts);
      if (login.status === "succeeded") foot.replaceChildren(button({ label: tr("set.acc.close"), variant: "suggested", onClick: () => { dialog.close(); onDone(); } }));
      else if (login.status !== "starting" && login.status !== "waiting") foot.replaceChildren(button({ label: tr("set.acc.close"), onClick: () => { dialog.close(); onDone(); } }));
    }, (data) => ["succeeded", "failed", "cancelled"].includes(data.login.status), { every: 1000, signal: ctx.signal });
  }

  function draw() {
    note.replaceChildren();
    const form = state.method === "key" ? keyForm() : state.method === "import" ? importForm() : loginForm();
    content.replaceChildren(h("div", { class: "field" }, h("span", { class: "label" }, tr("set.acc.method")), methods.el), ...form, note);
  }
  draw();
}
