// SPDX-License-Identifier: AGPL-3.0-only
// Calls the shared JSON client does not cover: bytes (downloads, previews) and uploads with
// progress. They carry the same credential as `ctx.api` (the token of a local install, or the
// session cookie) and the CSRF token on writes.
import { TOKEN_KEY } from "../../core/api.js";

export function token() {
  try {
    return sessionStorage.getItem(TOKEN_KEY);
  } catch {
    return null;
  }
}

/** A cookie session (an account sign-in) can load a file in a frame; a token cannot. */
export const cookieSession = () => !token();

export const apiUrl = (path) => new URL(`/api/bots/v1/${path}`, document.baseURI);

function headers(extra = {}) {
  const value = token();
  return value ? { Authorization: `Bearer ${value}`, ...extra } : extra;
}

export class FetchError extends Error {
  constructor(status, code) {
    super(code || `http_${status}`);
    this.status = status;
    this.code = code;
  }
}

export async function fetchBlob(path, { signal } = {}) {
  let response;
  try {
    response = await fetch(apiUrl(path), { headers: headers(), credentials: "same-origin", signal });
  } catch (error) {
    if (error?.name === "AbortError") throw error;
    throw new FetchError(0, "offline");
  }
  if (!response.ok) {
    let code = "";
    try {
      code = (await response.json()).error?.code || "";
    } catch {
      /* no body */
    }
    throw new FetchError(response.status, code);
  }
  return response.blob();
}

export function toDataUrl(blob) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
}

/** Text of a file, cut at `max` bytes. */
export async function fetchText(path, { signal, max = 200_000 } = {}) {
  const blob = await fetchBlob(path, { signal });
  const cutOff = blob.size > max;
  return { text: await (cutOff ? blob.slice(0, max) : blob).text(), cutOff };
}

/** Saves a blob under a name through a temporary link. */
export function saveBlob(blob, name) {
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = name;
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

/**
 * POST a file as the raw body, with progress. `handle.abort()` cancels. Resolves with the JSON
 * answer; rejects with a FetchError (status 0: network, `aborted` code: cancelled).
 */
export function upload(path, file, { csrf, onProgress } = {}) {
  const request = new XMLHttpRequest();
  const done = new Promise((resolve, reject) => {
    request.open("POST", apiUrl(path));
    for (const [name, value] of Object.entries(headers({ "Content-Type": file.type || "application/octet-stream" }))) request.setRequestHeader(name, value);
    if (csrf) request.setRequestHeader("X-CSRF-Token", csrf);
    request.upload.onprogress = (event) => event.lengthComputable && onProgress?.(event.loaded / event.total);
    request.onload = () => {
      let body = null;
      try {
        body = JSON.parse(request.responseText);
      } catch {
        /* no body */
      }
      if (request.status >= 200 && request.status < 300) resolve(body);
      else reject(Object.assign(new FetchError(request.status, body?.error?.code), { detail: body?.error?.message }));
    };
    request.onerror = () => reject(new FetchError(0, "offline"));
    request.onabort = () => reject(new FetchError(0, "aborted"));
    request.send(file);
  });
  return { done, abort: () => request.abort() };
}

/** Calls `fn` after `ms` without a new call. */
export function debounce(fn, ms) {
  let timer = 0;
  const wrapped = (...args) => {
    clearTimeout(timer);
    timer = setTimeout(() => fn(...args), ms);
  };
  wrapped.cancel = () => clearTimeout(timer);
  return wrapped;
}
