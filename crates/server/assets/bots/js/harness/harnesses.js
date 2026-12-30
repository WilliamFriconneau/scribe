// SPDX-License-Identifier: AGPL-3.0-only
// The harness cards: status, install or update (with the confirmation panel),
// rollback and removal of old versions, and programs already on the machine.

import { append, h } from "../dom.js";
import { H } from "./client.js";
import { installPanel } from "./install.js";
import { fromApi } from "./errors.js";
import { t } from "./i18n.js";
import { badge, button, bytes, day, note } from "./ui.js";

export function statusBadge(def, detected) {
  if (def.running_job) return badge("info", t("harness.installing"));
  if (def.current && def.current_ready) return badge("ok", t("harness.installed", { version: def.current }));
  if (def.current) return badge("bad", t("harness.broken"));
  if (detected && detected.found) return badge("warn", t("harness.found_elsewhere"));
  return badge("muted", t("harness.not_installed"));
}

export function detectedLine(detected) {
  if (!detected || !detected.found) return null;
  return h("p", { class: "hm-muted" }, t("harness.detected", { version: detected.version || t("harness.version_unknown") }), " ", h("code", { text: detected.path }), detected.error ? h("span", { class: "hm-bad-text", text: ` ${t("harness.detected_error", { error: detected.error })}` }) : null);
}

export function harnessCard(def, ctx) {
  const detected = ctx.detected && ctx.detected.find((d) => d.id === def.id);
  const body = h("div", { class: "hm-card-body" });
  const panel = h("div", { class: "hm-card-panel" });
  const actions = h("div", { class: "hm-actions" });
  const reload = () => ctx.reload();

  const openInstall = (version) => {
    panel.replaceChildren(installPanel(def, { version, onDone: () => reload() }));
    panel.scrollIntoView({ block: "nearest" });
  };

  const eligible = def.versions.filter((v) => v.eligible && !v.installed);
  if (!def.current) {
    actions.append(button(t("harness.install", { name: def.name }), () => openInstall(null), { primary: true, disabled: !ctx.platform || !!def.running_job }));
  } else if (def.update_available && def.newest_eligible) {
    actions.append(button(t("harness.update", { version: def.newest_eligible }), () => openInstall(def.newest_eligible), { primary: true }));
  }
  if (def.current && eligible.length && !def.update_available) {
    actions.append(button(t("harness.install_other"), () => openInstall(eligible[0].version), { small: true }));
  }
  if (def.previous) {
    actions.append(
      button(t("harness.rollback", { version: def.previous }), async () => {
        try {
          await H.rollback(def.id);
          reload();
        } catch (error) {
          const e = fromApi(error);
          panel.replaceChildren(note("bad", h("strong", { text: e.title }), e.detail ? h("p", { class: "hm-detail", text: e.detail }) : null));
        }
      }, { small: true }),
    );
  }
  const old = def.installed.filter((v) => v !== def.current && v !== def.previous);
  for (const version of old) {
    actions.append(button(t("harness.remove", { version }), async () => {
      try {
        await H.removeVersion(def.id, version);
        reload();
      } catch (error) {
        panel.replaceChildren(note("bad", fromApi(error).title));
      }
    }, { small: true, danger: true }));
  }

  const versions = def.versions.map((v) =>
    h("li", {}, h("code", { text: v.version }), " ", v.installed ? badge("ok", t("harness.v_installed")) : null, v.tested ? badge("muted", t("harness.v_tested")) : null, !v.eligible ? badge("warn", t("harness.v_young", { days: def.min_age_days || 14 })) : null, " ", h("span", { class: "hm-muted", text: `${day(v.published_at)} · ${bytes(v.size_bytes)}` })),
  );
  append(body, [
    h("div", { class: "hm-card-head" }, h("h3", { text: def.name }), statusBadge(def, detected), def.update_available ? badge("info", t("harness.update_notice", { version: def.newest_eligible })) : null),
    h("p", { text: def.summary }),
    def.needs_node ? h("p", { class: "hm-muted", text: def.node_ok === false ? t("harness.node_bad", { range: def.needs_node }) : t("harness.node_needed", { range: def.needs_node }) }) : null,
    detectedLine(detected),
    h("ul", { class: "hm-versions" }, versions),
    h("p", { class: "hm-muted" }, h("a", { href: def.repository, target: "_blank", rel: "noopener noreferrer", text: def.repository }), " · ", def.license),
    actions,
    panel,
  ]);
  if (def.running_job) {
    // An installation started before this page was opened: show where it is.
    panel.replaceChildren(h("p", { class: "hm-muted", text: t("harness.job_running") }));
  }
  return h("article", { class: "hm-card", "data-harness": def.id }, body);
}
