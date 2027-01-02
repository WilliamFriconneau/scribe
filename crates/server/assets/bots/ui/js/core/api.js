// SPDX-License-Identifier: AGPL-3.0-only
// Client of the bots API (`/api/bots/v1/`, contract in docs/bots-api-draft.md).
//
// Same-origin cookie session or bearer token (local single-user install). Writes carry
// the CSRF token returned by `session()`. Every failure is an `ApiError`; `status` 0 means
// the server could not be reached. Tab modules call `ctx.api`; anything not wrapped below
// is reachable with `ctx.api.get(path)` and `ctx.api.post(path, body)` (paths relative to the API base).

import { isPassing } from "./errors.js";

export const TOKEN_KEY = "scribe.bots.token";

export class ApiError extends Error {
  constructor(status, code, message, extra = {}) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
    Object.assign(this, extra);
  }
  get offline() {
    return this.status === 0;
  }
  get unauthenticated() {
    return this.status === 401;
  }
}

/**
 * A local install can hand a token over in the URL fragment (`#token=...`). Move it to
 * session storage and remove it from the address bar. Returns the token in use, or null.
 */
export function consumeFragmentToken(win) {
  try {
    const fragment = new URLSearchParams(win.location.hash.replace(/^#/, ""));
    if (fragment.has("token")) {
      win.sessionStorage.setItem(TOKEN_KEY, fragment.get("token"));
      fragment.delete("token");
      const rest = fragment.toString();
      win.history.replaceState(null, "", win.location.pathname + win.location.search + (rest ? `#${rest}` : ""));
    }
    return win.sessionStorage.getItem(TOKEN_KEY);
  } catch {
    return null;
  }
}

const enc = encodeURIComponent;
const folderPath = (id) => `spaces/${enc(id)}`;

export function createApi({ base, fetchImpl = (...args) => fetch(...args), bearer: initialBearer = null, describe } = {}) {
  let reachable = true;
  // The chat header must not say "ready" while requests do not reach the server.
  const reach = (now) => {
    if (now === reachable) return;
    reachable = now;
    globalThis.document?.dispatchEvent(new CustomEvent("scribe:reach", { detail: now }));
  };
  const failure = (error) => {
    // The chat header must not say "ready" over a screen that says the server is busy.
    if (isPassing(error)) globalThis.document?.dispatchEvent(new Event("scribe:busy"));
    const text = describe?.(error);
    if (text) {
      error.serverMessage = error.message;
      error.message = text;
    }
    return error;
  };
  let bearer = initialBearer;
  let csrf = null;
  const root = new URL(base || "/api/bots/v1/", globalThis.document?.baseURI || "http://localhost/");

  async function request(method, path, body, { signal } = {}) {
    const headers = { Accept: "application/json" };
    if (bearer) headers.Authorization = `Bearer ${bearer}`;
    if (body !== undefined) headers["Content-Type"] = "application/json";
    if (csrf && method !== "GET") headers["X-CSRF-Token"] = csrf;
    let response;
    try {
      response = await fetchImpl(new URL(path, root), {
        method,
        headers,
        credentials: "same-origin",
        signal,
        body: body === undefined ? undefined : JSON.stringify(body),
      });
    } catch (error) {
      if (error?.name === "AbortError") throw error;
      reach(false);
      throw failure(new ApiError(0, "offline", "The server cannot be reached."));
    }
    reach(response.status !== 502 && response.status !== 504);
    let data = null;
    try {
      data = await response.json();
    } catch {
      data = null;
    }
    if (!response.ok) {
      const detail = (data && data.error) || {};
      throw failure(new ApiError(response.status, detail.code || `http_${response.status}`, detail.message || response.statusText, {
        field: detail.field,
        auth: data && data.auth,
        detail,
      }));
    }
    // A write that may change the engine of a folder is announced, for the chat header.
    if (method !== "GET" && /\/binding(\/clear)?$|^harness\/(bind$|folders\/)/.test(path)) {
      globalThis.document?.dispatchEvent(new Event("scribe:engine"));
    }
    return data;
  }

  return {
    get: (path, options) => request("GET", path, undefined, options),
    post: (path, body = {}, options) => request("POST", path, body, options),
    put: (path, body = {}, options) => request("PUT", path, body, options),
    patch: (path, body = {}, options) => request("PATCH", path, body, options),
    del: (path, options) => request("DELETE", path, undefined, options),
    setToken(value) {
      bearer = value || null;
    },
    /** Loads the identity and the CSRF token; call once before any write. */
    async session(options) {
      const data = await request("GET", "session", undefined, options);
      csrf = data.csrf || null;
      return data;
    },
    /** `{ tree: [node], general }` with node `{ id, label, has_bot, provider, model, tickets_open, children }`. */
    tree: (options) => request("GET", "tree", undefined, options),
    former: (id, options) => request("GET", `${folderPath(id)}/former`, undefined, options),
    config: (id, options) => request("GET", `${folderPath(id)}/config`, undefined, options),
    messages: (id, before, options) =>
      request("GET", `${folderPath(id)}/messages${before ? `?before=${enc(before)}` : ""}`, undefined, options),
    tickets: (id, includeDone = false, options) =>
      request("GET", `${folderPath(id)}/tickets${includeDone ? "?include_done=1" : ""}`, undefined, options),
    laws: (id, options) => request("GET", `${folderPath(id)}/laws`, undefined, options),
    providers: (options) => request("GET", "providers", undefined, options),
  };
}
