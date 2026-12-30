// SPDX-License-Identifier: AGPL-3.0-only
// Global page "settings": appearance and language are real; the rest arrives with the settings work.
export default {
  id: "settings",
  kind: "page",
  icon: "gear",
  titleKey: "page.settings.title",
  mount(container, ctx) {
    const { ui, t } = ctx;
    const theme = ui.segmented({
      label: t("page.settings.appearance"),
      value: ctx.theme.pref,
      options: [
        { value: "auto", label: t("menu.theme.auto") },
        { value: "light", label: t("menu.theme.light") },
        { value: "dark", label: t("menu.theme.dark") },
      ],
      onChange: (value) => ctx.theme.set(value),
    });
    const language = ui.segmented({
      label: t("page.settings.language"),
      value: ctx.i18n.lang,
      options: [
        { value: "fr", label: "Français" },
        { value: "en", label: "English" },
      ],
      onChange: (value) => ctx.i18n.setLang(value),
    });
    // One group per setting: heading and sentence above, a single row with the control below.
    const section = (title, text, label, control) => ui.group({
      title,
      description: text,
      content: ui.boxedList([ui.h("li", { class: "row stack" }, ui.h("span", { class: "body" }, ui.h("span", { class: "rt" }, label)), ui.h("span", { class: "suffix" }, control.el))]),
    });
    container.append(ui.h("div", { class: "module-root page" },
      section(t("page.settings.appearance"), t("page.settings.appearance.text"), t("menu.theme"), theme),
      section(t("page.settings.language"), t("page.settings.language.text"), t("menu.language"), language)));
  },
};
