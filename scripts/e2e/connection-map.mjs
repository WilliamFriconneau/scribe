// SPDX-License-Identifier: AGPL-3.0-only
// Connections map: nodes from real data, add and revoke a key through the "+" and the panel,
// keyboard, phone width, both themes, large text, no request outside the instance.
// Invented data, throwaway instance on a spare loopback port.
//
//   node connection-map.mjs ../../target/debug/scribe      (SHOTS=folder keeps the screenshots)
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import assert from "node:assert/strict";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/scribe");
const port = Number(process.env.E2E_PORT || 18797);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const dir = mkdtempSync(join(tmpdir(), "scribe-connection-map-"));
const env = { ...process.env, ARCULA_DB: join(dir, "arcula.db"), ARCULA_DATA_DIR: dir };
execFileSync(binary, ["init"], { env });
const server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
await new Promise((r) => setTimeout(r, 1500));
let browser;

async function addKey(page, name) {
  await page.goto(url + "/mem/connexions");
  await page.click('[data-open="ajouter-client"]');
  const chooser = page.locator("dialog#ajouter-client[open]");
  await chooser.waitFor();
  await chooser.locator('button[data-open="nouvelle-cle"]').click();
  await page.fill('form[action="/account/keys"] input[name="name"]', name);
  await page.click('form[action="/account/keys"] button[type="submit"]');
  await page.waitForLoadState("networkidle");
}

try {
  if (shots) mkdirSync(shots, { recursive: true });
  browser = await chromium.launch({ headless: true });
  const context = await browser.newContext({ locale: "fr-FR", viewport: { width: 1280, height: 800 } });
  const page = await context.newPage();
  const foreign = [];
  page.on("request", (request) => { if (!request.url().startsWith(url) && !request.url().startsWith("data:")) foreign.push(request.url()); });
  await page.goto(url + "/");
  await page.fill('form[action="/onboarding"] input[name="account"]', "essai");
  const accept = page.locator('form[action="/onboarding"] input[name="accept"]');
  if (await accept.count()) await accept.check();
  await page.click('form[action="/onboarding"] button[type="submit"]');
  await page.waitForLoadState("networkidle");

  // Only the real storage exists: one source node, no client, planned types not drawn.
  await page.goto(url + "/mem/connexions");
  assert.equal(await page.locator(".node[data-side=sources]").count(), 1, "the storage is the only source");
  const before = await page.locator(".node[data-side=clients]").count(); // onboarding may have made a key
  await page.click('[data-open="ajouter-source"]');
  const sources = page.locator("dialog#ajouter-source[open]");
  assert.equal(await sources.locator("button[disabled][data-planned]").count(), 4, "four planned entries, disabled");
  for (const ticket of ["264", "265", "268", "270"]) assert.ok(await sources.locator(`a[href$="/issues/${ticket}"]`).count(), `ticket ${ticket}`);
  await page.keyboard.press("Escape");

  // Add two keys through the "+", then see them as client nodes.
  await addKey(page, "Clé de démonstration");
  await addKey(page, "Clé à retirer");
  await page.goto(url + "/mem/connexions");
  assert.equal(await page.locator(".node[data-side=clients]").count(), before + 2, "two keys are two client nodes");
  assert.equal(await page.locator(".node[data-side=clients][data-status=idle]", { hasText: /Clé (de démonstration|à retirer)/ }).count(), 2, "never used: idle");
  assert.equal(await page.locator("table.cards-table tbody tr").count(), before + 3, "the plain list has the same rows");
  // One edge per node, drawn by the page itself.
  assert.equal(await page.locator("svg.conn-edges path.edge").count(), before + 3, "one edge per node");

  // Keyboard: arrows move between nodes, Enter opens the panel, focus ring is visible.
  const first = page.locator(".node[data-side=clients]").first();
  await first.focus();
  await page.keyboard.press("ArrowDown");
  assert.equal(await page.evaluate(() => document.activeElement.dataset.node === document.querySelectorAll(".node[data-side=clients]")[1].dataset.node), true, "arrow down moves to the next client");
  await page.keyboard.press("ArrowLeft");
  assert.equal(await page.evaluate(() => document.activeElement.dataset.side), "sources", "arrow left crosses to the sources");
  const outline = await page.evaluate(() => getComputedStyle(document.activeElement).outlineStyle + " " + getComputedStyle(document.activeElement).outlineWidth);
  assert.ok(!outline.startsWith("none"), `visible focus ring (${outline})`);

  // Panel of a client: details, planned tools, revoke asks twice.
  const target = page.locator('.node[data-side=clients]', { hasText: "Clé à retirer" });
  await target.click();
  const panel = page.locator('.conn-panel:not([hidden])');
  assert.equal(await panel.count(), 1);
  assert.ok((await panel.innerText()).includes("Clé à retirer"));
  assert.ok(await panel.locator('.conn-relation[data-planned="270"] input[disabled]').count() >= 2, "tool toggles shown disabled, as planned");
  assert.equal(await panel.locator('.conn-relation input:checked').count(), 0, "no fake state");
  if (shots) await page.screenshot({ path: join(shots, "map-panel-1280.png"), fullPage: true });
  const revoke = panel.locator('form[action="/account/keys/revoke"] button');
  await revoke.click();
  assert.equal(await page.locator("dialog[open]").count(), 0, "the first click only asks");
  await revoke.click();
  await page.waitForLoadState("networkidle");
  await page.goto(url + "/mem/connexions");
  assert.equal(await page.locator('.node[data-status=revoked]', { hasText: "Clé à retirer" }).count(), 1, "revoked key stays on the map as revoked");
  assert.equal(await page.locator('.node[data-status=idle]', { hasText: "Clé de démonstration" }).count(), 1);
  await page.locator('.node[data-status=revoked]').click();
  assert.equal(await page.locator('.conn-panel:not([hidden]) form[action="/account/keys/revoke"]').count(), 0, "nothing left to revoke");

  // Screenshots and layout: 1280 and 390, light and dark, normal and large text.
  for (const [width, label] of [[1280, "1280"], [390, "390"]]) {
    for (const scheme of ["light", "dark"]) {
      for (const large of [false, true]) {
        await page.setViewportSize({ width, height: 900 });
        await page.emulateMedia({ colorScheme: scheme });
        await page.goto(url + "/mem/connexions");
        if (large) await page.addStyleTag({ content: "html { font-size: 200% !important; }" });
        await page.waitForTimeout(200);
        // The site navigation is shared and not under test at 200 % text: measure the map and the list there.
        const overflow = await page.evaluate((large) => {
          if (!large) return document.documentElement.scrollWidth - window.innerWidth;
          return Math.max(...[...document.querySelectorAll("#conn-graph, .conn-list")].map((e) => e.scrollWidth - e.clientWidth), 0);
        }, large);
        const who = overflow <= 1 ? "" : await page.evaluate(() => [...document.querySelectorAll("#conn-graph *, .conn-list *")].filter((e) => !e.closest("svg") && e.scrollWidth > e.clientWidth + 1).slice(0, 5).map((e) => `${e.tagName}.${e.className}`).join(" "));
        assert.ok(overflow <= 1, `no horizontal scroll at ${label} ${scheme}${large ? " large" : ""}: ${overflow} ${who}`);
        const small = await page.evaluate(() => [...document.querySelectorAll(".node, .conn-add")].filter((b) => b.getBoundingClientRect().height < 44).length);
        assert.equal(small, 0, "touch targets are at least 44 px high");
        if (shots) await page.screenshot({ path: join(shots, `map-${label}-${scheme}${large ? "-large" : ""}.png`), fullPage: true });
      }
    }
  }
  assert.deepEqual(foreign, [], "no request leaves the instance");
  console.log("connection map: OK");
} finally {
  await browser?.close();
  server.kill();
  rmSync(dir, { recursive: true, force: true });
}
