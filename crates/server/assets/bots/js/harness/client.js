// SPDX-License-Identifier: AGPL-3.0-only
// Calls of the harness API. Secrets are only ever sent (key forms, uploads), never read back.

import { apiRequest as request } from "../api.js";

const enc = encodeURIComponent;

export const H = {
  request,
  overview: () => request("GET", "harness/overview"),
  detect: () => request("POST", "harness/detect", {}),
  plan: (id, version) => request("GET", `harness/catalogue/${enc(id)}/plan${version ? `?version=${enc(version)}` : ""}`),
  install: (id, body) => request("POST", `harness/catalogue/${enc(id)}/install`, body),
  job: (id) => request("GET", `harness/jobs/${enc(id)}`),
  cancelJob: (id) => request("POST", `harness/jobs/${enc(id)}/cancel`, {}),
  activate: (id, version) => request("POST", `harness/catalogue/${enc(id)}/activate`, { version }),
  rollback: (id) => request("POST", `harness/catalogue/${enc(id)}/rollback`, {}),
  removeVersion: (id, version) => request("DELETE", `harness/catalogue/${enc(id)}/versions/${enc(version)}`),
  putKey: (body) => request("POST", "harness/accounts/api-key", body),
  importPi: (body) => request("POST", "harness/accounts/import-pi", body),
  deleteAccount: (id) => request("DELETE", `harness/accounts/${enc(id)}`),
  loginStart: (body) => request("POST", "harness/accounts/login", body),
  login: (id) => request("GET", `harness/logins/${enc(id)}`),
  loginCode: (id, code) => request("POST", `harness/logins/${enc(id)}/code`, { code }),
  loginCancel: (id) => request("POST", `harness/logins/${enc(id)}/cancel`, {}),
  models: (harness, account) => request("GET", `harness/models?harness=${enc(harness)}${account ? `&account=${enc(account)}` : ""}`),
  bind: (body) => request("POST", "harness/bind", body),
  folders: () => request("GET", "harness/folders"),
  setFolder: (space, body) => request("PUT", `harness/folders/${enc(space)}`, body),
  testProvider: (id) => request("POST", `providers/${enc(id)}/test`, {}),
  deleteProvider: (id) => request("DELETE", `providers/${enc(id)}`),
};

/** Poll until `done(value)` is true. Returns a function that stops the polling. */
export function poll(load, onValue, done, every = 800) {
  let stopped = false;
  const tick = async () => {
    if (stopped) return;
    try {
      const value = await load();
      if (stopped) return;
      onValue(value);
      if (done(value)) return;
    } catch (error) {
      if (!stopped) onValue(null, error);
    }
    if (!stopped) setTimeout(tick, every);
  };
  tick();
  return () => {
    stopped = true;
  };
}
