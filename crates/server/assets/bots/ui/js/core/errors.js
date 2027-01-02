// SPDX-License-Identifier: AGPL-3.0-only
// One sentence per kind of failed request, in the language of the interface. The server answers in
// English: its sentence is kept in `error.serverMessage`, never shown inside another language.

const BY_CODE = {
  csrf: "err.session",
  exists: "err.exists",
  revoked: "err.revoked",
  limit: "err.limit",
  stale_version: "err.changed",
  not_holder: "err.changed",
  invalid_transition: "err.changed",
};

const BY_STATUS = {
  0: "err.offline",
  400: "err.invalid",
  401: "err.signedout",
  403: "err.denied",
  404: "err.missing",
  409: "err.refused",
  413: "err.too_large",
  422: "err.invalid",
  423: "err.locked",
  429: "err.rate",
  502: "err.offline",
  504: "err.offline",
};

/** A failure that passes on its own: the server answers, but cannot serve this request right now. */
export const isPassing = (error) => error?.status === 503 && ["unavailable", "temporarily_unavailable", "http_503"].includes(error.code);

export function errorKey(error) {
  if (isPassing(error)) return "err.busy";
  return BY_CODE[error.code] ?? BY_STATUS[error.status] ?? (error.status >= 500 ? "err.server" : "err.failed");
}

/** The `describe` hook of the API client: a translated sentence, or null to keep the server's. */
export function describeError(i18n) {
  return (error) => {
    const key = errorKey(error);
    // An English interface keeps what the server says, except where the server says too little.
    if (i18n.lang === "en" && key !== "err.offline" && key !== "err.busy") return null;
    return i18n.t(key);
  };
}

/**
 * What a screen that could not load says. `offlineText` claims that the server does not answer, so
 * it is used only when that is true.
 */
export function whyFailed(error, offlineText, otherText) {
  if (error?.offline) return offlineText;
  return error?.name === "ApiError" ? error.message : otherText;
}
