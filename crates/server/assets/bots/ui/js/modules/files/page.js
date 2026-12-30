// SPDX-License-Identifier: AGPL-3.0-only
import { useStrings, sharedStrings } from "../shared/strings.js";
import strings from "./strings.js";
import { mountAllFiles } from "./global.js";

export default {
  id: "files",
  kind: "page",
  icon: "files",
  titleKey: "page.files.title",
  mount(container, ctx) {
    const tx = useStrings(ctx, sharedStrings, strings);
    return mountAllFiles(container, ctx, tx);
  },
};
