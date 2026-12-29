// SPDX-License-Identifier: AGPL-3.0-only
// One workspace: `/` is the bots workspace after any sign-in, Home from the memory
// interface returns to it, and its right pane shows the memory, the files and the
// tickets board of the selected space (deep links survive a reload). Throwaway
// instance with the bots module on, invented data.
//
//   node workspace.mjs ../../target/debug/arcula      (SHOTS=folder keeps the screenshots)
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import assert from "node:assert/strict";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/arcula");
const port = Number(process.env.E2E_PORT || 18801);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const dir = mkdtempSync(join(tmpdir(), "arcula-workspace-"));
const env = { ...process.env, ARCULA_DB: join(dir, "arcula.db"), ARCULA_DATA_DIR: dir, ARCULA_BOTS: "1" };
const cli = (...args) => execFileSync(binary, args, { env, encoding: "utf8" });
cli("init");
const server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
await new Promise((r) => setTimeout(r, 1500));

let key;
async function tool(name, args) {
  const response = await fetch(url + "/mcp", {
    method: "POST",
    headers: { authorization: `Bearer ${key}`, "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } }),
  });
  const { result } = await response.json();
  if (result.isError) throw new Error(`${name}: ${result.content[0].text}`);
  return JSON.parse(result.content[0].text);
}

let browser;
let page;
try {
  if (shots) mkdirSync(shots, { recursive: true });
  browser = await chromium.launch({ headless: true });
  const context = await browser.newContext({ locale: "en-GB", viewport: { width: 1280, height: 800 } });
  page = await context.newPage();
  const shot = (name) => shots && page.screenshot({ path: join(shots, `${name}.png`) });
  const path = () => new URL(page.url()).pathname;

  // A visitor opening `/` (with the parameters a proxy adds on return) is asked to sign in, and `next` is `/`.
  await page.goto(url + "/?code=abc&state=xyz");
  assert.equal(path(), "/mem");
  assert.match(page.url(), /next=%2F$/, page.url());
  await page.fill('form[action="/onboarding"] input[name="account"]', "essai");
  const accept = page.locator('form[action="/onboarding"] input[name="accept"]');
  if (await accept.count()) await accept.check();
  await page.click('form[action="/onboarding"] button[type="submit"]');
  await page.waitForLoadState("networkidle");

  // Signed in: `/` is the workspace; `/mem` without a page asked goes there too.
  await page.goto(url + "/");
  await page.locator("#app .shell").waitFor();
  assert.equal(path(), "/");
  await page.goto(url + "/mem");
  await page.locator("#app .shell").waitFor();
  assert.equal(path(), "/", "the default landing after sign-in is the workspace");
  // A page that was asked for is honoured; anything that is not a local path is not.
  await page.goto(url + "/mem?next=%2Fmem%2Fapp%2Fbases");
  assert.equal(path(), "/mem/app/bases");
  await page.goto(url + "/mem?next=https%3A%2F%2Fexample.test%2F");
  await page.locator("#app .shell").waitFor();
  assert.equal(new URL(page.url()).origin, url);

  // Home from the memory interface returns to the workspace; the switch is the same in both.
  await page.goto(url + "/mem/app");
  const memSwitch = page.locator("nav.switch");
  assert.equal(await memSwitch.locator("a.switch-link[aria-current=page]").textContent(), "Memory");
  await shot("memory-standalone-1280");
  await page.setViewportSize({ width: 390, height: 800 });
  await shot("memory-standalone-390");
  await page.emulateMedia({ colorScheme: "dark" });
  await shot("memory-standalone-390-dark");
  await page.emulateMedia({ colorScheme: "light" });
  await page.setViewportSize({ width: 1280, height: 800 });
  await memSwitch.getByRole("link", { name: "Home" }).click();
  await page.locator("#app .shell").waitFor();
  assert.equal(path(), "/");
  assert.equal(await page.locator("nav.switch a.switch-link[aria-current=page]").textContent(), "Home");

  // Seed data and open a space in the workspace.
  key = cli("key", "create", "essai", "--label", "e2e").match(/\b[A-Za-z0-9_-]{32,}\b/)[0];
  await tool("space_create", { name: "jardin", label: "Jardin" });
  await tool("remember", { space: "jardin", text: "Planter les tomates en mai, après les gelées." });
  await tool("file_put", { space: "jardin", name: "plan.md", mime: "text/markdown", base64: Buffer.from("Plan du potager d'essai").toString("base64") });
  await page.goto(url + "/");
  await page.locator(".tree-item", { hasText: "Jardin" }).first().click();
  await page.waitForFunction(() => location.hash.startsWith("#/s/jardin"));
  await shot("workspace-chat");

  // Memory: the notes of the space in the right pane, without a second top bar.
  await page.locator("#tab-memory").click();
  assert.match(page.url(), /#\/s\/jardin\/memory$/);
  const memory = page.frameLocator('iframe[title="Memory of this space"]');
  await memory.getByText("Planter les tomates").waitFor();
  assert.equal(await memory.locator("header.top").count(), 0, "no second navigation in the pane");
  await shot("workspace-memory");

  // Files: the folder of the space, its preview, and the attachment itself open in the pane.
  await page.locator("#tab-files").click();
  const files = page.frameLocator('iframe[title^="Folders, files"]');
  await files.getByText("plan.md").first().waitFor();
  await files.getByText("plan.md").first().click();
  await files.getByText("Close preview").waitFor();
  await files.locator("dd", { hasText: "23 B" }).waitFor();
  const open = files.getByRole("link", { name: /^Open/ }).first();
  await open.click();
  await files.getByText("Plan du potager d'essai").waitFor();
  await shot("workspace-files");

  // Deep link: a reload comes back to the same space and tab.
  await page.reload();
  await page.locator("#tab-files[aria-selected=true]").waitFor();
  assert.match(page.url(), /#\/s\/jardin\/files$/);

  // Tickets: the board of the memory interface, in kanban and in list, drag and keyboard alternative.
  await tool("card_add", { space: "jardin", title: "Tailler les rosiers" });
  await page.locator("#tab-tickets").click();
  const board = page.frameLocator('iframe[title^="Tickets board"]');
  await board.locator(".kcol[data-state=a_faire] .kcard", { hasText: "Tailler les rosiers" }).waitFor();
  await board.locator("details.kadd summary").click();
  await board.locator("details.kadd input[name=title]").fill("Arroser le potager");
  await board.locator("details.kadd button").click();
  await board.locator(".kcard", { hasText: "Arroser le potager" }).first().waitFor();
  await shot("workspace-tickets-kanban");
  // The keyboard alternative: the "Move to" menu.
  const card = () => board.locator(".kcard", { hasText: "Arroser le potager" }).first();
  await card().locator("details.kmove summary").focus();
  await page.keyboard.press("Enter");
  await card().getByRole("button", { name: "Doing" }).click();
  await board.locator(".kcol[data-state=en_cours] .kcard", { hasText: "Arroser le potager" }).waitFor();
  // Drag and drop to another column (one column at a time in the pane: drop on its tab).
  await board.locator(".kpick button[data-state=a_faire]").click();
  await board.locator(".kcol[data-state=a_faire] .kcard", { hasText: "Tailler les rosiers" })
    .dragTo(board.locator(".kpick button[data-state=en_cours]"), { steps: 12 });
  await board.locator(".kpick button[data-state=en_cours]").click();
  await board.locator(".kcol[data-state=en_cours] .kcard", { hasText: "Tailler les rosiers" }).waitFor({ timeout: 5000 });
  // List view, filtered by state.
  await board.getByRole("link", { name: "List" }).click();
  await board.locator("ul.klist .kcard").nth(1).waitFor();
  assert.equal(await board.locator("ul.klist .kcard").count(), 2);
  await board.locator(".kstates").getByRole("link", { name: /Done/ }).click();
  await board.locator(".kstates a[aria-current=true]", { hasText: "Done" }).waitFor();
  assert.equal(await board.locator("ul.klist .kcard").count(), 0);
  await shot("workspace-tickets-list");
  // The change survives a reload of the whole workspace.
  await page.reload();
  const again = page.frameLocator('iframe[title^="Tickets board"]');
  await again.getByRole("link", { name: "Kanban" }).click();
  await again.locator(".kpick button[data-state=en_cours]").click();
  await again.locator(".kcol[data-state=en_cours] .kcard", { hasText: "Arroser le potager" }).waitFor();

  // Phone width: the pane is a full-screen tab, no horizontal scroll, both themes.
  await page.setViewportSize({ width: 390, height: 800 });
  for (const theme of ["light", "dark"]) {
    await page.emulateMedia({ colorScheme: theme });
    for (const tab of ["chat", "memory", "files", "tickets"]) {
      await page.locator(`#tab-${tab}`).click();
      await page.waitForTimeout(400);
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth > innerWidth + 1);
      assert.equal(overflow, false, `${tab} at 390 px (${theme}) scrolls sideways`);
      await shot(`phone-${tab}-${theme}`);
    }
  }
  console.log("workspace e2e: ok");
} catch (error) {
  if (shots && page) await page.screenshot({ path: join(shots, "failure.png") }).catch(() => {});
  throw error;
} finally {
  await browser?.close();
  server.kill();
  rmSync(dir, { recursive: true, force: true });
}
