// SPDX-License-Identifier: AGPL-3.0-only
// Panel tab "todo": native Scribe cards or git tickets, chosen per folder in Config.
import { mountTodo } from "./todo/todo-view.js";

export default {
  id: "todo",
  kind: "tab",
  icon: "todo",
  titleKey: "tab.todo",
  mount: (container, ctx) => mountTodo(container, ctx),
};
