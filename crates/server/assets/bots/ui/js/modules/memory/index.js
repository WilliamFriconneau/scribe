// SPDX-License-Identifier: AGPL-3.0-only
import { useStrings, sharedStrings } from "../shared/strings.js";
import strings from "./strings.js";
import { mountMemory } from "./memory.js";

export default {
  id: "memory",
  kind: "tab",
  icon: "notes",
  titleKey: "tab.memory",
  mount(container, ctx) {
    const tx = useStrings(ctx, sharedStrings, strings);
    return mountMemory(container, ctx, tx);
  },
};
