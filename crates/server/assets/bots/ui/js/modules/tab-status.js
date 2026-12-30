// SPDX-License-Identifier: AGPL-3.0-only
// Panel tab "status": the live status of a folder that manages sub-folders (budgets, approvals,
// bots at work, suggestions, roadmap). Shown by default for such a folder.
import { mountStatus } from "./status/view.js";

export default {
  id: "status",
  kind: "tab",
  icon: "chart",
  titleKey: "tab.status",
  mount: (container, ctx) => mountStatus(container, ctx),
};
