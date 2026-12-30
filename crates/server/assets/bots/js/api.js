// SPDX-License-Identifier: AGPL-3.0-only
// Client of the bots API (draft, see docs/bots-api-draft.md).
//
// Mode-agnostic: every URL is relative to the page, so the same build works
// behind a hosted origin or on a local port. Authentication is either the
// cookie session (sent automatically, same origin) or a bearer token.

const BASE = new URL("api/bots/v1/", document.baseURI);
const TOKEN_KEY = "scribe.bots.token";

let bearer = null;
let csrf = null;

try {
  // A local single-user install can hand the token over in the URL fragment.
  const fragment = new URLSearchParams(location.hash.replace(/^#/, ""));
  if (fragment.has("token")) {
    sessionStorage.setItem(TOKEN_KEY, fragment.get("token"));
    fragment.delete("token");
    const rest = fragment.toString();
    history.replaceState(null, "", location.pathname + location.search + (rest ? "#" + rest : ""));
  }
  bearer = sessionStorage.getItem(TOKEN_KEY);
} catch {
  bearer = null;
}

export function setToken(value) {
  bearer = value || null;
  try {
    if (bearer) sessionStorage.setItem(TOKEN_KEY, bearer);
    else sessionStorage.removeItem(TOKEN_KEY);
  } catch {
    /* storage unavailable: the token lives for this page only */
  }
}

export class ApiError extends Error {
  constructor(status, code, message, extra = {}) {
    super(message);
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

async function request(method, path, body) {
  const headers = { Accept: "application/json" };
  if (bearer) headers.Authorization = `Bearer ${bearer}`;
  if (body !== undefined) headers["Content-Type"] = "application/json";
  if (csrf && method !== "GET") headers["X-CSRF-Token"] = csrf;
  let response;
  try {
    response = await fetch(new URL(path, BASE), {
      method,
      headers,
      credentials: "same-origin",
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch {
    throw new ApiError(0, "offline", "The server cannot be reached.");
  }
  let data = null;
  try {
    data = await response.json();
  } catch {
    data = null;
  }
  if (!response.ok) {
    const error = (data && data.error) || {};
    throw new ApiError(response.status, error.code || `http_${response.status}`, error.message || response.statusText, {
      field: error.field,
      auth: data && data.auth,
      detail: error,
    });
  }
  return data;
}

const space = (id) => `spaces/${encodeURIComponent(id)}`;

export const api = {
  async session() {
    const data = await request("GET", "session");
    csrf = data.csrf || null;
    return data;
  },
  tree: () => request("GET", "tree"),
  messages: (id, before) => request("GET", `${space(id)}/messages${before ? `?before=${encodeURIComponent(before)}` : ""}`),
  tickets: (id, includeDone = false) => request("GET", `${space(id)}/tickets${includeDone ? "?include_done=1" : ""}`),
  createTicket: (id, title) => request("POST", `${space(id)}/tickets`, { title }),
  ticket: (id, ticket) => request("GET", `${space(id)}/tickets/${encodeURIComponent(ticket)}`),
  commentTicket: (id, ticket, textValue) =>
    request("POST", `${space(id)}/tickets/${encodeURIComponent(ticket)}/comments`, { text: textValue }),
  /** Every change of state carries the version it was made from: `body.expected_version`. */
  transitionTicket: (id, ticket, body) =>
    request("POST", `${space(id)}/tickets/${encodeURIComponent(ticket)}/transition`, body),
  claimTicket: (id, ticket, version) =>
    request("POST", `${space(id)}/tickets/${encodeURIComponent(ticket)}/claim`, version === undefined ? {} : { expected_version: version }),
  releaseTicket: (id, ticket, version) =>
    request("POST", `${space(id)}/tickets/${encodeURIComponent(ticket)}/release`, version === undefined ? {} : { expected_version: version }),
  laws: (id) => request("GET", `${space(id)}/laws`),
  lawCatalogue: (id) => request("GET", `${space(id)}/laws/catalogue`),
  createLaw: (id, body) => request("POST", `${space(id)}/laws/items`, body),
  updateLaw: (id, item, body) => request("POST", `${space(id)}/laws/items/${encodeURIComponent(item)}`, body),
  retireLaw: (id, item) => request("POST", `${space(id)}/laws/items/${encodeURIComponent(item)}/retire`, {}),
  reorderLaws: (id, kind, ids) => request("POST", `${space(id)}/laws/order`, { kind, ids }),
  linkLaw: (id, targetSpace, targetItem) =>
    request("POST", `${space(id)}/laws/links`, { target_space: targetSpace, target_item: targetItem }),
  unlinkLaw: (id, link) => request("POST", `${space(id)}/laws/links/${encodeURIComponent(link)}/remove`, {}),
  addException: (id, targetSpace, targetItem, reason) =>
    request("POST", `${space(id)}/laws/exceptions`, { target_space: targetSpace, target_item: targetItem, reason }),
  removeException: (id, exception) => request("POST", `${space(id)}/laws/exceptions/${encodeURIComponent(exception)}/remove`, {}),
  promoteLaw: (id, body) => request("POST", `${space(id)}/laws/promote`, body),
  config: (id) => request("GET", `${space(id)}/config`),
  terminal: (id) => request("POST", `${space(id)}/terminal`),
};

/** WebSocket for a space chat. The token (if any) travels as a subprotocol, never in the URL. */
export function chatSocket(id, after = 0) {
  const url = new URL(`${space(id)}/chat`, BASE);
  // Resume after the last event received (the server numbers every frame with `seq`).
  if (after > 0) url.searchParams.set("after", String(after));
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  return new WebSocket(url, bearer ? ["scribe.v1", `bearer.${bearer}`] : ["scribe.v1"]);
}

export function terminalSocket(info) {
  const url = new URL(info.url, BASE);
  url.protocol = url.protocol === "https:" || url.protocol === "wss:" ? "wss:" : "ws:";
  return new WebSocket(url, info.ticket ? ["scribe.v1", `ticket.${info.ticket}`] : ["scribe.v1"]);
}

export { request as apiRequest };
