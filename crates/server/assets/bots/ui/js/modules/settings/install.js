// SPDX-License-Identifier: AGPL-3.0-only
// Install flow of a harness: the plan first (exact version, fingerprints, every package with its
// address and integrity, the steps in order), an explicit confirmation that quotes the plan id,
// then the job with progress, log and cancel. Nothing is downloaded before the confirmation.

import { explain, harnessApi, poll } from "../harness/data.js";

const kib = (n) => (n >= 1048576 ? `${(n / 1048576).toFixed(1)} MiB` : `${Math.max(1, Math.round(n / 1024))} KiB`);

export function openInstall(ctx, S, def, { version, onDone }) {
  const { ui } = ctx;
  const { h, button, banner, openDialog } = ui;
  const api = harnessApi(ctx.api);
  /** A publication date as the server gives it (a date text), in the page language. */
  const dayOf = (value) => {
    const date = new Date(value);
    return Number.isNaN(date.getTime()) ? "" : ctx.i18n.date(date);
  };
  const body = h("div", { class: "set-install" });
  const foot = h("div", { class: "conn-wizard-foot" });
  const dialog = openDialog({ title: S("install.title", { name: def.name }), wide: true, body, footer: foot });
  let stop = () => {};
  dialog.closed.then(() => stop());

  const fact = (label, ...value) => h("div", null, h("dt", null, label), h("dd", null, ...value));
  const problem = (error) => {
    const e = explain(S, error);
    return banner({ kind: "danger", inline: true, text: [e.title, e.hint, e.detail].filter(Boolean).join(" ") });
  };
  const cancel = () => button({ label: ctx.t("a.close"), onClick: () => dialog.close() });

  async function start() {
    body.replaceChildren(h("p", { class: "conn-note" }, S("common.loading")));
    foot.replaceChildren(cancel());
    let plan;
    try {
      plan = (await api.plan(def.id, version)).plan;
    } catch (error) {
      if (error?.code === "already_installed") {
        dialog.close();
        return onDone();
      }
      body.replaceChildren(problem(error));
      return;
    }
    const nodeBad = plan.node_ok === false;
    const confirm = h("input", { type: "checkbox", id: "set-install-confirm" });
    const go = button({ label: S("plan.install", { size: kib(plan.download_bytes) }), variant: "suggested", disabled: true });
    confirm.addEventListener("change", () => { go.disabled = !confirm.checked || nodeBad; });
    go.addEventListener("click", async () => {
      go.disabled = true;
      try {
        const data = await api.install(def.id, { version: plan.version, plan_id: plan.plan_id, confirm: true });
        follow(data.job.id);
      } catch (error) {
        go.disabled = false;
        body.prepend(problem(error));
      }
    });
    body.replaceChildren(...[
      h("h3", { class: "set-h" }, S("plan.title", { name: plan.name, version: plan.version })),
      h("dl", { class: "conn-facts" },
        fact(S("plan.version"), h("code", null, plan.version)),
        fact(S("plan.published"), `${dayOf(plan.published_at)} (${S("plan.age", { days: plan.age_days })})`),
        fact(S("plan.license"), plan.license),
        fact(S("plan.size"), kib(plan.download_bytes)),
        fact(S("plan.source"), h("a", { href: plan.repository, target: "_blank", rel: "noopener noreferrer" }, plan.repository)),
        fact(S("plan.destination"), h("code", { class: "set-wrap" }, plan.destination)),
        fact(S("plan.integrity"), h("code", { class: "set-wrap set-hash" }, plan.root_integrity))),
      h("h4", null, S("plan.steps")),
      h("ol", { class: "set-steps" }, plan.steps.map((step) => h("li", null, step))),
      h("details", { class: "set-details" }, h("summary", null, S("plan.packages", { count: plan.packages.length })),
        h("ul", { class: "set-packages" }, plan.packages.map((p) => h("li", null, h("strong", null, `${p.name} ${p.version}`), h("code", { class: "set-wrap" }, p.url), h("code", { class: "set-wrap set-hash" }, p.integrity))))),
      plan.needs_node ? banner({ kind: nodeBad ? "danger" : "info", inline: true, text: nodeBad ? S("plan.node_missing", { range: plan.needs_node, found: plan.node || S("plan.node_none") }) : S("plan.node_ok", { range: plan.needs_node, found: plan.node }) }) : null,
      h("label", { class: "cfg-inline", for: "set-install-confirm" }, confirm, h("span", null, S("plan.confirm")))].filter(Boolean));
    foot.replaceChildren(cancel(), go);
  }

  function follow(jobId) {
    const slot = h("div", { "aria-live": "polite" });
    body.replaceChildren(slot);
    foot.replaceChildren();
    stop = poll(() => api.job(jobId, { signal: ctx.signal }), (data, error) => {
      if (error) return slot.replaceChildren(problem(error));
      const job = data.job;
      const running = job.status === "running";
      const total = job.total_bytes || 0;
      const pct = total ? Math.min(100, Math.round(((job.status === "done" ? total : job.done_bytes) / total) * 100)) : 0;
      slot.replaceChildren(
        h("p", { class: "set-jobhead" }, S(`install.status.${job.status}`), running ? ` · ${S(`install.stage.${job.stage}`)} (${job.package_index}/${job.package_total})` : ""),
        h("div", { class: "set-progress", role: "progressbar", "aria-label": S("install.progress"), "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": String(pct) }, h("span", { style: { width: `${pct}%` } })),
        ...(job.error ? [problem({ code: job.error.code, message: job.error.message })] : []),
        h("details", { class: "set-details" }, h("summary", null, S("install.log")), h("pre", { class: "set-log" }, job.log.join("\n"))));
      const buttons = [];
      if (running) buttons.push(button({ label: S("install.cancel"), onClick: () => api.cancelJob(job.id).catch(() => {}) }));
      else if (job.status === "done") buttons.push(button({ label: S("install.continue"), variant: "suggested", onClick: () => { dialog.close(); onDone(); } }));
      else buttons.push(cancel(), button({ label: S("install.retry"), onClick: () => { stop(); start(); } }));
      foot.replaceChildren(...buttons);
    }, (data) => data.job.status !== "running", { signal: ctx.signal });
  }

  start();
}
