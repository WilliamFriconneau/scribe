// SPDX-License-Identifier: AGPL-3.0-only
// Data of the harness manager for the interface: one place that knows the routes
// (`/api/bots/v1/harness/...`, `providers`), and the sentences of the server's own table
// (`harness/strings`, French and English) that the manager already ships.

const enc = encodeURIComponent;

// The server's table is shared with the previous interface; here a "harness" is a bot program.
const PLAIN = {
  fr: {
    "account.for": "Pour le programme",
    "harness.job_running": "Une installation de ce programme est déjà en cours. Rechargez la page dans un instant.",
    "bind.effort_none": "Ce programme ne propose pas de niveaux fixes.",
    "err.not_installed": "Ce programme n’est pas installé.",
    "err.not_configured": "Le dossier des programmes de bot n’est pas configuré.",
    "err.not_configured.hint": "La personne qui administre le serveur doit le définir, puis redémarrer Scribe.",
    "err.version_refused.hint": "Installez la version testée depuis la liste des programmes de bot.",
    "err.executable_unavailable.hint": "Réinstallez-le depuis la liste des programmes de bot.",
    "err.disk_space.hint": "Libérez de l’espace dans le dossier des programmes de bot.",
  },
  en: {
    "account.for": "For the program",
    "harness.job_running": "An installation of this program is already running. Reload the page in a moment.",
    "bind.effort_none": "This program offers no fixed levels.",
    "err.not_installed": "This program is not installed.",
    "err.not_configured": "The folder of the bot programs is not configured.",
    "err.not_configured.hint": "The person who runs the server has to set it, then restart Scribe.",
    "err.version_refused.hint": "Install the tested version from the list of bot programs.",
    "err.executable_unavailable.hint": "Install it again from the list of bot programs.",
    "err.disk_space.hint": "Free some space in the folder of the bot programs.",
  },
};

/** Translator over the server's harness table. `S("key", { name })`; a missing key shows itself. */
export async function loadServerStrings(api, lang, options) {
  let table = {};
  try {
    const data = await api.get(`harness/strings?lang=${enc(lang)}`, options);
    table = { ...data.strings, ...PLAIN[lang] };
  } catch (error) {
    if (error?.name === "AbortError") throw error;
  }
  const S = (key, vars) => {
    const raw = Object.prototype.hasOwnProperty.call(table, key) ? table[key] : key;
    return vars ? raw.replace(/\{(\w+)\}/g, (_, name) => (vars[name] === undefined || vars[name] === null ? "" : String(vars[name]))) : raw;
  };
  S.has = (key) => Object.prototype.hasOwnProperty.call(table, key);
  return S;
}

/** A failure in words: `{ title, hint, detail }` from the server's `err.*` sentences. */
export function explain(S, error) {
  if (error?.offline) return { title: S("err.offline"), hint: "", detail: "" };
  const code = error?.code;
  const known = code && S.has(`err.${code}`);
  // A message already translated says it all: never add the server's English next to it.
  if (error?.serverMessage !== undefined) {
    const title = known && error.status !== 503 ? S(`err.${code}`) : error.message;
    return { title, hint: known && S.has(`err.${code}.hint`) ? S(`err.${code}.hint`) : "", detail: "" };
  }
  return {
    title: known ? S(`err.${code}`) : S("err.unknown"),
    hint: known && S.has(`err.${code}.hint`) ? S(`err.${code}.hint`) : "",
    detail: typeof error?.message === "string" ? error.message.slice(0, 400) : "",
  };
}

export const harnessApi = (api) => ({
  overview: (o) => api.get("harness/overview", o),
  folders: (o) => api.get("harness/folders", o).then((data) => normalizeFolders(data.folders)),
  setFolder: (id, body) => api.put(`harness/folders/${enc(id)}`, body),
  models: (harness, account, o) => api.get(`harness/models?harness=${enc(harness)}${account ? `&account=${enc(account)}` : ""}`, o),
  testProvider: (id) => api.post(`providers/${enc(id)}/test`, {}),
  deleteProvider: (id) => api.del(`providers/${enc(id)}`),
  bind: (body) => api.post("harness/bind", body),
  detect: () => api.post("harness/detect", {}),
  plan: (id, version) => api.get(`harness/catalogue/${enc(id)}/plan${version ? `?version=${enc(version)}` : ""}`),
  install: (id, body) => api.post(`harness/catalogue/${enc(id)}/install`, body),
  job: (id, o) => api.get(`harness/jobs/${enc(id)}`, o),
  cancelJob: (id) => api.post(`harness/jobs/${enc(id)}/cancel`, {}),
  rollback: (id) => api.post(`harness/catalogue/${enc(id)}/rollback`, {}),
  removeVersion: (id, version) => api.del(`harness/catalogue/${enc(id)}/versions/${enc(version)}`),
  putKey: (body) => api.post("harness/accounts/api-key", body),
  importPi: (body) => api.post("harness/accounts/import-pi", body),
  deleteAccount: (id) => api.del(`harness/accounts/${enc(id)}`),
  loginStart: (body) => api.post("harness/accounts/login", body),
  login: (id, o) => api.get(`harness/logins/${enc(id)}`, o),
  loginCode: (id, code) => api.post(`harness/logins/${enc(id)}/code`, { code }),
  loginCancel: (id) => api.post(`harness/logins/${enc(id)}/cancel`, {}),
  legacy: () => api.get("harness/legacy-import"),
  legacyRun: (body) => api.post("harness/legacy-import/run", body),
});

/** The provider rows of the overview with their harness and account resolved. */
export function describeProviders(overview) {
  const harnessOf = (kind) => (overview.harnesses || []).find((entry) => entry.kind === kind);
  return (overview.providers || []).map((row) => {
    const accountId = row.credential_ref ? row.credential_ref.split("/").pop() : null;
    const account = (overview.accounts || []).find((entry) => entry.id === accountId) || null;
    return { ...row, harness: harnessOf(row.kind) || null, account };
  });
}

/**
 * One answer for "does this provider work", used by every screen (chat header, Connections, Config,
 * Settings). It fails only when the server says so: a missing program, or credential files that a
 * provider of this kind needs and does not have. `credentials_present: null` means that this kind of
 * provider has no credential files to check, which is not a failure.
 * Returns "disabled", "error" or "connected".
 */
export function providerHealth(row) {
  if (!row) return "connected";
  if (row.enabled === false) return "disabled";
  if (row.executable_present === false || row.credentials_present === false) return "error";
  return "connected";
}

/** Poll `load` until `done(value)`; returns a stop function. Errors go to `onValue(null, error)`. */
export function poll(load, onValue, done, { every = 800, signal } = {}) {
  let stopped = false;
  let timer = 0;
  const tick = async () => {
    if (stopped || signal?.aborted) return;
    try {
      const value = await load();
      if (stopped) return;
      onValue(value);
      if (done(value)) return;
    } catch (error) {
      if (stopped || error?.name === "AbortError") return;
      onValue(null, error);
    }
    if (!stopped) timer = setTimeout(tick, every);
  };
  tick();
  return () => {
    stopped = true;
    clearTimeout(timer);
  };
}

/** A short id for a new account: letters, digits and dashes, unique among `taken`. */
export function slugId(label, taken = []) {
  const base = String(label).toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 30) || "account";
  let id = base;
  for (let n = 2; taken.includes(id); n += 1) id = `${base}-${n}`;
  return id;
}

/** Folders as the API returns them, with the built-in `demo` provider counted as "not set". */
export function normalizeFolders(list) {
  return (list || []).map((folder) => ({ ...folder, own: { ...folder.own, provider: folder.own?.provider === "demo" ? null : folder.own?.provider ?? null } }));
}

/** A module mount that ends quietly when the person leaves before it finished loading. */
export const quietAbort = (mount) => async (container, ctx) => {
  try {
    return await mount(container, ctx);
  } catch (error) {
    if (error?.name === "AbortError") return undefined;
    throw error;
  }
};
