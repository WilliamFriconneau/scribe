// SPDX-License-Identifier: AGPL-3.0-only
// Failures in clear words. Every code the API or a provider test can return has a
// sentence and, where there is one, the next thing to do.

import { t } from "./i18n.js";

const KNOWN = new Set([
  "credential_missing", "credentials_missing", "unauthenticated", "over_budget", "sandbox_unavailable", "version_refused",
  "model_unavailable", "executable_unavailable", "native_memory", "timeout", "provider_error", "integrity_mismatch",
  "download_failed", "disk_space", "node_missing", "not_installed", "too_young", "plan_changed", "busy", "bad_archive",
  "probe_failed", "unsupported_platform", "not_configured", "providers_home_unset", "offline", "in_use", "invalid",
  "no_executable", "bad_source", "too_large", "already_installed", "login_failed", "invalid_code", "not_running", "exists",
]);

/** { title, hint, detail } for a code and the server's own message (shown as detail, never trusted as markup). */
export function explain(code, message) {
  const known = KNOWN.has(code);
  return {
    title: t(known ? `err.${code}` : "err.unknown"),
    hint: known && hasHint(code) ? t(`err.${code}.hint`) : "",
    detail: typeof message === "string" ? message.slice(0, 400) : "",
  };
}

const HINTS = new Set([
  "credential_missing", "credentials_missing", "unauthenticated", "over_budget", "sandbox_unavailable", "version_refused",
  "model_unavailable", "executable_unavailable", "integrity_mismatch", "download_failed", "disk_space", "node_missing",
  "probe_failed", "not_configured", "providers_home_unset", "timeout",
]);
const hasHint = (code) => HINTS.has(code);

export function fromApi(error) {
  if (error && error.offline) return explain("offline", "");
  return explain(error && error.code, error && error.message);
}
