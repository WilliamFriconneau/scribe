// SPDX-License-Identifier: AGPL-3.0-only
// Connections: the key and history tables fit in their container at 1280 px
// and as cards at 390 px, with no cut-off button. Invented data, throwaway instance.
//
//   node connections.mjs ../../target/debug/arcula      (SHOTS=folder keeps the screenshots)
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import assert from "node:assert/strict";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/arcula");
const port = Number(process.env.E2E_PORT || 18799);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
// BEFORE=1: measure without failing, to screenshot a version without the fix.
const soft = process.env.BEFORE ? (ok, message) => { if (!ok) console.log("observation:", message); } : assert.ok;
const dir = mkdtempSync(join(tmpdir(), "arcula-connections-"));
const env = { ...process.env, ARCULA_DB: join(dir, "arcula.db"), ARCULA_DATA_DIR: dir };
execFileSync(binary, ["init"], { env });
const server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
await new Promise((r) => setTimeout(r, 1500));
let browser;

try {
  if (shots) mkdirSync(shots, { recursive: true });
  browser = await chromium.launch({ headless: true });
  const context = await browser.newContext({ locale: "fr-FR", viewport: { width: 1280, height: 800 } });
  const page = await context.newPage();
  await page.goto(url + "/");
  await page.fill('form[action="/onboarding"] input[name="account"]', "essai");
  const accept = page.locator('form[action="/onboarding"] input[name="accept"]');
  if (await accept.count()) await accept.check();
  await page.click('form[action="/onboarding"] button[type="submit"]');
  await page.waitForLoadState("networkidle");

  // Keys of different shapes, including long names.
  await page.goto(url + "/mem/connexions");
  const names = [
    "Assistant du bureau de la direction commerciale",
    "Téléphone de démonstration",
    "Clé ancienne à faire expirer",
    "Clé à révoquer",
  ];
  for (const name of names) {
    await page.goto(url + "/mem/connexions");
    await page.click('#cles-api [data-open="nouvelle-cle"]');
    await page.fill('form[action="/account/keys"] input[name="name"]', name);
    await page.selectOption('form[action="/account/keys"] select[name="expiry"]', "90");
    await page.click('form[action="/account/keys"] button[type="submit"]');
    await page.waitForLoadState("networkidle");
  }
  // One key revoked through the form; one key expired in the throwaway instance database.
  await page.goto(url + "/mem/connexions");
  await page.locator(".key-list li", { hasText: "Clé à révoquer" }).locator("button").click();
  const revoke = page.locator('dialog[open] form[action="/account/keys/revoke"] button');
  await revoke.click();
  await page.waitForLoadState("networkidle");
  execFileSync("python3", ["-I", "-c",
    "import sqlite3,sys,time; c=sqlite3.connect(sys.argv[1]); c.execute(\"update api_keys set expires_at=? where name=?\", (int(time.time())-86400, 'Clé ancienne à faire expirer')); c.commit()",
    join(dir, "arcula.db")]);

  for (const [name, viewport] of [["desktop", { width: 1280, height: 800 }], ["phone", { width: 390, height: 844 }]]) {
    await page.setViewportSize(viewport);
    await page.goto(url + "/mem/connexions");
    await page.evaluate(() => document.querySelectorAll("details").forEach((d) => (d.open = true)));
    if (shots) await page.screenshot({ path: join(shots, `connections-${name}.png`), fullPage: true });
    const wraps = await page.evaluate(() =>
      [...document.querySelectorAll(".table-wrap")].map((w) => ({ label: w.getAttribute("aria-label"), scroll: w.scrollWidth, client: w.clientWidth })),
    );
    assert.ok(wraps.length >= 1, `key history present (${name})`);
    assert.equal(await page.locator(".key-list li").count(), 3, `active keys (${name})`);
    for (const w of wraps) soft(w.scroll <= w.client, `${name}: "${w.label}" overflows (${w.scroll} > ${w.client})`);
    const page_overflow = await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth);
    soft(!page_overflow, `page overflow (${name})`);
    // No cut-off button: every button stays inside its container.
    const cut = await page.evaluate(() =>
      [...document.querySelectorAll(".table-wrap button")].filter((b) => {
        const wrap = b.closest(".table-wrap").getBoundingClientRect();
        const box = b.getBoundingClientRect();
        return box.right > wrap.right + 1 || box.left < wrap.left - 1;
      }).length,
    );
    soft(cut === 0, `cut-off buttons (${name}): ${cut}`);
    // The end date is fully readable, never truncated with an ellipsis.
    const clipped = await page.locator(".key-list .muted").evaluateAll((all) => all.filter((t) => t.scrollHeight > t.clientHeight + 1).length);
    soft(clipped === 0, `clipped key details (${name}): ${clipped}`);
    await page.locator(".key-list button").first().click();
    const sheet = page.locator("dialog[open]");
    soft(await sheet.evaluate((d) => d.scrollWidth <= d.clientWidth), `key dialog overflows (${name})`);
    soft((await sheet.locator("button").evaluateAll((all) => all.filter((b) => b.getBoundingClientRect().height < 44).length)) === 0, `key buttons too small (${name})`);
    if (shots) await page.screenshot({ path: join(shots, `key-${name}.png`) });
    await sheet.locator('input[name="date"]').fill("31/12/2030");
    await sheet.locator('form[action="/account/keys/expiry"] button').click();
    await page.waitForLoadState("networkidle");
    soft((await page.locator("dialog.sheet").allTextContents()).some((t) => t.includes("fin le 31/12/2030")), `end date saved (${name})`);
    soft((await page.locator('dialog.sheet input[name="date"]').evaluateAll((all) => all.map((i) => i.value))).includes("31/12/2030"), `end date shown back in the field (${name})`);
  }
  // An expired key keeps only "Renew key"; permissions are in French.
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(url + "/mem/connexions");
  await page.evaluate(() => document.querySelectorAll("details").forEach((d) => (d.open = true)));
  const expired = page.locator(".keys-table tr", { hasText: "Clé ancienne à faire expirer" });
  soft((await expired.locator('button:has-text("Révoquer")').count()) === 0, "expired key has no Revoke");
  soft((await expired.locator('button:has-text("Renouveler la clé")').count()) === 1, "expired key: Renew");
  const revoked = page.locator(".keys-table tr", { hasText: "Clé à révoquer" });
  soft((await revoked.locator("button").count()) === 0, "revoked key has no button");
  await page.goto(url + "/mem/account");
  soft((await page.locator("nav, .side, aside").first().innerText().catch(() => "")).includes("Identifiants") || (await page.locator("body").innerText()).includes("Identifiants"), "account menu: Identifiants");
  await page.goto(url + "/mem/connexions");
  await page.evaluate(() => document.querySelectorAll("details").forEach((d) => (d.open = true)));
  const text = await page.locator("body").innerText();
  for (const english of ["read write deposit", "health:health"]) soft(!text.includes(english), `English text: ${english}`);
  console.log("connections: 1280 px and 390 px OK");
} finally {
  await browser?.close();
  server.kill();
  rmSync(dir, { recursive: true, force: true });
}
