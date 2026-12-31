// SPDX-License-Identifier: AGPL-3.0-only
// Text and shape of one bot state, shared by the folder tree and the folder header (#337).
// DOM-free, unit tested.

import { shortDate } from "../core/text.js";

// State to the kind of dot (shape and colour both change, never colour alone).
export const BOT_SHAPES = { working: "busy", waiting: "warn", error: "danger", idle: "" };
export const WAIT_KINDS = ["person", "bot", "build"];
export const CHILD_STATES = ["error", "waiting", "working"];

export function childStateOf(node) {
  if (CHILD_STATES.includes(node?.childState)) return node.childState;
  return node?.childActive ? "working" : null;
}

/** Summary of the strongest state of a child folder: error, then waiting, then working. */
export function childStateText(node, t) {
  const state = childStateOf(node);
  if (!state) return null;
  return { state, shape: BOT_SHAPES[state], label: t(`tree.child.${state}`) };
}

export function botStateOf(node) {
  return Object.prototype.hasOwnProperty.call(BOT_SHAPES, node?.botState) ? node.botState : "idle";
}

export function durationParts(seconds) {
  const s = Math.max(0, Number(seconds) || 0);
  if (s < 90) return { unit: "s", n: Math.round(s) };
  if (s < 5400) return { unit: "m", n: Math.round(s / 60) };
  if (s < 172800) return { unit: "h", n: Math.round(s / 3600) };
  return { unit: "d", n: Math.round(s / 86400) };
}

/**
 * The visible words of the state of a bot, in the current language.
 * Returns `{ state, shape, label, detail }`; a working bot adds its elapsed time to `label`.
 */
export function botStateText(node, t, lang = "fr", nowSec = Date.now() / 1000) {
  const state = botStateOf(node);
  const shape = BOT_SHAPES[state];
  if (state === "working") {
    const since = Number.isFinite(node.stateSince) ? node.stateSince : nowSec;
    const parts = durationParts(nowSec - since);
    const time = t(`tree.dur.${parts.unit}`, { n: parts.n });
    return { state, shape, label: t("tree.working", { time }), detail: String(node.taskTitle || "").trim() };
  }
  if (state === "waiting") {
    const kind = WAIT_KINDS.includes(node.waitingFor) ? node.waitingFor : "person";
    return { state, shape, label: t(`tree.waiting.${kind}`), detail: String(node.waitingDetail || "").trim() };
  }
  if (state === "error") {
    return { state, shape, label: t("tree.state.error"), detail: "" };
  }
  const at = Number.isFinite(node.lastActivityAt) ? node.lastActivityAt : null;
  return {
    state,
    shape,
    label: t("tree.state.idle"),
    detail: at ? t("tree.idle.last", { time: shortDate(at, lang, nowSec * 1000) }) : t("tree.idle.never"),
  };
}

/** Accessible text of one state line (visible text plus its shape, without colour). */
export function botStateAria(node, t, lang = "fr", nowSec = Date.now() / 1000) {
  const { label, detail } = botStateText(node, t, lang, nowSec);
  return detail ? `${label} · ${detail}` : label;
}
