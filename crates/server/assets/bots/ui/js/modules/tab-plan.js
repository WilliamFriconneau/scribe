// SPDX-License-Identifier: AGPL-3.0-only
// Panel tab "plan": the permanent plan of a folder (steps and nested sub-tasks), editable in place.
import { mountPlan } from "./plan/view.js";

export default {
  id: "plan",
  kind: "tab",
  icon: "list",
  titleKey: "tab.plan",
  mount: (container, ctx) => mountPlan(container, ctx),
};
