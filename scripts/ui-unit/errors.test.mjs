// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { createApi } from "../../crates/server/assets/bots/ui/js/core/api.js";
import { describeError, whyFailed } from "../../crates/server/assets/bots/ui/js/core/errors.js";
import { createI18n } from "../../crates/server/assets/bots/ui/js/core/i18n.js";
import { explain } from "../../crates/server/assets/bots/ui/js/modules/harness/data.js";
import fr from "../../crates/server/assets/bots/ui/locales/fr.js";
import en from "../../crates/server/assets/bots/ui/locales/en.js";

const reply = (status, body) => ({ ok: status < 400, status, statusText: "x", json: async () => body });
const busy = reply(503, { error: { code: "unavailable", message: "The memory is busy or locked." } });

const client = (lang, answer) => {
  const i18n = createI18n({ tables: { fr, en }, lang });
  return createApi({ base: "http://h.test/api/bots/v1/", describe: describeError(i18n), fetchImpl: async () => {
    if (!answer) throw new TypeError("network");
    return answer;
  } });
};
const failureOf = (lang, answer) => client(lang, answer).put("harness/folders/a", {}).then(() => assert.fail("no error"), (error) => error);

test("a busy server is said in the interface language, as passing and not as silent", async () => {
  const error = await failureOf("fr", busy);
  assert.equal(error.message, "Scribe est occupé pour un instant. Réessayez.");
  assert.equal(error.serverMessage, "The memory is busy or locked.");
  assert.equal(error.offline, false);
  assert.equal(whyFailed(error, "Le serveur ne répond pas.", "autre"), error.message);
  assert.equal((await failureOf("en", busy)).message, "Scribe is busy for a moment. Try again.");
});

test("only a request that gets no answer says that the server does not answer", async () => {
  const error = await failureOf("fr", null);
  assert.equal(error.offline, true);
  assert.equal(whyFailed(error, "Le serveur ne répond pas.", "autre"), "Le serveur ne répond pas.");
  assert.equal(whyFailed(new Error("boom"), "Le serveur ne répond pas.", "autre"), "autre");
});

test("no server sentence shows up in French; an English interface keeps it", async () => {
  const answer = reply(422, { error: { code: "invalid", message: "Too many or too long names." } });
  assert.equal((await failureOf("fr", answer)).message, "Le serveur a refusé cette valeur.");
  assert.equal((await failureOf("en", answer)).message, "Too many or too long names.");
});

test("the program screens do not add the server's English to a translated title", async () => {
  const table = { "err.unknown": "Une erreur inattendue s'est produite." };
  const S = (key) => table[key] ?? key;
  S.has = (key) => key in table;
  const said = explain(S, await failureOf("fr", busy));
  assert.deepEqual(said, { title: "Scribe est occupé pour un instant. Réessayez.", hint: "", detail: "" });
});
