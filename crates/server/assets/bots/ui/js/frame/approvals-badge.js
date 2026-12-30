// SPDX-License-Identifier: AGPL-3.0-only
// Keeps the count of approvals waiting for the owner up to date for the navigation badge: once at
// start, then every minute while the tab is visible, and when the tab comes back to the front.
// The approvals page itself pushes exact counts through `ctx.setBadge`.

export function watchApprovals({ api, onCount, intervalMs = 60000, doc = document, timers = globalThis }) {
  let timer = 0;
  let stopped = false;
  let last = 0;
  async function refresh(force = true) {
    if (stopped) return;
    // Route changes ask often: answer from the last fetch when it is fresh.
    if (!force && Date.now() - last < 8000) return;
    last = Date.now();
    try {
      const data = await api.get("approvals");
      if (!stopped) onCount(Array.isArray(data?.approvals) ? data.approvals.length : 0);
    } catch {
      /* the badge is a convenience: keep the last count */
    }
  }
  const tick = () => {
    if (doc.visibilityState === "visible") refresh();
    timer = timers.setTimeout(tick, intervalMs);
  };
  const onVisible = () => doc.visibilityState === "visible" && refresh();
  doc.addEventListener("visibilitychange", onVisible);
  timer = timers.setTimeout(tick, intervalMs);
  refresh();
  return {
    refresh,
    stop() {
      stopped = true;
      timers.clearTimeout(timer);
      doc.removeEventListener("visibilitychange", onVisible);
    },
  };
}
