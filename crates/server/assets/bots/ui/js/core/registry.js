// SPDX-License-Identifier: AGPL-3.0-only
// Registry of the modules the frame can host.
//
// A module is a plain object (see docs/ui-frame.md):
//
//   export default {
//     id: "memory",              // tab ids are fixed: status, plan, memory, files, todo, laws, truths, config
//     kind: "tab",               // "tab" | "chat" | "page" (pages: connections, files, settings)
//     icon: "notes",             // a name of the icon set
//     titleKey: "tab.memory",    // i18n key of the visible label
//     mount(container, ctx) {},  // draw into `container`; may be async; may return a cleanup function
//     unmount(container, ctx) {} // optional; runs before the container is emptied
//   };

import { TABS, PAGES } from "./router.js";

export const KINDS = ["tab", "chat", "page"];

export function validate(def) {
  const fail = (why) => {
    throw new TypeError(`module ${def?.id ?? "?"}: ${why}`);
  };
  if (!def || typeof def !== "object") fail("not an object");
  if (typeof def.id !== "string" || !/^[a-z][a-z0-9-]*$/.test(def.id)) fail("id must be lowercase letters, digits and dashes");
  if (!KINDS.includes(def.kind)) fail(`kind must be one of ${KINDS.join(", ")}`);
  if (typeof def.mount !== "function") fail("mount(container, ctx) is required");
  if (def.unmount !== undefined && typeof def.unmount !== "function") fail("unmount must be a function");
  if (typeof def.titleKey !== "string") fail("titleKey (an i18n key) is required");
  if (def.kind !== "chat" && typeof def.icon !== "string") fail("icon is required");
  if (def.kind === "tab" && !TABS.includes(def.id)) fail(`a tab id must be one of ${TABS.join(", ")}`);
  if (def.kind === "page" && !PAGES.includes(def.id)) fail(`a page id must be one of ${PAGES.join(", ")}`);
  if (def.kind === "chat" && def.id !== "chat") fail('the chat module has the id "chat"');
  return def;
}

export function createRegistry() {
  const modules = new Map();
  return {
    register(def) {
      validate(def);
      const key = `${def.kind}:${def.id}`;
      if (modules.has(key)) throw new Error(`module ${key} is already registered`);
      modules.set(key, def);
      return def;
    },
    get: (kind, id) => modules.get(`${kind}:${id}`),
    /** Tabs come back in the fixed order of the panel, whatever the registration order. */
    list(kind) {
      const found = [...modules.values()].filter((def) => def.kind === kind);
      if (kind === "tab") found.sort((a, b) => TABS.indexOf(a.id) - TABS.indexOf(b.id));
      return found;
    },
  };
}
