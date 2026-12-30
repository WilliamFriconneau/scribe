// SPDX-License-Identifier: AGPL-3.0-only
import { useStrings, sharedStrings } from "../shared/strings.js";
import strings from "./strings.js";
import { mountFiles } from "./browser.js";

export default {
  id: "files",
  kind: "tab",
  icon: "files",
  titleKey: "tab.files",
  mount(container, ctx) {
    const tx = useStrings(ctx, sharedStrings, strings);
    return mountFiles(container, ctx, tx);
  },
};
