// SPDX-License-Identifier: AGPL-3.0-only
// Global page "veilleur": the dispatcher bot. Its chat, the goals in plain sentences (status and
// progress rolled up from the tickets), the pace (caps, quota, spend), the heartbeat of the
// autonomy engine and a switch that pauses everything. Backend contract: docs/bots-autonomy.md.

import { whyFailed } from "../core/errors.js";
import strings from "./veilleur/strings.js";
import { connectAutonomy, usageOf, ageParts, goalStatus, OPEN_GOALS } from "./veilleur/autonomy.js";
import { createThread } from "./veilleur/thread.js";
import { plainSummary } from "../core/text.js";

const POLL_MS = 5000;

export default {
  id: "veilleur",
  kind: "page",
  icon: "eye",
  titleKey: "nav.veilleur",
  async mount(container, ctx) {
    ctx.i18n.add(strings);
    ctx.useStyle(new URL("./veilleur/veilleur.css", import.meta.url));
    const { ui } = ctx;
    const { h } = ui;
    const L = (key, params) => ctx.t(key, params);
    const root = h("div", { class: "module-root vl-root" });
    container.append(root);
    root.append(ui.skeleton({ rows: 5 }));

    let auto;
    let treeData;
    try {
      [auto, treeData] = await Promise.all([connectAutonomy(ctx.api, ctx.signal), ctx.api.tree({ signal: ctx.signal })]);
    } catch (error) {
      if (error?.name === "AbortError") return undefined;
      root.replaceChildren(ui.statusPage({ icon: error.offline ? "offline" : "warn", title: L("tree.error.title"), text: whyFailed(error, L("tree.error.text"), L("err.failed")), action: { label: L("a.retry"), onClick: () => ctx.router.go(`#/veilleur?r=${Date.now()}`) } }));
      return undefined;
    }

    const money = (value) => ctx.i18n.number(value, { style: "currency", currency: "EUR" });
    const S = { status: null, fetchedAt: 0, goals: [], limits: [], tab: ctx.route.rest?.[0] === "pace" ? "pace" : "goals" };

    // ---- header: heartbeat, pause switch ----------------------------------------------------------
    const heart = h("div", { class: "vl-heart", role: "group", "aria-label": L("veilleur.heart") });
    const live = h("span", { class: "sr-only", role: "status" });
    let lastState = "";
    const pauseSwitch = ui.toggleSwitch({ label: L("veilleur.pause"), checked: false, onChange: (paused) => control(paused ? "pause" : "resume") });
    const bannerSlot = h("div", { class: "vl-banners" });
    const top = h("div", { class: "vl-top" }, heart, live, h("label", { class: "vl-pause" }, h("span", { class: "caption" }, L("veilleur.pause")), pauseSwitch));
    pauseSwitch.removeAttribute("aria-label");
    pauseSwitch.setAttribute("aria-label", L("veilleur.pause"));

    function elapsed() {
      return S.status?.last_tick_at ? S.status.last_tick_age_seconds + (Date.now() - S.fetchedAt) / 1000 : null;
    }

    function drawHeart() {
      const st = S.status;
      if (!st) return;
      const age = elapsed();
      const silent = st.state === "running" && age !== null && age > 120;
      // No pass yet: the switch says "running" but nothing will start (the engine may be off).
      const never = st.state === "running" && !st.last_tick_at;
      const kind = st.state === "killed" ? "danger" : st.state === "paused" ? "info" : silent || never ? "warn" : "ok";
      const label = L(never ? "veilleur.state.never" : silent ? "veilleur.state.silent" : `veilleur.state.${st.state}`);
      const parts = age === null ? null : ageParts(age);
      const wake = (st.next_wakeups || []).slice(0, 3).map((item) => {
        const left = ageParts(item.at - st.now - (Date.now() - S.fetchedAt) / 1000);
        return `${L(`veilleur.wake.in.${left.unit}`, { n: left.n })} · ${ctx.i18n.has(`veilleur.wake.${item.what}`) ? L(`veilleur.wake.${item.what}`) : item.what}`;
      });
      if (label !== lastState) {
        lastState = label;
        live.textContent = label;
      }
      heart.replaceChildren(...[
        h("span", { class: "status" }, h("span", { class: `dot ${kind === "ok" ? "ok" : kind}`, "aria-hidden": "true" }), label),
        h("span", { class: "num" }, L("veilleur.queue", { n: st.queue_depth })),
        h("span", { class: "num" }, L("veilleur.running", { n: st.running_count })),
        h("span", { class: `num${st.stuck_count ? " bad" : ""}` }, L("veilleur.stuck", { n: st.stuck_count })),
        parts ? h("span", { class: "caption" }, L(`veilleur.tick.${parts.unit}`, { n: parts.n })) : null,
        h("span", { class: "caption vl-wake" }, h("b", null, `${L("veilleur.wake.title")} `), wake.length ? wake.join(" ; ") : L("veilleur.wake.none")),
      ].filter(Boolean));
      pauseSwitch.setAttribute("aria-checked", String(st.state !== "running"));
      pauseSwitch.disabled = st.state === "killed";
      const banners = [];
      if (S.auto?.fixture) banners.push(ui.banner({ kind: "info", text: L("veilleur.fixture"), inline: true }));
      if (never) banners.push(ui.banner({ kind: "warn", text: L("veilleur.never"), inline: true, action: { label: L("veilleur.never.action"), href: "https://github.com/WilliamFriconneau/scribe/blob/main/docs/bots-autonomy.md" } }));
      if (silent) banners.push(ui.banner({ kind: "warn", text: L("veilleur.silent"), inline: true }));
      if (st.state === "paused") banners.push(ui.banner({ kind: "warn", text: L("veilleur.paused.banner"), action: { label: L("veilleur.resume"), onClick: () => control("resume") }, inline: true }));
      if (st.state === "killed") banners.push(ui.banner({ kind: "danger", text: L("veilleur.killed.banner"), action: { label: L("veilleur.resume"), onClick: () => control("resume") }, inline: true }));
      bannerSlot.replaceChildren(...banners);
    }
    S.auto = auto;

    async function control(action) {
      try {
        S.status = await auto.control(action);
        S.fetchedAt = Date.now();
        drawHeart();
        drawPace();
      } catch (error) {
        if (error?.name === "AbortError") return;
        ctx.toast({ message: L("veilleur.error.control") });
        drawHeart();
      }
    }

    // ---- goals --------------------------------------------------------------------------------------
    const goalsBody = h("div", { class: "vl-goals" });
    const goalInput = ui.input("text", { placeholder: L("veilleur.goals.placeholder"), maxlength: "500", autocomplete: "off" });
    const addButton = ui.button({ label: L("veilleur.goals.add.action"), variant: "suggested", onClick: () => addGoal() });
    goalInput.addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        addGoal();
      }
    });
    async function addGoal() {
      const text = goalInput.value.trim();
      if (!text) {
        goalInput.setAttribute("aria-invalid", "true");
        goalInput.focus();
        return;
      }
      goalInput.removeAttribute("aria-invalid");
      addButton.disabled = true;
      try {
        await auto.addGoal(text);
        goalInput.value = "";
        ctx.toast({ message: L("veilleur.goals.added") });
        await loadGoals();
      } catch (error) {
        if (error?.name !== "AbortError") ctx.toast({ message: L("veilleur.goals.error") });
      } finally {
        addButton.disabled = false;
      }
    }
    async function changeGoal(goal, how) {
      try {
        if (how === "pause") await auto.patchGoal(goal.id, { status: "paused" });
        else if (how === "resume") await auto.patchGoal(goal.id, { status: "active" });
        else await auto.closeGoal(goal.id, how);
        await loadGoals();
      } catch (error) {
        if (error?.name !== "AbortError") ctx.toast({ message: L("veilleur.goals.error") });
      }
    }
    function goalRow(goal) {
      const status = goalStatus(goal);
      const progress = goal.progress || {};
      const percent = Math.max(0, Math.min(100, progress.percent || 0));
      const label = L(`veilleur.goal.status.${status.key}`);
      const menuButton = ui.iconButton({ icon: "more", label: L("veilleur.goal.menu"), ariaHasPopup: "menu", onClick: (event) => {
        const items = [];
        if (goal.status === "active") items.push({ label: L("veilleur.goal.pause"), icon: "clock", onSelect: () => changeGoal(goal, "pause") });
        if (goal.status === "paused") items.push({ label: L("veilleur.goal.resume"), icon: "refresh", onSelect: () => changeGoal(goal, "resume") });
        if (OPEN_GOALS.has(goal.status)) items.push({ label: L("veilleur.goal.done"), icon: "check", onSelect: () => changeGoal(goal, "done") }, "-", { label: L("veilleur.goal.cancel"), icon: "x", danger: true, onSelect: () => changeGoal(goal, "cancel") });
        if (items.length) ui.openMenu(event.currentTarget, items, { align: "end" });
      } });
      menuButton.disabled = !OPEN_GOALS.has(goal.status);
      const spent = goal.spent ? L(goal.spent.complete ? "veilleur.goal.spent" : "veilleur.goal.spent.min", { amount: money(goal.spent.amount) }) + (goal.budget_cap ? ` ${L("veilleur.goal.cap", { amount: money(goal.budget_cap.amount) })}` : "") : "";
      return h("li", { class: "row vl-goal" },
        h("div", { class: "body" },
          h("span", { class: "rt wrap" }, plainSummary(goal.text)),
          h("span", { class: "rs vl-meta" }, h("span", { class: "status" }, h("span", { class: `dot ${status.dot}`, "aria-hidden": "true" }), label), spent ? h("span", null, spent) : null),
          progress.total
            ? h("span", { class: "rs" },
              h("span", { class: "progress", role: "progressbar", "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": String(percent), "aria-label": L("veilleur.goal.progress", { done: progress.done || 0, total: progress.total, percent }) }, h("i", { style: { width: `${percent}%` } })),
              L("veilleur.goal.progress", { done: progress.done || 0, total: progress.total, percent }))
            : h("span", { class: "rs" }, L("veilleur.goal.noplan")),
          goal.question ? h("span", { class: "rs wrap vl-question" }, L("veilleur.goal.question", { text: goal.question })) : null),
        h("span", { class: "suffix" }, menuButton));
    }
    function drawGoals() {
      const open = S.goals.filter((g) => OPEN_GOALS.has(g.status));
      const closed = S.goals.filter((g) => !OPEN_GOALS.has(g.status));
      goalsBody.replaceChildren(...[
        ui.group({ title: L("veilleur.goals.title"), description: L("veilleur.goals.text"), content: open.length ? h("ul", { class: "boxed" }, open.map(goalRow)) : h("p", { class: "caption vl-empty" }, L("veilleur.goals.empty")) }),
        closed.length ? h("details", { class: "vl-closed" }, h("summary", null, `${L("veilleur.goals.closed")} (${closed.length})`), h("ul", { class: "boxed" }, closed.map(goalRow))) : null,
        ui.group({ title: L("veilleur.goals.add"), content: h("div", { class: "vl-add" }, ui.field({ label: L("veilleur.goals.add"), control: goalInput, hideLabel: true }), addButton) }),
      ].filter(Boolean));
    }
    async function loadGoals() {
      const answer = await auto.goals();
      S.goals = answer.goals || [];
      drawGoals();
    }

    // ---- pace -----------------------------------------------------------------------------------------
    const paceBody = h("div", { class: "vl-pace" });
    const limitOf = (period) => S.limits.find((l) => l.scope === "global" && (l.key || "") === "" && l.period === period);
    function limitRow(period) {
      const limit = limitOf(period);
      const entry = (S.status?.pacing || []).find((p) => p.limit?.scope === "global" && p.limit?.period === period);
      const input = ui.input("number", { min: "0", step: "1", inputmode: "decimal", value: limit?.max_cost ?? "", "aria-label": L("veilleur.pace.amount") });
      const save = ui.button({ label: L("veilleur.pace.save"), size: "sm", onClick: async () => {
        const value = input.value === "" ? null : Number(input.value);
        if (value !== null && (!Number.isFinite(value) || value < 0)) {
          input.setAttribute("aria-invalid", "true");
          return;
        }
        input.removeAttribute("aria-invalid");
        try {
          await auto.setLimit({ scope: "global", key: "", period, max_cost: value, soft_percent: limit?.soft_percent ?? 80 });
          ctx.toast({ message: L("veilleur.pace.saved") });
          await refreshPace();
        } catch (error) {
          if (error?.name !== "AbortError") ctx.toast({ message: L("veilleur.error.control") });
        }
      } });
      const used = usageOf(entry?.usage);
      const percent = limit?.max_cost && used.cost !== null ? Math.min(100, Math.round((used.cost / limit.max_cost) * 100)) : null;
      const pace = entry?.pace;
      return h("li", { class: "row stack vl-limit" },
        h("span", { class: "body" }, h("span", { class: "rt" }, L(`veilleur.pace.${period === "day" ? "daily" : "weekly"}`)), h("span", { class: "rs" }, L(`veilleur.pace.${period === "day" ? "daily" : "weekly"}.text`)),
          limit?.max_cost == null ? h("span", { class: "rs" }, L("veilleur.pace.none")) : null,
          limit?.max_cost && used.cost !== null
            ? h("span", { class: "rs" },
              h("span", { class: "progress", role: "progressbar", "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": String(percent), "aria-label": L(used.complete ? "veilleur.pace.used" : "veilleur.pace.used.min", { used: money(used.cost), max: money(limit.max_cost) }) }, h("i", { style: { width: `${percent}%` } })),
              h("span", { class: "num" }, L(used.complete ? "veilleur.pace.used" : "veilleur.pace.used.min", { used: money(used.cost), max: money(limit.max_cost) })),
              pace ? h("span", { class: "status" }, h("span", { class: `dot ${{ go: "ok", slow: "warn", stop: "danger" }[pace] || ""}`, "aria-hidden": "true" }), L(`veilleur.pace.${pace}`)) : null)
            : null),
        h("span", { class: "suffix vl-edit" }, input, h("span", { "aria-hidden": "true" }, "€"), save));
    }
    function drawPace() {
      const st = S.status;
      const byHarness = Object.entries(st?.spend_today?.by_harness || {});
      let total = 0;
      let complete = true;
      const rows = byHarness.map(([name, windows]) => {
        const day = usageOf(windows.day);
        if (day.cost === null) complete = false;
        else total += day.cost;
        if (!day.complete) complete = false;
        return ui.row({ icon: "bot", title: name, suffix: h("span", { class: "num" }, day.cost === null ? L("veilleur.pace.unknown") : `${day.complete ? "" : "≥ "}${money(day.cost)}`) });
      });
      paceBody.replaceChildren(
        ui.group({ title: L("veilleur.pace.limits"), content: h("ul", { class: "boxed" }, limitRow("day"), limitRow("week")) }),
        ui.group({ title: L("veilleur.pace.today"), content: rows.length ? h("ul", { class: "boxed" }, rows, ui.row({ title: L("veilleur.pace.today.total"), suffix: h("b", { class: "num" }, `${complete ? "" : "≥ "}${money(total)}`) })) : h("p", { class: "caption vl-empty" }, L("veilleur.pace.today.none")) }),
        h("p", { class: "caption" }, L("veilleur.pace.estimate")),
      );
    }
    async function refreshPace() {
      const pacing = await auto.pacing();
      S.limits = pacing.limits || [];
      S.status = await auto.status();
      S.fetchedAt = Date.now();
      drawPace();
      drawHeart();
    }

    // ---- chat ---------------------------------------------------------------------------------------------
    S.status = await auto.status();
    S.fetchedAt = Date.now();
    const space = S.status.dispatcher?.space || treeData.general || null;
    const thread = space ? createThread({ ctx, L, space }) : null;
    const chatPane = h("section", { class: "vl-chat", "aria-label": L("veilleur.tab.chat") },
      thread ? thread.el : ui.statusPage({ icon: "chat", title: L("veilleur.chat.none.title"), text: L("veilleur.chat.none.text"), compact: true }));

    // ---- layout: chat beside the panel on a wide screen, three tabs when narrow ----------------------------
    const panelBody = h("div", { class: "vl-panel-body", id: "vl-panel", role: "tabpanel", tabindex: "0" }, goalsBody, paceBody);
    const narrow = matchMedia("(max-width: 980px)");
    const strip = ui.tabs({
      label: L("veilleur.tabs"),
      items: [
        { id: "chat", label: L("veilleur.tab.chat"), icon: "chat" },
        { id: "goals", label: L("veilleur.tab.goals"), icon: "todo" },
        { id: "pace", label: L("veilleur.tab.pace"), icon: "clock" },
      ],
      selected: S.tab,
      panelId: "vl-panel",
      onSelect: (id) => show(id),
    });
    const panel = h("aside", { class: "vl-panel", "aria-label": L("veilleur.tabs") }, h("div", { class: "itabs" }, strip.el), panelBody);
    const layout = h("div", { class: "vl-layout" }, chatPane, panel);
    root.replaceChildren(top, bannerSlot, layout);

    function show(tab) {
      if (tab === "chat" && !narrow.matches) tab = "goals";
      S.tab = tab;
      strip.select(tab);
      panelBody.setAttribute("aria-labelledby", strip.tabId(tab));
      root.dataset.tab = tab;
      goalsBody.hidden = tab !== "goals";
      paceBody.hidden = tab !== "pace";
      panelBody.hidden = tab === "chat";
      // The chat needs the height: a tall header scrolls away when the chat is chosen.
      if (tab === "chat") root.scrollTop = root.scrollHeight;
      const hash = tab === "pace" ? "#/veilleur/pace" : "#/veilleur";
      if (location.hash !== hash && (ctx.route.rest?.[0] === "pace" || tab === "pace")) history.replaceState(null, "", hash);
    }
    root.dataset.narrow = String(narrow.matches);
    const onNarrow = () => {
      root.dataset.narrow = String(narrow.matches);
      for (const item of strip.el.querySelectorAll("[data-tab=chat]")) item.hidden = !narrow.matches;
      show(S.tab);
    };
    narrow.addEventListener("change", onNarrow, { signal: ctx.signal });
    for (const item of strip.el.querySelectorAll("[data-tab=chat]")) item.hidden = !narrow.matches;

    try {
      const [, pacing] = await Promise.all([loadGoals(), auto.pacing()]);
      S.limits = pacing.limits || [];
    } catch (error) {
      if (error?.name === "AbortError") return undefined;
      goalsBody.replaceChildren(ui.statusPage({ icon: error.offline ? "offline" : "warn", title: L("tree.error.title"), text: whyFailed(error, L("tree.error.text"), L("err.failed")), compact: true }));
    }
    drawPace();
    drawHeart();
    show(S.tab === "chat" && !narrow.matches ? "goals" : S.tab);

    // ---- live updates -------------------------------------------------------------------------------------
    const poll = setInterval(async () => {
      if (document.hidden) return;
      try {
        S.status = await auto.status();
        S.fetchedAt = Date.now();
        drawHeart();
        if (!paceBody.contains(document.activeElement)) drawPace();
      } catch {
        /* the next poll tries again */
      }
    }, POLL_MS);
    const goalsPoll = setInterval(() => {
      if (!document.hidden) loadGoals().catch(() => {});
    }, POLL_MS * 3);
    const clock = setInterval(drawHeart, 1000);
    return () => {
      clearInterval(poll);
      clearInterval(goalsPoll);
      clearInterval(clock);
      thread?.destroy();
    };
  },
};
