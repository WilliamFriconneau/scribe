// SPDX-License-Identifier: AGPL-3.0-only
// Client of the autonomy routes (`api/bots/v1/autonomy/`, contract in docs/bots-autonomy.md).
// When the server does not serve them yet (404 or 501) the client falls back to an in-memory
// fixture with the same shapes, so the screen can be built and checked; `fixture` says which.

const missing = (error) => error?.status === 404 || error?.status === 501;

// ---- pure helpers (unit tested) -------------------------------------------------------------

/** Cost and tokens of a usage record, whatever the exact field names; null when unknown. */
export function usageOf(usage) {
  const number = (value) => (typeof value === "number" && Number.isFinite(value) ? value : null);
  const tokens = number(usage?.tokens) ?? (number(usage?.tokens_in) !== null || number(usage?.tokens_out) !== null ? (usage.tokens_in || 0) + (usage.tokens_out || 0) : null);
  return { cost: number(usage?.cost) ?? number(usage?.cost_total), tokens, complete: usage?.complete !== false };
}

/** Seconds as a short phrase part: `{ unit: "s" | "m" | "h", n }`. */
export function ageParts(seconds) {
  const s = Math.max(0, Math.round(seconds));
  if (s < 90) return { unit: "s", n: s };
  if (s < 5400) return { unit: "m", n: Math.round(s / 60) };
  return { unit: "h", n: Math.round(s / 3600) };
}

/** Group a goal for display: the label key of its status, and the kind of its dot. */
export function goalStatus(goal) {
  if (goal.status === "active" && (goal.progress?.needs_you || 0) > 0) return { key: "waiting", dot: "warn" };
  return { planning: { key: "planning", dot: "info" }, active: { key: "active", dot: "busy" }, paused: { key: "paused", dot: "" }, done: { key: "done", dot: "ok" }, cancelled: { key: "cancelled", dot: "" } }[goal.status] || { key: "active", dot: "" };
}

export const OPEN_GOALS = new Set(["planning", "active", "paused"]);

// ---- fixture -------------------------------------------------------------------------------

function makeFixture() {
  const now = Math.floor(Date.now() / 1000);
  const state = {
    control: "running",
    tick: now - 7,
    goals: [
      { id: 3, text: "Prepare the tax papers and spend at most 5 euros on it.", owner: "owner", status: "active", priority: 0, folders: [], budget_cap: { amount: 5, currency: "EUR" }, spent: { amount: 1.2, complete: true }, plan_ticket: { id: "t1", state: "done" }, question: null, progress: { total: 6, done: 2, in_progress: 1, open: 2, waiting: 0, needs_you: 1, needs_review: 0, percent: 33 }, created_at: now - 86400, updated_at: now - 600 },
      { id: 2, text: "Keep the garden ticket list moving this week.", owner: "owner", status: "active", priority: 0, folders: [], budget_cap: null, spent: { amount: 0.4, complete: false }, plan_ticket: { id: "t2", state: "done" }, question: null, progress: { total: 4, done: 3, in_progress: 1, open: 0, waiting: 0, needs_you: 0, needs_review: 0, percent: 75 }, created_at: now - 172800, updated_at: now - 3600 },
      { id: 4, text: "Sort the old photo folders.", owner: "owner", status: "planning", priority: 0, folders: [], budget_cap: null, spent: { amount: 0, complete: true }, plan_ticket: { id: "t4", state: "open" }, question: null, progress: { total: 0, done: 0, in_progress: 0, open: 0, waiting: 0, needs_you: 0, needs_review: 0, percent: 0 }, created_at: now - 300, updated_at: now - 300 },
      { id: 1, text: "Renew the insurance papers.", owner: "owner", status: "done", priority: 0, folders: [], budget_cap: null, spent: { amount: 0.8, complete: true }, plan_ticket: { id: "t0", state: "done" }, question: null, progress: { total: 3, done: 3, in_progress: 0, open: 0, waiting: 0, needs_you: 0, needs_review: 0, percent: 100 }, created_at: now - 604800, updated_at: now - 259200 },
    ],
    limits: [
      { scope: "global", key: "", period: "day", max_cost: 12, soft_percent: 80 },
      { scope: "global", key: "", period: "week", max_cost: 70, soft_percent: 80 },
    ],
    nextId: 5,
  };
  const status = () => {
    const at = Math.floor(Date.now() / 1000);
    if (state.control === "running" && at - state.tick > 10) state.tick = at - 3;
    return {
      state: state.control,
      queue_depth: 3,
      queue_by_folder: { garden: 2, finances: 1 },
      blocked: { later: 0, on_hold: 0, backing_off: 0, waiting_or_needs_you: 1 },
      running: state.control === "running" ? [{ id: 1, space: "garden", ticket: "t9", harness: "pi", started_at: at - 120, last_event_at: at - 5, silent_seconds: 5 }] : [],
      running_count: state.control === "running" ? 1 : 0,
      stuck_count: 0,
      stuck_after_seconds: 900,
      last_tick_at: state.tick,
      last_tick_age_seconds: at - state.tick,
      last_tick_note: "started 1, running 1",
      next_wakeups: [{ at: at + 240, what: "ticket_wake" }, { at: at + 600, what: "trigger" }, { at: at + 5400, what: "lease_expiry" }],
      spend_today: { window_start: at - (at % 86400), by_harness: { pi: { day: { cost: 4.2, tokens: 380000, complete: true }, week: { cost: 22.5, tokens: 2100000, complete: true } }, claude: { day: { cost: 1.1, tokens: 90000, complete: false }, week: { cost: 9.4, tokens: 600000, complete: false } } } },
      pacing: state.limits.map((limit) => ({ limit, usage: limit.period === "day" ? { cost: 5.3, tokens: 470000, complete: false } : { cost: 31.9, tokens: 2700000, complete: false }, pace: limit.period === "day" ? "go" : "go" })),
      goals: { planning: 1, active: 2, paused: 0 },
      dispatcher: { space: null, harness_bound: true },
      journal: [],
      now: at,
    };
  };
  return {
    status: async () => status(),
    control: async (action) => {
      state.control = { pause: "paused", resume: "running", kill: "killed", run_once: state.control }[action] || state.control;
      return status();
    },
    goals: async () => ({ goals: structuredClone(state.goals) }),
    addGoal: async (text) => {
      const goal = { id: state.nextId, text, owner: "owner", status: "planning", priority: 0, folders: [], budget_cap: null, spent: { amount: 0, complete: true }, plan_ticket: { id: `t${state.nextId}`, state: "open" }, question: null, progress: { total: 0, done: 0, in_progress: 0, open: 0, waiting: 0, needs_you: 0, needs_review: 0, percent: 0 }, created_at: Math.floor(Date.now() / 1000), updated_at: Math.floor(Date.now() / 1000) };
      state.nextId += 1;
      state.goals.unshift(goal);
      return { goal };
    },
    patchGoal: async (id, body) => {
      const goal = state.goals.find((g) => g.id === id);
      if (goal && body.status) goal.status = body.status;
      return { goal };
    },
    closeGoal: async (id, how) => {
      const goal = state.goals.find((g) => g.id === id);
      if (goal) goal.status = how === "done" ? "done" : "cancelled";
      return { goal };
    },
    pacing: async () => ({ limits: structuredClone(state.limits), rates: [], spend_today: status().spend_today }),
    setLimit: async (limit) => {
      const at = state.limits.findIndex((l) => l.scope === limit.scope && l.key === limit.key && l.period === limit.period);
      if (limit.max_cost == null && limit.max_tokens == null) state.limits.splice(at, 1);
      else if (at >= 0) state.limits[at] = { ...state.limits[at], ...limit };
      else state.limits.push(limit);
      return {};
    },
  };
}

/** The client: live routes when served, else the fixture. */
export async function connectAutonomy(api, signal) {
  const probe = async () => {
    try {
      await api.get("autonomy/status", { signal });
      return true;
    } catch (error) {
      if (error?.name === "AbortError") throw error;
      if (missing(error)) return false;
      throw error;
    }
  };
  if (!(await probe())) return { fixture: true, ...makeFixture() };
  const opts = { signal };
  return {
    fixture: false,
    status: () => api.get("autonomy/status", opts),
    control: (action) => api.post("autonomy/control", { action }, opts),
    goals: () => api.get("autonomy/goals?status=all", opts),
    addGoal: (text) => api.post("autonomy/goals", { text }, opts),
    patchGoal: (id, body) => api.patch(`autonomy/goals/${id}`, body, opts),
    closeGoal: (id, how) => api.post(`autonomy/goals/${id}/${how === "done" ? "done" : "cancel"}`, {}, opts),
    pacing: () => api.get("autonomy/pacing", opts),
    setLimit: (limit) => api.put("autonomy/limits", limit, opts),
  };
}
