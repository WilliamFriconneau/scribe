// SPDX-License-Identifier: AGPL-3.0-only
// Placeholder module factory: an empty state in the right place with the right strings.
// A real module replaces its file and does not need this.

/** Tab placeholder: title, icon and `tab.<id>.empty.*` strings. */
export function tabPlaceholder(id, iconName) {
  return {
    id,
    kind: "tab",
    icon: iconName,
    titleKey: `tab.${id}`,
    mount(container, ctx) {
      container.append(ctx.ui.h("div", { class: "module-root placeholder" }, ctx.ui.statusPage({
        icon: iconName,
        title: ctx.t(`tab.${id}.empty.title`),
        text: ctx.t(`tab.${id}.empty.text`),
      })));
    },
  };
}

/** Global page placeholder with `page.<id>.empty.*` strings. */
export function pagePlaceholder(id, iconName) {
  return {
    id,
    kind: "page",
    icon: iconName,
    titleKey: `page.${id}.title`,
    mount(container, ctx) {
      container.append(ctx.ui.h("div", { class: "module-root placeholder" }, ctx.ui.statusPage({
        icon: iconName,
        title: ctx.t(`page.${id}.empty.title`),
        text: ctx.t(`page.${id}.empty.text`),
      })));
    },
  };
}
