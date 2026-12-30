// SPDX-License-Identifier: AGPL-3.0-only
// Accounts: write-only key form, upload of a pi auth file, and the guided
// subscription sign-in. A secret is cleared from the page as soon as it is sent
// and is never shown again: the list only says that credentials exist.

import { h } from "../dom.js";
import { H, poll } from "./client.js";
import { fromApi } from "./errors.js";
import { t } from "./i18n.js";
import { badge, button, copyButton, field, flash, note } from "./ui.js";

const slug = (text) => text.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40);

function errorNote(error) {
  const e = fromApi(error);
  const invalidField = error && error.field ? ` (${error.field})` : "";
  return note("bad", h("strong", { text: e.title + invalidField }), e.detail ? h("p", { class: "hm-detail", text: e.detail }) : null, e.hint ? h("p", { text: e.hint }) : null);
}

function keyForm(def, state, onDone) {
  const label = h("input", { type: "text", maxlength: 80, autocomplete: "off", value: def.name });
  const provider = h("input", { type: "text", list: "hm-providers", maxlength: 40, autocomplete: "off", spellcheck: "false", value: def.kind === "pi" || def.kind === "opencode" ? "opencode-go" : "" });
  const list = h("datalist", { id: "hm-providers" }, state.preset_providers.map((p) => h("option", { value: p.id, text: p.name })));
  const key = h("input", { type: "password", autocomplete: "new-password", spellcheck: "false", autocapitalize: "off", maxlength: 4096, "data-secret": "1" });
  const out = h("div", { class: "hm-result" });
  const submit = h("button", { type: "submit", class: "hm-btn hm-primary", text: t("account.save_key") });
  const form = h("form", { class: "hm-form" }, field(t("account.label"), label), field(t("account.provider"), provider, t("account.provider_hint")), list, field(t("account.key"), key, t("account.key_hint")), h("div", { class: "hm-actions" }, submit), out);
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const value = key.value;
    key.value = "";
    submit.disabled = true;
    try {
      const id = slug(`${def.id}-${label.value}`) || `${def.id}-account`;
      const data = await H.putKey({ id, label: label.value.trim(), kind: def.kind, provider: provider.value.trim(), key: value });
      flash(t("account.key_saved", { name: data.account.label }));
      onDone(data.account);
    } catch (error) {
      out.replaceChildren(errorNote(error));
    } finally {
      submit.disabled = false;
    }
  });
  return form;
}

function importForm(def, onDone) {
  const label = h("input", { type: "text", maxlength: 80, autocomplete: "off", value: t("account.imported_label") });
  const file = h("input", { type: "file", accept: "application/json,.json" });
  const out = h("div", { class: "hm-result" });
  const submit = h("button", { type: "submit", class: "hm-btn hm-primary", text: t("account.import") });
  const form = h("form", { class: "hm-form" }, h("p", { class: "hm-hint", text: t("account.import_hint") }), field(t("account.label"), label), field(t("account.file"), file), h("div", { class: "hm-actions" }, submit), out);
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const chosen = file.files && file.files[0];
    if (!chosen) return out.replaceChildren(note("bad", t("account.no_file")));
    if (chosen.size > 1024 * 1024) return out.replaceChildren(note("bad", t("account.file_big")));
    submit.disabled = true;
    try {
      const content = await chosen.text();
      const data = await H.importPi({ id: slug(`pi-${label.value}`) || "pi-import", label: label.value.trim(), content });
      file.value = "";
      flash(t("account.imported", { name: data.account.label, providers: data.account.providers.join(", ") }));
      onDone(data.account);
    } catch (error) {
      out.replaceChildren(errorNote(error));
    } finally {
      submit.disabled = false;
    }
  });
  return form;
}

function loginForm(def, onDone) {
  const label = h("input", { type: "text", maxlength: 80, autocomplete: "off", value: def.name });
  const out = h("div", { class: "hm-result" });
  const start = h("button", { type: "submit", class: "hm-btn hm-primary", text: t("login.start", { name: def.name }) });
  const form = h("form", { class: "hm-form" }, h("p", { class: "hm-hint", text: t(`login.intro.${def.kind}`) }), field(t("account.label"), label), h("div", { class: "hm-actions" }, start), out);
  let stop = () => {};
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    start.disabled = true;
    try {
      const data = await H.loginStart({ id: slug(`${def.id}-${label.value}`) || `${def.id}-account`, label: label.value.trim(), kind: def.kind });
      follow(data.login);
    } catch (error) {
      start.disabled = false;
      out.replaceChildren(errorNote(error));
    }
  });

  function follow(first) {
    stop();
    const view = h("div", { class: "hm-login" });
    out.replaceChildren(view);
    stop = poll(
      () => H.login(first.id),
      (data, err) => {
        if (err) return view.replaceChildren(errorNote(err));
        const login = data.login;
        const parts = [h("p", { class: "hm-muted" }, t("login.command"), " ", h("code", { text: login.command }))];
        if (login.status === "starting") parts.push(h("p", { text: t("login.starting") }));
        if (login.url && login.status === "waiting") {
          parts.push(h("p", { text: t("login.open_url") }), h("p", {}, h("a", { href: login.url, target: "_blank", rel: "noopener noreferrer", class: "hm-url-link", text: login.url }), " ", copyButton(login.url, t("login.copy_url"))));
        }
        if (login.device_code && login.status === "waiting") parts.push(h("p", { text: t("login.enter_code") }), h("p", { class: "hm-code" }, h("code", { class: "hm-device", text: login.device_code }), " ", copyButton(login.device_code)));
        if (login.wants_code && login.status === "waiting") parts.push(codeBox(login));
        if (login.status === "succeeded") parts.push(note("ok", t("login.done")));
        if (login.status === "failed") parts.push(note("bad", t("login.failed"), login.message === "timeout" ? h("p", { text: t("login.timeout") }) : null));
        if (login.status === "cancelled") parts.push(note("warn", t("login.cancelled")));
        parts.push(h("details", { class: "hm-details" }, h("summary", { text: t("login.output") }), h("pre", { class: "hm-log", text: login.lines.join("\n") })));
        if (login.status === "waiting" || login.status === "starting") parts.push(button(t("login.cancel"), () => H.loginCancel(login.id).catch(() => {}), { small: true }));
        view.replaceChildren(...parts);
        if (login.status !== "waiting" && login.status !== "starting") start.disabled = false;
        if (login.status === "succeeded") {
          flash(t("login.done"));
          onDone({ id: login.account });
        }
      },
      (data) => !["starting", "waiting"].includes(data.login.status),
      1200,
    );
  }

  function codeBox(login) {
    const code = h("input", { type: "password", autocomplete: "off", spellcheck: "false", maxlength: 512, "data-secret": "1" });
    const result = h("div", {});
    const form2 = h("form", { class: "hm-inline" }, field(t("login.code"), code, t("login.code_hint")), h("button", { type: "submit", class: "hm-btn hm-primary", text: t("login.send_code") }), result);
    form2.addEventListener("submit", async (event) => {
      event.preventDefault();
      const value = code.value;
      code.value = "";
      try {
        await H.loginCode(login.id, value);
        result.replaceChildren(note("ok", t("login.code_sent")));
      } catch (error) {
        result.replaceChildren(errorNote(error));
      }
    });
    return form2;
  }
  return form;
}

/** The add-account area of a harness, by the methods its card declares. */
export function addAccount(def, state, onDone) {
  const methods = def.account_methods;
  const panels = [];
  if (methods.includes("api_key")) panels.push([t("account.tab_key"), () => keyForm(def, state, onDone)]);
  if (methods.includes("file_import")) panels.push([t("account.tab_import"), () => importForm(def, onDone)]);
  if (methods.includes("subscription")) panels.push([t("account.tab_login"), () => loginForm(def, onDone)]);
  const body = h("div", { class: "hm-tabpanel" });
  const tabs = h("div", { class: "hm-tabs", role: "tablist" });
  const show = (i) => {
    body.replaceChildren(panels[i][1]());
    [...tabs.children].forEach((b, j) => b.setAttribute("aria-selected", String(i === j)));
  };
  panels.forEach(([name], i) => tabs.append(h("button", { type: "button", role: "tab", class: "hm-tab", onclick: () => show(i), text: name })));
  if (panels.length) show(0);
  return h("div", {}, panels.length > 1 ? tabs : null, body);
}

export function accountList(state, onChange) {
  if (!state.accounts.length) return h("p", { class: "hm-muted", text: t("account.none") });
  const kindName = (k) => (state.harnesses.find((x) => x.kind === k) || { name: k }).name;
  return h(
    "ul",
    { class: "hm-list" },
    state.accounts.map((a) => {
      const remove = button(t("account.delete"), async () => {
        if (!confirmDelete(remove)) return;
        try {
          await H.deleteAccount(a.id);
          onChange();
        } catch (error) {
          remove.after(errorNote(error));
        }
      }, { small: true, danger: true, disabled: a.used_by.length > 0 });
      return h(
        "li",
        { class: "hm-row" },
        h("div", { class: "hm-grow" }, h("strong", { text: a.label }), " ", badge("muted", kindName(a.kind)), " ", a.credentials_present ? badge("ok", t("account.has_credentials")) : badge("warn", t("account.no_credentials")), a.providers.length ? h("p", { class: "hm-muted", text: t("account.covers", { providers: a.providers.join(", ") }) }) : null, a.used_by.length ? h("p", { class: "hm-muted", text: t("account.used_by", { list: a.used_by.join(", ") }) }) : null),
        remove,
      );
    }),
  );
}

/** Two clicks instead of a dialog (the viewer may not show dialogs). */
function confirmDelete(buttonEl) {
  if (buttonEl.dataset.armed === "1") return true;
  buttonEl.dataset.armed = "1";
  buttonEl.textContent = t("common.confirm_again");
  setTimeout(() => {
    buttonEl.dataset.armed = "";
    buttonEl.textContent = t("account.delete");
  }, 4000);
  return false;
}
