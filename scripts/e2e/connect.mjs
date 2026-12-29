// SPDX-License-Identifier: AGPL-3.0-only
// End to end for the "Connect Scribe to your AI" tutorial, desktop and phone, invented data.
//
//   node connect.mjs ../../target/debug/arcula      (SHOTS=folder keeps the screenshots)
import { spawn, execFileSync } from "node:child_process";
import { rmSync, mkdtempSync, mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import assert from "node:assert/strict";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/arcula");
const port = Number(process.env.E2E_PORT || 18797);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const dir = mkdtempSync(join(tmpdir(), "arcula-connect-"));
const env = { ...process.env, ARCULA_DB: join(dir, "arcula.db"), ARCULA_DATA_DIR: dir };
execFileSync(binary, ["init"], { env });
const server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
await new Promise((r) => setTimeout(r, 1500));
let browser;

try {
  if (shots) mkdirSync(shots, { recursive: true });
  browser = await chromium.launch({ headless: true });
  const owner = await browser.newContext({ locale: "fr-FR" });
  const first = await owner.newPage();
  await first.goto(url + "/");
  await first.fill('form[action="/onboarding"] input[name="account"]', "essai");
  const accept = first.locator('form[action="/onboarding"] input[name="accept"]');
  if (await accept.count()) await accept.check();
  await first.click('form[action="/onboarding"] button[type="submit"]');
  await first.waitForLoadState("networkidle");
  assert.ok(await first.locator('a[href="/brancher"]').count(), "link from the end of setup");

  // The previous page addresses answer a permanent redirect to the same path under /mem, query kept.
  for (const [old, moved] of [["/brancher", "/mem/brancher"], ["/app/search?q=a", "/mem/app/search?q=a"]]) {
    const redirected = await fetch(url + old, { redirect: "manual" });
    assert.equal(redirected.status, 308, `${old} answers 308`);
    assert.equal(new URL(redirected.headers.get("location"), url).pathname + new URL(redirected.headers.get("location"), url).search, moved);
  }

  const languages = {
    "en-GB": {
      code: "en",
      title: "Connect Scribe to your AI",
      steps: [
        "1. Set up a Scribe memory",
        "2. Add your data",
        "3. Connect your assistant",
        "4. What your AI can do and how to revoke access",
      ],
      instruction: "Sign in, check the application's name",
      imageNames: ["Scribe's Authorize access screen", "Window of a connected assistant"],
    },
    "fr-FR": {
      code: "fr",
      title: "Brancher Scribe à votre IA",
      steps: [
        "1. Avoir une mémoire Scribe",
        "2. Y faire entrer des données",
        "3. Brancher votre assistant",
        "4. Ce que l'IA peut faire, et comment l'arrêter",
      ],
      instruction: "Connectez-vous, vérifiez le nom de l'application",
      imageNames: ["Écran Scribe « Autoriser l'accès »", "Fenêtre d'un assistant connecté"],
    },
  };
  const views = [
    ...Object.keys(languages).flatMap((locale) =>
      [320, 390].flatMap((width) =>
        ["light", "dark"].map((colorScheme) => ({ locale, width, colorScheme })),
      ),
    ),
    { locale: "fr-FR", width: 1280, colorScheme: "light" },
  ];

  for (const { locale, width, colorScheme } of views) {
    const name = `${locale}-${width}-${colorScheme}`;
    const expected = languages[locale];
    // Without a session: the page is reached from onboarding.
    const context = await browser.newContext({ viewport: { width, height: 844 }, locale, colorScheme });
    const page = await context.newPage();
    await page.goto(url + "/");
    const [response] = await Promise.all([
      page.waitForResponse(`${url}/mem/brancher`),
      page.click('a[href="/brancher"]'),
    ]);
    assert.equal(response.status(), 200, name);
    assert.equal(await page.locator("h1").innerText(), expected.title, name);
    assert.equal(await page.title(), `${expected.title} — Loculus Scribe`, name);
    assert.equal(await page.locator("html").getAttribute("lang"), expected.code, name);
    const headers = await response.allHeaders();
    assert.equal(headers["content-language"], expected.code, name);
    assert.ok(headers.vary?.toLowerCase().split(/,\s*/).includes("accept-language"), name);
    assert.deepEqual(await page.locator("main h2").allTextContents(), expected.steps, name);
    assert.ok((await page.locator("main").innerText()).includes(expected.instruction), name);
    assert.ok((await page.locator("main").innerText()).includes(`${url}/mcp`), "instance address");
    const images = page.locator('img[src^="/brancher/"]');
    assert.equal(await images.count(), 2, "screenshots displayed");
    for (const [index, altPrefix] of expected.imageNames.entries()) {
      const image = images.nth(index);
      assert.ok((await image.getAttribute("alt"))?.startsWith(altPrefix), name);
      await image.evaluate((img) => img.decode());
    }
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth), false, `overflow ${name}`);
    if (shots) await page.screenshot({ path: join(shots, `connect-${name}.png`), fullPage: true });
    await context.close();
  }
  for (const path of ["/mem/account", "/mem/connexions"]) {
    await first.goto(url + path);
    assert.ok(await first.locator('a[href="/brancher"]').count(), `link from ${path}`);
  }
  console.log("connect: desktop and 8 mobile configurations OK");
} finally {
  await browser?.close();
  server.kill();
  rmSync(dir, { recursive: true, force: true });
}
