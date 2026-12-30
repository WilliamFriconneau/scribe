// SPDX-License-Identifier: AGPL-3.0-only
// Panel tab "truths": the effective truths of the folder. The view is shared with the laws tab.
import { mountLaws } from "./laws/laws-view.js";

export default {
  id: "truths",
  kind: "tab",
  icon: "truth",
  titleKey: "tab.truths",
  mount: (container, ctx) => mountLaws("truth", container, ctx),
};
