// SPDX-License-Identifier: AGPL-3.0-only
// OAuth connection from an application to Scribe with Loculus (simulated identity engine, invented data):
// fresh session then open session, state and PKCE preserved, undeclared return address refused.
//
//   node oauth.mjs ../../target/debug/arcula      (SHOTS=folder keeps the screenshot of each step)
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { rmSync, mkdtempSync, mkdirSync, writeFileSync } from "node:fs";
import { createHash, randomBytes } from "node:crypto";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import assert from "node:assert/strict";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/arcula");
const port = Number(process.env.E2E_PORT || 18797);
const mockPort = port + 1;
// Scribe and the simulated identity engine are on two distinct "sites" (localhost and 127.0.0.1), as in production: the return navigation is cross-site.
const url = `http://localhost:${port}`;
const issuer = `http://127.0.0.1:${mockPort}`;
const shots = process.env.SHOTS;
if (shots) mkdirSync(shots, { recursive: true });
const dir = mkdtempSync(join(tmpdir(), "arcula-oauth-"));
for (const [name, value] of [["id", "client-invente"], ["secret", "secret-invente"], ["key", "cle-inventee"]]) writeFileSync(join(dir, name), value);
const env = {
  ...process.env, ARCULA_DB: join(dir, "arcula.db"), ARCULA_DATA_DIR: dir, ARCULA_PUBLIC_URL: url,
  ARCULA_LOCULUS_ISSUER: issuer, ARCULA_LOCULUS_BACKEND: issuer, ARCULA_LOCULUS_COMPTE_URL: issuer,
  ARCULA_LOCULUS_CLIENT_ID_FILE: join(dir, "id"), ARCULA_LOCULUS_CLIENT_SECRET_FILE: join(dir, "secret"), ARCULA_LOCULUS_COMPTE_KEY_FILE: join(dir, "key"),
};
execFileSync(binary, ["init"], { env });

// Simulated identity engine: a "Continuer" page, the code exchange, a "new memory" entitlement consumed once.
const codes = new Map();
let hops = 0, consumed = false, lastHint = null;
const b64 = (o) => Buffer.from(JSON.stringify(o)).toString("base64url");
const mock = createServer((req, res) => {
  const u = new URL(req.url, issuer); if (process.env.DBG) console.error("MOCK", req.method, req.url);
  if (u.pathname === "/oauth/v2/authorize") {
    hops++; lastHint = u.searchParams.get("login_hint");
    const code = randomBytes(8).toString("hex");
    codes.set(code, u.searchParams.get("nonce"));
    const back = `${u.searchParams.get("redirect_uri")}?code=${code}&state=${encodeURIComponent(u.searchParams.get("state"))}`;
    res.setHeader("content-type", "text/html; charset=utf-8");
    return res.end(`<!doctype html><meta name="viewport" content="width=device-width"><body style="font:16px system-ui;max-width:30em;margin:2em auto"><h1>Loculus (simulé)</h1><p>Connexion unique : un seul compte pour tous vos services.</p><p><a href="${back}">Continuer</a></p>`);
  }
  if (u.pathname === "/oauth/v2/token") {
    let body = ""; req.on("data", (c) => (body += c)); req.on("end", () => {
      const code = new URLSearchParams(body).get("code");
      const claims = { iss: issuer, aud: "client-invente", exp: Math.floor(Date.now() / 1000) + 600, nonce: codes.get(code), sub: "sub-inventé-1", email: "membre@exemple.test", email_verified: true };
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ id_token: `${b64({ alg: "none" })}.${b64(claims)}.x` }));
    });
    return;
  }
  if (u.pathname.startsWith("/internal/entitlements/") && u.pathname.endsWith("/consume")) { consumed = true; res.end("{}"); return; }
  if (u.pathname.startsWith("/internal/entitlements/")) {
    res.setHeader("content-type", "application/json");
    return res.end(JSON.stringify({ entitlements: consumed ? [] : [{ id: 1, service: "arcula", kind: "new", target: "x", consumed: false }] }));
  }
  res.statusCode = 404; res.end();
});
await new Promise((ok) => mock.listen(mockPort, "127.0.0.1", ok));
const server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
for (let i = 0; i < 50; i++) { try { if ((await fetch(url + "/healthz")).ok) break; } catch {} await new Promise((r) => setTimeout(r, 200)); }

const verifier = randomBytes(32).toString("base64url");
const challenge = createHash("sha256").update(verifier).digest("base64url");
const redirect = "http://127.0.0.1:9/retour";
const register = async (name, uris) => (await (await fetch(url + "/register", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ client_name: name, redirect_uris: uris }) })).json()).client_id;
const clientId = await register("Application d'essai", [redirect]);
const otherId = await register("Autre application d'essai", [redirect]);
const hostileId = await register(`<b>"A&B"</b>`, [redirect]);
const authorize = (state, extra = {}) => `${url}/authorize?` + new URLSearchParams({ response_type: "code", client_id: clientId, redirect_uri: redirect, code_challenge: challenge, code_challenge_method: "S256", state, scope: "read write", ...extra });
const tokenWith = (code, v = verifier) => fetch(url + "/token", { method: "POST", headers: { "content-type": "application/x-www-form-urlencoded" }, body: new URLSearchParams({ grant_type: "authorization_code", code, redirect_uri: redirect, client_id: clientId, code_verifier: v }) });

const browser = await chromium.launch();
const context = await browser.newContext({ viewport: { width: 390, height: 844 }, locale: "fr-FR" });
await context.route("http://127.0.0.1:9/**", (route) => {
  const q = new URL(route.request().url()).searchParams;
  const appName = "Application d'essai";
  const message = q.get("error") === "access_denied"
    ? `<h1>${appName} (simulée)</h1><p><strong>Accès refusé.</strong> Vous avez refusé : rien n'a été partagé avec ${appName}. Vous pouvez réessayer quand vous voulez.</p>`
    : `<h1>${appName} (simulée)</h1><p><strong>Connexion à Scribe réussie.</strong> ${appName} a reçu votre autorisation.</p>`;
  route.fulfill({ contentType: "text/html; charset=utf-8", body: `<!doctype html><meta name="viewport" content="width=device-width"><body style="font:16px system-ui;max-width:30em;margin:2em auto">${message}` });
});
const hashes = new Map();
const shoot = async (page, name) => {
  const image = await page.screenshot({ fullPage: true });
  hashes.set(name, createHash("sha256").update(image).digest("hex"));
  if (shots) writeFileSync(join(shots, `${name}.png`), image);
};
const text = (page) => page.locator("body").innerText();
const back = (page) => page.waitForURL((u) => u.href.startsWith(redirect), { timeout: 15000 });

try {
  // 1. Fresh session: /authorize without a session goes straight to Loculus (never the built-in form), then returns to the consent page.
  const page = await context.newPage();
  const state1 = "état 1&a=b%c";
  await page.goto(authorize(state1));
  assert.ok(page.url().startsWith(issuer), "a request without a session goes directly to Loculus: " + page.url());
  assert.equal(lastHint, "app:Application d'essai", "Loculus receives the application name: " + lastHint);
  await shoot(page, "1-loculus");
  await page.getByRole("link", { name: "Continuer" }).click();
  // Loculus account without a memory: never create silently, a clear offer that can be declined.
  await page.waitForURL((u) => u.pathname === "/auth/loculus/callback", { timeout: 8000 });
  const offer = await text(page);
  assert.ok(offer.includes("Créer ma mémoire Loculus Scribe") && /mémoire personnelle/.test(offer), "memory creation is offered: " + offer.slice(0, 200));
  assert.ok(!offer.includes("Connexion impossible"), "no more \"Connexion impossible\" for an account without a memory");
  assert.equal(consumed, false, "nothing is created or consumed before the click");
  await shoot(page, "1b-create-memory");
  await page.getByRole("button", { name: "Pas maintenant" }).click();
  assert.ok((await text(page)).includes("Rien n'a été créé"), "creation can be declined");
  assert.equal(consumed, false, "declining creates nothing");
  // We start the same request again, then accept.
  await page.goto(authorize(state1));
  await page.getByRole("link", { name: "Continuer" }).click();
  await page.getByRole("button", { name: "Créer ma mémoire Loculus Scribe" }).click();
  await page.waitForURL((u) => u.pathname === "/authorize", { timeout: 8000 }).catch(async () => { throw new Error("after Loculus we land on " + page.url() + ": " + (await text(page)).slice(0, 160)); });
  const consent = await text(page);
  assert.ok(consent.includes("Autoriser l'accès") && consent.includes("Application d'essai"), "the consent page names the application: " + consent.slice(0, 200));
  assert.ok(/Loculus/.test(consent) && /Loculus Scribe/.test(consent) && /mémoire/.test(consent), "the consent page explains Loculus and Loculus Scribe");
  assert.ok(!consent.includes("Mot de passe"), "no password form");
  assert.ok(!/membre-[0-9a-f]{8}/.test(consent) && consent.includes("membre@exemple.test"), "the person is named by their address, never by an identifier");
  assert.ok(consent.includes("L'accès sera envoyé à") && consent.includes("Une application sur cet appareil") && consent.includes("127.0.0.1"), "the consent screen says where the access goes: " + consent);
  assert.ok(!consent.includes("127.0.0.1:9") && !consent.includes("/retour"), "neither the port nor the return path are displayed: " + consent);
  assert.ok(consent.includes("est déclaré par l'application. Scribe ne l'a pas vérifié."), "the name is marked unverified: " + consent);
  assert.ok(consent.includes("Sur toute votre mémoire, tous vos espaces compris."), "the scope says the whole memory: " + consent);
  assert.ok(!/\((read|write|deposit)\)/.test(consent) && !consent.includes("sans les relire"), "no scope codes and no obscure wording");
  assert.ok(!consent.includes("Ajouter de nouvelles notes"), "the deposit scope is only offered to those who ask for it");
  assert.ok((await page.getByRole("button", { name: "Refuser" }).getAttribute("class")).includes("secondary"), "Refuser is a secondary button");
  assert.ok(!(await page.getByRole("button", { name: "Autoriser" }).getAttribute("class")), "Autoriser is the primary button");
  await shoot(page, "2-consent");
  const consentReply = page.waitForResponse((r) => r.url().endsWith("/authorize/consent"));
  await page.getByRole("button", { name: "Autoriser" }).click();
  const returnPage = await (await consentReply).text();
  assert.ok(/C’est fait, retour dans Application d(&#39;|&#x27;|&apos;|')essai/.test(returnPage), "the return page names the application: " + returnPage.slice(returnPage.indexOf("<main"), returnPage.indexOf("<main") + 400));
  assert.ok(returnPage.includes('http-equiv="refresh"') && returnPage.includes("<header") && returnPage.includes("retournez dans"), "automatic return, Scribe chrome, fallback link");
  await back(page);
  const hopsAfterLogin = hops;
  const got = new URL(page.url());
  assert.equal(got.searchParams.get("state"), state1, "the state comes back unchanged");
  assert.ok((await text(page)).includes("Connexion à Scribe réussie"));
  await shoot(page, "3-back-to-application");
  const first = await tokenWith(got.searchParams.get("code"), "wrong-" + verifier);
  assert.equal(first.status, 400, "a wrong PKCE verifier is refused");
  const second = await (await tokenWith((await (async () => { // new request: the code above is burned by the refused attempt
    const p = await context.newPage(); await p.goto(authorize("etat-2")); await p.getByRole("button", { name: "Autoriser" }).click(); await back(p);
    const c = new URL(p.url()); assert.equal(c.searchParams.get("state"), "etat-2"); await p.close(); return c.searchParams.get("code");
  })()))).json();
  assert.ok(second.access_token, "the token is issued with the original PKCE verifier");
  assert.equal(hops, hopsAfterLogin, "one round trip to Loculus per connection: later requests use the open session");

  // 2. Open session: the consent page shows at once (without another pass through Loculus).
  const page2 = await context.newPage();
  await page2.goto(authorize("etat-3", { client_id: otherId }));
  const open = await text(page2);
  assert.ok(page2.url().startsWith(url + "/authorize") && open.includes("Autre application d'essai") && open.includes("membre@exemple.test"));
  await shoot(page2, "4-open-session-consent");
  await page2.getByRole("button", { name: "Refuser" }).click();
  await back(page2);
  const denied = new URL(page2.url());
  assert.equal(denied.searchParams.get("error"), "access_denied"); assert.equal(denied.searchParams.get("state"), "etat-3");
  assert.ok((await text(page2)).includes("Accès refusé"), "the refusal is explained in the application");
  await shoot(page2, "5-open-session-denial-return");
  assert.equal(hops, hopsAfterLogin, "the open session does not pass through Loculus again");
  assert.equal(new Set(hashes.values()).size, hashes.size, "all screenshots are distinct");

  // Account that already has a memory, fresh session: straight to the consent page, without an offer to create one.
  const again = await browser.newContext({ viewport: { width: 390, height: 844 }, locale: "fr-FR" });
  const pageAgain = await again.newPage();
  await pageAgain.goto(authorize("etat-5"));
  await pageAgain.getByRole("link", { name: "Continuer" }).click();
  await pageAgain.waitForURL((u) => u.pathname === "/authorize", { timeout: 8000 });
  const known = await text(pageAgain);
  assert.ok(known.includes("Autoriser l'accès") && !known.includes("Créer ma mémoire"), "an account with a memory goes straight to the consent page");
  await again.close();

  // Client names are escaped (apostrophe kept, tags neutralised).
  const page3 = await context.newPage();
  await page3.goto(authorize("etat-4", { client_id: hostileId }));
  assert.ok((await text(page3)).includes(`<b>"A&B"</b>`), "the client name is displayed as is, without an interpreted tag");
  assert.equal(await page3.locator("main b, body b").count(), 0);
  await page3.close();

  // 3. Non-regression: undeclared return address refused without redirection; state and parameters unchanged.
  const refused = async (extra) => { const r = await fetch(authorize("x", extra), { redirect: "manual" }); const t = await r.text(); return !r.headers.get("location") && !t.includes("Autoriser") && /non déclarée|inconnu/.test(t); };
  assert.ok(await refused({ redirect_uri: "http://127.0.0.1:9/autre" }), "undeclared return address refused, without redirection");
  assert.ok(await refused({ client_id: "inconnu" }), "unknown client refused, without redirection");
  // The built-in form is no longer offered by default (Loculus active), but stays reachable explicitly for a local account.
  const local = await (await fetch(authorize("x", { idp: "password" }), { redirect: "manual" })).text();
  assert.ok(local.includes('name="password"'), "the local form stays reachable with idp=password");
  console.log("ok: OAuth with Loculus (fresh session, open session, PKCE, state, refusal)");
} finally {
  await browser.close(); mock.close(); server.kill(); rmSync(dir, { recursive: true, force: true });
}
