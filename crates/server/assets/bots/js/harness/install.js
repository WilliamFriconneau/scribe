// SPDX-License-Identifier: AGPL-3.0-only
// The install panel: show exactly what will be downloaded, ask for confirmation,
// then follow the job (progress, log, cancel). Used by the harness cards and the wizard.

import { h } from "../dom.js";
import { H, poll } from "./client.js";
import { fromApi, explain } from "./errors.js";
import { t } from "./i18n.js";
import { badge, button, bytes, copyButton, day, details, note, progress } from "./ui.js";

function fact(label, ...value) {
  return h("div", { class: "hm-fact" }, h("dt", { text: label }), h("dd", {}, ...value));
}

function planView(plan) {
  return h(
    "div",
    { class: "hm-plan" },
    h("h4", { text: t("plan.title", { name: plan.name, version: plan.version }) }),
    h(
      "dl",
      { class: "hm-facts" },
      fact(t("plan.version"), h("code", { text: plan.version })),
      fact(t("plan.published"), `${day(plan.published_at)} (${t("plan.age", { days: plan.age_days })})`),
      fact(t("plan.license"), plan.license),
      fact(t("plan.size"), bytes(plan.download_bytes)),
      fact(t("plan.source"), h("a", { href: plan.repository, rel: "noopener noreferrer", target: "_blank", text: plan.repository })),
      fact(t("plan.destination"), h("code", { text: plan.destination })),
      fact(t("plan.integrity"), h("code", { class: "hm-hash", text: plan.root_integrity }), copyButton(plan.root_integrity)),
    ),
    h("h5", { text: t("plan.steps") }),
    h("ol", { class: "hm-steps" }, plan.steps.map((s) => h("li", { text: s }))),
    details(
      t("plan.packages", { count: plan.packages.length }),
      h(
        "ul",
        { class: "hm-packages" },
        plan.packages.map((p) => h("li", {}, h("strong", { text: `${p.name} ${p.version}` }), " ", h("code", { class: "hm-url", text: p.url }), " ", h("code", { class: "hm-hash", text: p.integrity }))),
      ),
    ),
    plan.needs_node
      ? plan.node_ok === false
        ? note("bad", t("plan.node_missing", { range: plan.needs_node, found: plan.node || t("plan.node_none") }))
        : note("ok", t("plan.node_ok", { range: plan.needs_node, found: plan.node }))
      : null,
  );
}

function jobView(job, onCancel) {
  const running = job.status === "running";
  const stage = t(`install.stage.${job.stage}`);
  const out = h("div", { class: "hm-job", "data-status": job.status });
  out.append(h("p", { class: "hm-job-head" }, badge(running ? "info" : job.status === "done" ? "ok" : job.status === "cancelled" ? "muted" : "bad", t(`install.status.${job.status}`)), " ", running ? `${stage} (${job.package_index}/${job.package_total})` : ""));
  if (running || job.status === "done") out.append(progress(job.status === "done" ? job.total_bytes : job.done_bytes, job.total_bytes));
  if (job.error) {
    const e = explain(job.error.code, job.error.message);
    out.append(note("bad", h("strong", { text: e.title }), e.hint ? h("p", { text: e.hint }) : null, e.detail ? h("p", { class: "hm-detail", text: e.detail }) : null));
  }
  out.append(details(t("install.log"), h("pre", { class: "hm-log", text: job.log.join("\n") })));
  if (running) out.append(button(t("install.cancel"), onCancel, { small: true }));
  return out;
}

/** installPanel(def, { version, onDone }) -> element. */
export function installPanel(def, { version, onDone }) {
  const root = h("section", { class: "hm-install", "aria-label": t("install.title", { name: def.name }) });
  let stopPolling = () => {};
  const showError = (error) => {
    const e = fromApi(error);
    root.append(note("bad", h("strong", { text: e.title }), e.hint ? h("p", { text: e.hint }) : null, e.detail ? h("p", { class: "hm-detail", text: e.detail }) : null));
  };

  const follow = (jobId) => {
    const slot = h("div", {});
    root.replaceChildren(slot);
    stopPolling = poll(
      () => H.job(jobId),
      (data, err) => {
        if (err) return slot.replaceChildren(note("bad", fromApi(err).title));
        const job = data.job;
        slot.replaceChildren(
          jobView(job, async () => {
            try {
              await H.cancelJob(job.id);
            } catch (e) {
              showError(e);
            }
          }),
        );
        if (job.status !== "running") {
          if (job.status === "done") slot.append(button(t("install.continue"), () => onDone(job), { primary: true }));
          else slot.append(button(t("install.retry"), () => start(), { small: true }));
        }
      },
      (data) => data.job.status !== "running",
    );
  };

  async function start() {
    stopPolling();
    root.replaceChildren(h("p", { class: "hm-muted", text: t("common.loading") }));
    let plan;
    try {
      plan = (await H.plan(def.id, version)).plan;
    } catch (error) {
      root.replaceChildren();
      if (error && error.code === "already_installed") return onDone(null);
      return showError(error);
    }
    const confirm = h("input", { type: "checkbox" });
    const go = h("button", { type: "button", class: "hm-btn hm-primary", disabled: true, text: t("plan.install", { size: bytes(plan.download_bytes) }) });
    confirm.addEventListener("change", () => (go.disabled = !confirm.checked || plan.node_ok === false));
    go.addEventListener("click", async () => {
      go.disabled = true;
      try {
        const data = await H.install(def.id, { version: plan.version, plan_id: plan.plan_id, confirm: true });
        follow(data.job.id);
      } catch (error) {
        go.disabled = false;
        showError(error);
      }
    });
    root.replaceChildren(
      planView(plan),
      h("label", { class: "hm-check" }, confirm, h("span", { text: t("plan.confirm") })),
      h("div", { class: "hm-actions" }, go),
    );
  }

  start();
  const observer = new MutationObserver(() => {
    if (!root.isConnected) {
      stopPolling();
      observer.disconnect();
    }
  });
  queueMicrotask(() => root.isConnected && observer.observe(document.body, { childList: true, subtree: true }));
  return root;
}
