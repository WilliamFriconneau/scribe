// SPDX-License-Identifier: AGPL-3.0-only
// The few strings components need on their own (close, undo, ...) come from the
// translator the frame installs at start-up. Everything else is passed in by the caller.

let translate = (key) => key;
export const setTranslator = (fn) => {
  translate = fn;
};
export const tr = (key, params) => translate(key, params);
