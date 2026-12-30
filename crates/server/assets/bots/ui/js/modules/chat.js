// SPDX-License-Identifier: AGPL-3.0-only
// Folder chat, the central surface of a folder. Placeholder: replace with the real module.
export default {
  id: "chat",
  kind: "chat",
  icon: "chat",
  titleKey: "chat.title",
  mount(container, ctx) {
    container.append(ctx.ui.h("div", { class: "module-root placeholder" }, ctx.ui.statusPage({
      icon: "chat",
      title: ctx.t("chat.empty.title"),
      text: ctx.t("chat.empty.text", { name: ctx.folder.label }),
    })));
  },
};
