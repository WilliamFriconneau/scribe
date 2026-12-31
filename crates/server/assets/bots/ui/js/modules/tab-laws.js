// SPDX-License-Identifier: AGPL-3.0-only
// Panel tab "laws": the effective list of laws of the folder (docs/ui/modules.md).
import { mountLaws } from "./laws/laws-view.js";

export default {
  id: "laws",
  kind: "tab",
  icon: "law",
  titleKey: "tab.laws",
  mount: (container, ctx) => mountLaws(container, ctx),
};
