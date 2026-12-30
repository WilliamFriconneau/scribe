// SPDX-License-Identifier: AGPL-3.0-only
// Panel tab "laws": the effective laws of the folder (docs/ui/modules.md). The view is shared with the truths tab.
import { mountLaws } from "./laws/laws-view.js";

export default {
  id: "laws",
  kind: "tab",
  icon: "law",
  titleKey: "tab.laws",
  mount: (container, ctx) => mountLaws("law", container, ctx),
};
