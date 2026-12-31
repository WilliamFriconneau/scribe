// SPDX-License-Identifier: AGPL-3.0-only
// End-to-end check of live folder-tree updates (#336) on a throwaway instance with invented
// folders: one browser session stays open, MCP moves, renames and retires folders, and the tree
// catches up without a reload, keeping expanded rows, selection and scroll. Also checks the
// retired-folder page at desktop and phone widths, light, dark and large text, in French.
//
//   node tree-live.mjs ../../target/debug/scribe      (SHOTS=<dir> keeps screenshots)
import { skipOnboarding } from "./skip-onboarding.mjs";
import { spawn, execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import { randomBytes } from "node:crypto";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/scribe");
const port = Number(process.env.E2E_PORT || 18856);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const SECRET = randomBytes(18).toString("hex");
const dir = mkdtempSync(join(tmpdir(), "scribe-tree-live-"));
const env = {
  ...process.env,
  ARCULA_DB: join(dir, "arcula.db"),
  ARCULA_DATA_DIR: dir,
  ARCULA_BOTS: "1",
  ARCULA_BOTS_AUTH: "local",
  ARCULA_BOTS_LOCAL_TOKEN: SECRET,
  ARCULA_BOTS_LOCAL_ACCOUNT: "essai",
  ARCULA_BOTS_GENERAL_SPACE: "assistants",
};
const cli = (...args) => execFileSync(binary, args, { env, encoding: "utf8" });
cli("init");
cli("account", "create", "essai");
const key = cli("key", "create", "essai", "--label", "e2e").match(/\b[A-Za-z0-9_-]{32,}\b/)[0];
const server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
await new Promise((r) => setTimeout(r, 1500));

async function tool(name, args) {
  const response = await fetch(`${url}/mcp`, {
    method: "POST",
    headers: { authorization: `Bearer ${key}`, "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } }),
  });
  const { result } = await response.json();
  if (result.isError) throw new Error(`${name}: ${result.content[0].text}`);
  return JSON.parse(result.content[0].text);
}

const FOLDERS = [
  ["assistants", "Assistants"],
  ["workshop", "Travaux"],
  ["workshop-a", "Étagère", "workshop"],
  ["workshop-b", "Établi", "workshop"],
  ["house", "Foyer"],
  ["house-garden", "Jardin", "house"],
  ["house-garden-bed", "Potager surélevé", "house-garden"],
  ["house-kitchen", "Cuisine", "house"],
  ...Array.from({ length: 18 }, (_, at) => [`house-room-${at}`, `Pièce ${String(at + 1).padStart(2, "0")}`, "house"]),
];
for (const [name, label, parent] of FOLDERS) await tool("space_create", { name, label, ...(parent ? { parent } : {}) });

const failures = [];
let checks = 0;
const ok = (condition, message) => {
  checks += 1;
  if (!condition) failures.push(message);
};

async function section(name, fn) {
  try {
    await fn();
  } catch (error) {
    failures.push(`${name} section stopped: ${String(error.message).split("\n").slice(0, 3).join(" ")}`);
  }
}

let browser;
try {
  if (shots) mkdirSync(shots, { recursive: true });
  browser = await chromium.launch({ headless: true });
  skipOnboarding(browser);
  const shoot = async (page, name) => {
    if (!shots) return;
    await page.evaluate(() => document.fonts?.ready);
    await page.screenshot({ path: join(shots, `${name}.png`) });
  };

  async function openPage({ width = 1440, height = 900, scheme = "light", lang = "fr", mobile = false, largeText = 0, route = "" } = {}) {
    const context = await browser.newContext({
      viewport: { width, height },
      colorScheme: scheme,
      locale: lang === "fr" ? "fr-FR" : "en-US",
      reducedMotion: "reduce",
      ...(mobile ? { hasTouch: true, isMobile: true } : {}),
    });
    await context.addInitScript((code) => {
      try {
        localStorage.setItem("scribe.ui.lang", code);
      } catch {
        /* storage blocked */
      }
    }, lang);
    const page = await context.newPage();
    page.errors = [];
    page.on("pageerror", (error) => page.errors.push(error.message));
    page.on("console", (message) => message.type() === "error" && !/Failed to load resource/.test(message.text()) && page.errors.push(message.text()));
    if (largeText) {
      const cdp = await context.newCDPSession(page);
      await cdp.send("Page.setFontSizes", { fontSizes: { standard: largeText, fixed: largeText } });
    }
    await page.goto(`${url}/#token=${SECRET}`);
    await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
    await page.goto(`${url}/${route || "#/"}`);
    await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
    if (!route || route === "#/") await page.locator(".sidebar").waitFor({ state: "visible" });
    return { context, page };
  }

  async function horizontalOverflow(page) {
    return page.evaluate(() => document.documentElement.scrollWidth > innerWidth + 1);
  }

  // ---- desktop: a selected folder moves and is renamed through MCP, then is retired ------------
  await section("desktop live", async () => {
    const { context, page } = await openPage({ route: "#/f/house-garden-bed/chat" });
    const tree = page.locator(".sidebar .tree");
    await page.locator('.sidebar .trow[data-id="house-garden-bed"]').waitFor({ state: "visible" });
    // A second branch is open: its open state must survive the live refresh.
    const workshop = page.locator('.sidebar .trow[data-id="workshop"]');
    ok((await workshop.getAttribute("aria-expanded")) === "true", "desktop: Travaux starts expanded");
    await tree.evaluate((el) => { el.scrollTop = Math.min(180, el.scrollHeight - el.clientHeight); });
    const before = await page.evaluate(() => {
      window.__treeLiveMarker = `marker-${Date.now()}`;
      const box = document.querySelector(".sidebar .tree");
      const selected = document.querySelector('.sidebar .trow[aria-selected="true"]');
      return { marker: window.__treeLiveMarker, scroll: box.scrollTop, selected: selected?.dataset.id, overflow: box.scrollHeight > box.clientHeight };
    });
    ok(before.selected === "house-garden-bed", "desktop: the open folder is selected in the tree");
    ok(before.overflow, "desktop: the tree is long enough to scroll");

    const started = Date.now();
    await tool("space_move", { name: "house-garden-bed", label: "Potager surélevé", parent: "workshop" });
    await page.waitForFunction(() => {
      const row = document.querySelector('.sidebar .trow[data-id="house-garden-bed"]');
      return row && row.getAttribute("aria-level") === "2" && row.textContent.includes("Potager surélevé");
    }, null, { timeout: 2000 });
    const elapsed = Date.now() - started;
    ok(elapsed <= 2000, `desktop: the move reached the tree within 2 s (${elapsed} ms)`);

    const after = await page.evaluate(() => {
      const box = document.querySelector(".sidebar .tree");
      const rows = [...document.querySelectorAll(".sidebar .trow")].map((row) => row.dataset.id);
      const selected = document.querySelector('.sidebar .trow[aria-selected="true"]');
      const workshopRow = document.querySelector('.sidebar .trow[data-id="workshop"]');
      const crumbs = [...document.querySelectorAll(".crumbs .c")].map((el) => el.textContent.trim());
      return {
        marker: window.__treeLiveMarker,
        scroll: box.scrollTop,
        selected: selected?.dataset.id,
        workshopExpanded: workshopRow?.getAttribute("aria-expanded"),
        houseExpanded: document.querySelector('.sidebar .trow[data-id="house"]')?.getAttribute("aria-expanded"),
        workshopAt: rows.indexOf("workshop"),
        bedAt: rows.indexOf("house-garden-bed"),
        crumbs,
        lastCrumb: document.querySelector(".crumbs .c.last")?.textContent.trim(),
        hash: location.hash,
        title: document.title,
      };
    });
    ok(after.marker === before.marker, "desktop: the page was not reloaded");
    ok(after.selected === "house-garden-bed", "desktop: selection is kept after the move");
    ok(after.workshopExpanded === "true" && after.houseExpanded === "true", "desktop: expanded folders stay expanded");
    ok(after.bedAt === after.workshopAt + 1, `desktop: the moved folder now sits under Workshop (${after.workshopAt} -> ${after.bedAt})`);
    ok(Math.abs(after.scroll - before.scroll) <= 1, `desktop: scroll is kept (${before.scroll} -> ${after.scroll})`);
    ok(after.lastCrumb === "Potager surélevé" && after.crumbs.includes("Travaux") && !after.crumbs.includes("Jardin"), `desktop: the breadcrumb follows the move (${after.crumbs.join(" / ")})`);
    ok(after.title.startsWith("Potager surélevé"), `desktop: the page title follows the rename (${after.title})`);
    ok(after.hash === "#/f/house-garden-bed/chat", "desktop: the open route did not change");
    ok(page.errors.length === 0, `desktop: no page error ${page.errors.slice(0, 2).join(" | ")}`);

    // Retiring the open folder replaces the screen with a sentence and a way back to its parent.
    const retireStarted = Date.now();
    await tool("space_retire", { space: "house-garden-bed" });
    await page.waitForFunction(() => document.querySelector(".status-page h2")?.textContent.trim() === "Dossier retiré", null, { timeout: 2000 });
    ok(Date.now() - retireStarted <= 2000, `desktop: retirement reached the open page within 2 s (${Date.now() - retireStarted} ms)`);
    const retired = await page.evaluate(() => ({
      marker: window.__treeLiveMarker,
      title: document.querySelector(".status-page h2")?.textContent.trim(),
      text: document.querySelector(".status-page p")?.textContent.trim(),
      action: document.querySelector(".status-page a")?.textContent.trim(),
      href: document.querySelector(".status-page a")?.getAttribute("href"),
      row: Boolean(document.querySelector('.sidebar .trow[data-id="house-garden-bed"]')),
    }));
    ok(retired.marker === before.marker, "desktop: retirement did not reload the page");
    ok(retired.title === "Dossier retiré", `desktop: the retired page says so (${retired.title})`);
    ok(retired.text.includes("Potager surélevé") && retired.text.includes("retiré"), `desktop: it names the retired folder (${retired.text})`);
    ok(retired.action === "Revenir dans « Travaux »" && retired.href === "#/f/workshop", `desktop: it offers the former parent (${retired.action} -> ${retired.href})`);
    ok(!retired.row, "desktop: the retired folder left the sidebar tree");
    ok(page.errors.length === 0, `desktop: no page error after retirement ${page.errors.slice(0, 2).join(" | ")}`);
    await shoot(page, "1440-light-retired");
    await context.close();
  });

  // ---- phone width: a rename through MCP updates the visible tree without a reload -------------
  await section("phone live", async () => {
    const { context, page } = await openPage({ width: 390, height: 844, mobile: true, route: "#/" });
    const row = page.locator('.sidebar .trow[data-id="house-kitchen"]');
    await row.waitFor({ state: "visible" });
    ok((await row.innerText()).includes("Cuisine"), "phone: the folder starts under its old name");
    await page.evaluate(() => { window.__treeLiveMarker = `phone-${Date.now()}`; });
    await tool("space_move", { name: "house-kitchen", label: "Cuisine d'été" });
    await page.waitForFunction(() => document.querySelector('.sidebar .trow[data-id="house-kitchen"]')?.textContent.includes("Cuisine"), null, { timeout: 2000 });
    const after = await page.evaluate(() => ({ marker: window.__treeLiveMarker, hash: location.hash }));
    ok(after.marker.startsWith("phone-"), "phone: the page was not reloaded");
    ok(after.hash === "#/", "phone: the tree page stays open");
    ok(!(await horizontalOverflow(page)), "phone: no horizontal overflow on the live tree");
    ok(page.errors.length === 0, `phone: no page error ${page.errors.slice(0, 2).join(" | ")}`);
    await context.close();
  });

  // ---- retired page at desktop dark, desktop and phone large text, and phone light -------------
  for (const item of [
    { name: "1440-dark-retired", width: 1440, height: 900, scheme: "dark", lang: "fr", mobile: false, largeText: 0 },
    { name: "1440-large-retired", width: 1440, height: 900, scheme: "light", lang: "fr", mobile: false, largeText: 24 },
    { name: "390-light-retired", width: 390, height: 844, scheme: "light", lang: "fr", mobile: true, largeText: 0 },
    { name: "390-large-retired", width: 390, height: 844, scheme: "light", lang: "fr", mobile: true, largeText: 24 },
  ]) {
    await section(item.name, async () => {
      const { context, page } = await openPage({ ...item, route: "#/f/house-garden-bed/chat" });
      await page.waitForFunction(() => document.querySelector(".status-page h2")?.textContent.trim() === "Dossier retiré", null, { timeout: 4000 });
      const view = await page.evaluate(() => ({
        title: document.querySelector(".status-page h2")?.textContent.trim(),
        text: document.querySelector(".status-page p")?.textContent.trim(),
        action: document.querySelector(".status-page a")?.textContent.trim(),
        href: document.querySelector(".status-page a")?.getAttribute("href"),
        scroll: document.documentElement.scrollWidth > innerWidth + 1,
        actionVisible: (() => {
          const box = document.querySelector(".status-page a")?.getBoundingClientRect();
          return Boolean(box && box.width > 0 && box.height > 0 && box.left >= -1 && box.right <= innerWidth + 1 && box.bottom <= innerHeight + 1);
        })(),
        body: (() => {
          const box = document.querySelector(".status-page")?.getBoundingClientRect();
          return box ? box.left >= -1 && box.right <= innerWidth + 1 : false;
        })(),
      }));
      ok(view.title === "Dossier retiré", `${item.name}: retired title`);
      ok(view.text.includes("Potager surélevé"), `${item.name}: retired folder named (${view.text})`);
      ok(view.action === "Revenir dans « Travaux »" && view.href === "#/f/workshop", `${item.name}: former parent offered`);
      ok(!view.scroll && view.actionVisible && view.body, `${item.name}: page and action stay inside the screen`);
      ok(page.errors.length === 0, `${item.name}: no page error ${page.errors.slice(0, 2).join(" | ")}`);
      await shoot(page, item.name);
      await context.close();
    });
  }
} finally {
  await browser?.close();
  server.kill();
}

if (failures.length) {
  console.error(`${failures.length} failure(s) out of ${checks} checks:`);
  for (const failure of failures) console.error(`- ${failure}`);
  process.exit(1);
}
console.log(`tree-live: ${checks} checks passed`);
