// SPDX-License-Identifier: AGPL-3.0-only
// End-to-end check of the Scribe 2 frame (crates/server/assets/bots/ui) on a throwaway
// instance in the local single-user mode, with invented folders.
//
//   node ui-frame.mjs ../../target/debug/scribe
//   SHOTS=/some/dir  keeps screenshots (dark and light, desktop and phone)
//   AXE_PATH=/path/to/axe.min.js  uses a local axe-core; otherwise the pinned cdnjs URL is fetched
//
// Asserts: one panel width on every tab and after a reload, a tab strip that never wraps, no
// horizontal overflow at 1440, 1280, 390 and 360 px, no large radius around more than one line
// of text, keyboard use of the tree and the tabs, theme and language switches, phone pages,
// deep links, no serious accessibility violation reported by axe-core, and, with large text,
// nothing clipped, covered or printed as "null", a raw key or an untranslated word.
import { skipOnboarding } from "./skip-onboarding.mjs";
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import { randomBytes } from "node:crypto";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/scribe");
const port = Number(process.env.E2E_PORT || 18821);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const SECRET = randomBytes(18).toString("hex");
const dir = mkdtempSync(join(tmpdir(), "scribe-ui-frame-"));
const env = {
  ...process.env,
  ARCULA_DB: join(dir, "arcula.db"),
  ARCULA_DATA_DIR: dir,
  ARCULA_BOTS: "1",
  ARCULA_BOTS_AUTH: "local",
  ARCULA_BOTS_LOCAL_TOKEN: SECRET,
  ARCULA_BOTS_LOCAL_ACCOUNT: "essai",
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

const failures = [];
let checks = 0;
const ok = (condition, message) => {
  checks += 1;
  if (!condition) failures.push(message);
};

// Invented data: three roots, a deep chain, one very long name, 40 siblings for scrolling.
const FOLDERS = [
  ["household", "Household"], ["household-garden", "Garden", "household"], ["household-bed", "Spring vegetable bed", "household-garden"],
  ["household-kitchen", "Kitchen", "household"], ["work", "Work"], ["work-projects", "Projects", "work"],
  ["work-alpha", "Alpha", "work-projects"], ["work-alpha-doc", "Documentation", "work-alpha"],
  ["work-alpha-doc-api", "Programming interface", "work-alpha-doc"],
  ["personal", "A folder whose name is deliberately very very long to check the truncation in the tree and in the breadcrumb"],
  ...Array.from({ length: 40 }, (_, at) => [`folder-${at}`, `Folder ${String(at).padStart(2, "0")}`, "personal"]),
];
for (const [name, label, parent] of FOLDERS) await tool("space_create", { name, label, ...(parent ? { parent } : {}) });

const TABS = ["memory", "files", "todo", "laws", "truths", "config"];
const SIZES = [[1440, 900], [1280, 800], [390, 844], [360, 800]];
const ROUTES = ["#/", "#/f/household", "#/f/household/status", "#/f/household/plan", ...TABS.map((tab) => `#/f/household-garden/${tab}`), "#/f/work-alpha-doc-api/laws", "#/f/personal/memory", "#/connections", "#/files", "#/settings", "#/f/missing", "#/nowhere"];

async function measure(page) {
  return page.evaluate(() => {
    const vw = innerWidth;
    const overflowing = [...document.querySelectorAll("body *")].filter((el) => {
      const box = el.getBoundingClientRect();
      if (!box.width || box.right <= vw + 1) return false;
      if (el.closest(".tooltip,.toasts,.scrim,.popover,.tabs")) return false;
      // A strip that scrolls on purpose (filter and suggestion chips) may hold wider children.
      for (let up = el.parentElement; up && up !== document.body; up = up.parentElement) {
        if (/auto|scroll/.test(getComputedStyle(up).overflowX) && up.scrollWidth > up.clientWidth + 1 && up.getBoundingClientRect().right <= vw + 1) return false;
      }
      return getComputedStyle(el).position !== "fixed" && getComputedStyle(el).visibility !== "hidden";
    }).map((el) => `${el.tagName.toLowerCase()}.${String(el.className).slice(0, 24)}`);
    const strip = document.querySelector(".itabs .tabs");
    const rows = strip ? new Set([...strip.children].map((c) => Math.round(c.getBoundingClientRect().top))).size : 1;
    const panel = document.querySelector(".inspector");
    const lineOf = (el) => parseFloat(getComputedStyle(el).lineHeight) || 20;
    const bigRadius = [...document.querySelectorAll("body *")].filter((el) => {
      const cs = getComputedStyle(el);
      const radius = parseFloat(cs.borderTopLeftRadius) || 0;
      if (radius <= 12 || el.matches(".switch,.btn.circular,.dot,.badge")) return false;
      const box = el.getBoundingClientRect();
      return box.width > 0 && el.textContent.trim() && box.height > lineOf(el) * 1.8;
    }).length;
    const tall = [...document.querySelectorAll(".chip,.badge,.status,.tab")].filter((el) => {
      const box = el.getBoundingClientRect();
      return box.width && box.height > 46;
    }).length;
    return { scrollOverflow: document.documentElement.scrollWidth > vw, overflowing: overflowing.slice(0, 3), rows, panelWidth: panel && panel.getBoundingClientRect().width > 0 ? Math.round(panel.getBoundingClientRect().width) : 0, bigRadius, tall };
  });
}

async function hashIs(page, expected, prefix = false) {
  try {
    await page.waitForFunction(([want, starts]) => (starts ? location.hash.startsWith(want) : location.hash === want), [expected, prefix], { timeout: 5000 });
  } catch {
    throw new Error(`expected hash ${expected}, got ${page.url()}`);
  }
}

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

  // ---- geometry on every route, size and theme ------------------------------------------
  for (const [width, height] of SIZES) {
    for (const scheme of ["light", "dark"]) {
      const context = await browser.newContext({ viewport: { width, height }, colorScheme: scheme, locale: "fr-FR" });
      const page = await context.newPage();
      const errors = [];
      page.on("pageerror", (error) => errors.push(error.message));
      page.on("console", (message) => message.type() === "error" && !/Failed to load resource/.test(message.text()) && errors.push(message.text()));
      await page.goto(`${url}/#token=${SECRET}`);
      await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
      const widths = {};
      for (const route of ROUTES) {
        await page.goto(`${url}/${route}`);
        await page.waitForTimeout(150);
        await page.locator("#app[data-page]").waitFor();
        const tag = `${width}x${height} ${scheme} ${route}`;
        const m = await measure(page);
        ok(!m.scrollOverflow && !m.overflowing.length, `horizontal overflow ${tag} ${JSON.stringify(m.overflowing)}`);
        ok(m.rows <= 1, `tab strip wraps ${tag}`);
        ok(m.bigRadius === 0, `large radius around several lines ${tag}`);
        ok(m.tall === 0, `chip, badge or tab taller than one line ${tag}`);
        if (width >= 981 && /household-garden\/(memory|files|todo|laws|truths|config)$/.test(route)) widths[route] = m.panelWidth;
        if (shots && scheme === "light" && ["#/", "#/f/household-garden/memory", "#/f/household-garden/todo", "#/settings"].includes(route)) await page.screenshot({ path: join(shots, `${width}-${scheme}-${route.replace(/[^a-z0-9]+/gi, "_")}.png`) });
        if (shots && scheme === "dark" && ["#/f/household-garden/memory"].includes(route)) await page.screenshot({ path: join(shots, `${width}-${scheme}-${route.replace(/[^a-z0-9]+/gi, "_")}.png`) });
      }
      if (width >= 981) {
        const values = new Set(Object.values(widths));
        ok(values.size === 1 && !values.has(0), `panel width differs between tabs at ${width}: ${JSON.stringify(widths)}`);
      }
      ok(errors.length === 0, `script or console errors at ${width}x${height} ${scheme}: ${errors.slice(0, 2).join(" | ")}`);
      await context.close();
    }
  }

  // ---- desktop behaviour -------------------------------------------------------------------
  await section("desktop", async () => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: "light", locale: "fr-FR" });
    const page = await context.newPage();
    await page.goto(`${url}/#token=${SECRET}`);
    await page.locator("#app .sidebar [role=treeitem]").first().waitFor();
    ok(!page.url().includes("token="), "the token leaves the address bar");

    // keyboard: tree
    const first = page.locator("[role=treeitem]").first();
    await first.focus();
    await page.keyboard.press("ArrowDown");
    const focused = await page.evaluate(() => document.activeElement?.getAttribute("role"));
    ok(focused === "treeitem", "arrow keys move inside the tree");
    await page.locator('[role=treeitem][data-id="household"]').focus();
    await page.keyboard.press("Enter");
    await hashIs(page, "#/f/household");
    // The hash changes before the tree is rendered again: wait for the selection itself.
    const selected = await page.locator('[role=treeitem][data-id="household"][aria-selected=true]').waitFor({ timeout: 10000 }).then(() => true, () => false);
    ok(selected, "Enter selects the folder");
    await page.keyboard.press("ArrowLeft");
    ok((await page.locator('[role=treeitem][data-id="household"]').getAttribute("aria-expanded")) === "false", "Left collapses");
    await page.keyboard.press("ArrowRight");
    ok((await page.locator('[role=treeitem][data-id="household"]').getAttribute("aria-expanded")) === "true", "Right expands");
    await page.keyboard.press("ArrowRight");
    ok((await page.evaluate(() => document.activeElement?.dataset.id)) === "household-garden", "Right on an open node enters it");

    // keyboard: tabs
    await page.goto(`${url}/#/f/household/memory`);
    await page.locator('.itabs [role=tab][aria-selected=true]').waitFor();
    await page.locator('.itabs [role=tab][aria-selected=true]').focus();
    await page.keyboard.press("ArrowRight");
    await hashIs(page, "#/f/household/files");
    ok((await page.locator('.itabs [role=tab][aria-selected=true]').getAttribute("data-tab")) === "files", "Right arrow activates the next tab");
    await page.keyboard.press("End");
    await hashIs(page, "#/f/household/config");
    await page.keyboard.press("Home");
    await hashIs(page, "#/f/household/status");
    ok((await page.locator(".itabs [role=tab]:visible").count()) === 8, "eight tabs");
    const names = await page.locator(".itabs [role=tab]").evaluateAll((els) => els.map((el) => el.textContent.trim().replace(/\s+/g, " ")));
    ok(names.join("|") === "État|Plan|Mémoire|Fichiers|Todo|Lois|Vérités|Config", `tab names in French: ${names.join("|")}`);

    // one panel width: keyboard resize on the splitter, kept on every tab and after a reload
    const splitter = page.locator('[role=separator]');
    const width0 = (await page.locator(".inspector").boundingBox()).width;
    await splitter.focus();
    await page.keyboard.press("ArrowLeft");
    await page.keyboard.press("ArrowLeft");
    const width1 = (await page.locator(".inspector").boundingBox()).width;
    ok(Math.round(width1 - width0) === 32, `the splitter arrows change the width by 16 px each (${width0} to ${width1})`);
    await page.keyboard.press("Home");
    ok(Math.round((await page.locator(".inspector").boundingBox()).width) === 340, "Home goes to the minimum");
    await page.keyboard.press("End");
    ok(Math.round((await page.locator(".inspector").boundingBox()).width) <= 720, "End stays under the maximum");
    await page.keyboard.press("Home");
    await page.keyboard.press("ArrowLeft");
    const kept = Math.round((await page.locator(".inspector").boundingBox()).width);
    for (const tab of TABS) {
      await page.goto(`${url}/#/f/household/${tab}`);
      await page.locator('.itabs [role=tab][aria-selected=true]').waitFor();
      ok(Math.round((await page.locator(".inspector").boundingBox()).width) === kept, `panel width kept on ${tab}`);
    }
    await page.reload();
    await page.locator(".inspector").waitFor();
    ok(Math.round((await page.locator(".inspector").boundingBox()).width) === kept, "panel width kept after a reload");
    ok((await splitter.getAttribute("aria-valuenow")) === String(kept), "aria-valuenow follows the width");
    await page.setViewportSize({ width: 1100, height: 800 });
    const clamped = Math.round((await page.locator(".inspector").boundingBox()).width);
    ok(clamped >= 340 && clamped <= kept && 1100 - 272 - clamped >= 340, `the width is clamped to what the window affords (${clamped})`);
    await page.setViewportSize({ width: 1440, height: 900 });

    // deep link and last tab remembered
    await page.goto(`${url}/#/f/work-alpha/laws`);
    ok((await page.locator('.itabs [role=tab][aria-selected=true]').getAttribute("data-tab")) === "laws", "a deep link opens its tab");
    await page.goto(`${url}/#/f/work-alpha-doc-api`);
    ok((await page.locator('.itabs [role=tab][aria-selected=true]').getAttribute("data-tab")) === "laws", "the panel keeps its tab when another folder without sub-folders is chosen");
    await page.goto(`${url}/#/f/work`);
    ok((await page.locator('.itabs [role=tab][aria-selected=true]').getAttribute("data-tab")) === "status", "a folder with sub-folders opens on the live status by default");
    await page.locator('[role=treeitem][data-id="work"]').click();
    await hashIs(page, "#/f/work");
    ok(await page.locator('[role=treeitem][data-id="work-alpha"]').count() > 0, "the tree reveals the ancestors of the selected folder");

    // theme
    const bodyBg = () => page.evaluate(() => getComputedStyle(document.body).backgroundColor);
    const lightBg = await bodyBg();
    await page.locator("#main-menu-btn").click();
    await page.getByRole("menuitemradio", { name: "Sombre" }).click();
    ok((await page.evaluate(() => document.documentElement.dataset.theme)) === "dark", "the dark choice is set on the root");
    ok((await bodyBg()) !== lightBg, "the colours change");
    await page.reload();
    ok((await page.evaluate(() => document.documentElement.dataset.theme)) === "dark", "the theme choice is kept after a reload");
    if (shots) await page.screenshot({ path: join(shots, "1440-dark-explicit-theme.png") });
    await page.locator("#main-menu-btn").click();
    await page.getByRole("menuitemradio", { name: "Comme le système" }).click();
    ok((await page.evaluate(() => document.documentElement.dataset.theme)) === undefined, "auto removes the explicit theme");
    await page.emulateMedia({ colorScheme: "dark" });
    ok((await bodyBg()) !== lightBg, "auto follows the system preference");
    await page.emulateMedia({ colorScheme: "light" });
    // forced colours and reduced motion render without script errors
    await page.emulateMedia({ forcedColors: "active", reducedMotion: "reduce" });
    await page.locator(".inspector").waitFor();
    if (shots) await page.screenshot({ path: join(shots, "1440-forced-colors.png") });
    await page.emulateMedia({ forcedColors: "none", reducedMotion: "no-preference" });

    // language
    await page.locator("#main-menu-btn").click();
    await page.getByRole("menuitemradio", { name: "English" }).click();
    await page.locator('.itabs [data-tab="memory"]').waitFor();
    ok((await page.evaluate(() => document.documentElement.lang)) === "en", "the page language follows the switch");
    const english = await page.locator(".itabs [role=tab]").evaluateAll((els) => els.map((el) => el.textContent.trim().replace(/\s+/g, " ")));
    ok(english.join("|") === "Status|Plan|Memory|Files|Todo|Laws|Truths|Config", `English tab names: ${english.join("|")}`);
    await page.reload();
    ok((await page.locator(".side-label").textContent()).trim() === "Folders", "the language is kept after a reload");
    await page.goto(`${url}/#/settings`);
    await page.getByRole("radio", { name: "Français" }).click();
    await page.locator(".side-label", { hasText: "Dossiers" }).waitFor();
    ok(true, "language switch from the settings page");

    // search
    await page.keyboard.press("Control+k");
    await page.getByRole("combobox").fill("alpha");
    await page.keyboard.press("Enter");
    await hashIs(page, "#/f/work-alpha", true);
    ok(true, "Ctrl K search opens a folder");

    // legacy interface still reachable
    const legacy = await page.goto(`${url}/legacy`);
    ok(legacy.status() === 200 && (await page.locator("#app .shell").count()) >= 0, "/legacy answers");
    await context.close();
  });

  // ---- phone ----------------------------------------------------------------------------------
  await section("phone", async () => {
    const context = await browser.newContext({ viewport: { width: 390, height: 844 }, colorScheme: "light", locale: "fr-FR", hasTouch: true, isMobile: true });
    const page = await context.newPage();
    await page.goto(`${url}/#token=${SECRET}`);
    await page.locator("[role=treeitem]").first().waitFor();
    ok((await page.locator(".sidebar").isVisible()) && !(await page.locator(".content").isVisible()), "the tree is the first page on a phone");
    ok(!(await page.locator(".tabbar").isVisible()), "no bottom bar on the tree page");
    await page.locator('[role=treeitem][data-id="household"]').click();
    await hashIs(page, "#/f/household");
    await page.locator(".tabbar").waitFor();
    ok(await page.locator(".tabbar").isVisible(), "the bottom bar shows in a folder");
    ok(!(await page.locator(".sidebar").isVisible()), "the folder is a second page");
    const small = await page.evaluate(() => [...document.querySelectorAll(".tabbar button,.btn,.back-btn,.trow,.nav-item")].filter((el) => {
      const box = el.getBoundingClientRect();
      return box.width && el.offsetParent !== null && (box.height < 43.5 || box.width < 43.5);
    }).map((el) => `${el.className} ${Math.round(el.getBoundingClientRect().width)}x${Math.round(el.getBoundingClientRect().height)}`));
    ok(small.length === 0, `touch targets under 44 px: ${small.slice(0, 4).join(", ")}`);
    await page.locator(".tabbar button", { hasText: "Todo" }).tap();
    await hashIs(page, "#/f/household/todo");
    await page.locator(".inspector").waitFor();
    ok(await page.locator(".inspector").isVisible() && !(await page.locator(".chat-pane").isVisible()), "a tab is a page on a phone");
    await page.locator(".tabbar button", { hasText: "Plus" }).click();
    await page.getByRole("dialog").waitFor();
    ok(await page.getByRole("dialog").getByText("Vérités").isVisible(), "More opens a sheet with the other tabs");
    const sheetIcons = await page.getByRole("dialog").locator(".row svg").evaluateAll((icons) => icons.map((svg) => svg.innerHTML));
    ok(sheetIcons.length > 5 && new Set(sheetIcons).size === sheetIcons.length, "every entry of the sheet has its own icon");
    await page.keyboard.press("Escape");
    await page.getByRole("dialog").waitFor({ state: "detached" });
    await page.locator(".phone-head .btn").first().click();
    await hashIs(page, "#/f/household");
    await page.locator(".back-btn").first().click();
    await hashIs(page, "#/");
    await page.locator(".sidebar").waitFor();
    ok(await page.locator(".sidebar").isVisible(), "Back returns to the tree");
    if (shots) {
      await page.screenshot({ path: join(shots, "390-light-tree.png") });
      await page.goto(`${url}/#/f/household-garden/todo`);
      await page.waitForTimeout(250);
      await page.screenshot({ path: join(shots, "390-light-todo.png") });
    }
    await context.close();
  });

  // ---- accessibility with axe-core ---------------------------------------------------------------
  {
    let axeSource = null;
    try {
      axeSource = process.env.AXE_PATH ? readFileSync(process.env.AXE_PATH, "utf8") : await (await fetch("https://cdnjs.cloudflare.com/ajax/libs/axe-core/4.10.2/axe.min.js")).text();
    } catch {
      console.log("axe-core unavailable (offline): accessibility scan skipped");
    }
    if (axeSource) {
      for (const [width, height, scheme] of [[1440, 900, "light"], [1440, 900, "dark"], [390, 844, "light"]]) {
        // The page policy forbids injected scripts; this scan context relaxes it for the test only.
        const context = await browser.newContext({ viewport: { width, height }, colorScheme: scheme, bypassCSP: true });
        const page = await context.newPage();
        await page.goto(`${url}/#token=${SECRET}`);
        await page.locator("[role=treeitem]").first().waitFor();
        for (const route of ["#/", "#/f/household-garden/memory", "#/f/household-garden/config", "#/settings", "#/connections"]) {
          await page.goto(`${url}/${route}`);
          await page.waitForTimeout(200);
          await page.addScriptTag({ content: axeSource });
          const result = await page.evaluate(() => axe.run(document, { runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"] } }));
          const bad = result.violations.filter((v) => ["critical", "serious"].includes(v.impact));
          ok(bad.length === 0, `axe ${width}x${height} ${scheme} ${route}: ${bad.map((v) => `${v.id}(${v.nodes.length}) ${v.nodes.slice(0, 2).map((n) => n.target.join(" ")).join(" | ")}`).join(", ")}`);
        }
        await context.close();
      }
    }
  }
  // ---- large text (150 %), stray values and wording, with some content -------------------------
  await section("large text", async () => {
    let csrf = null;
    const api = async (path, body) => {
      const headers = { authorization: `Bearer ${SECRET}`, "content-type": "application/json" };
      csrf ??= (await (await fetch(`${url}/api/bots/v1/session`, { headers })).json()).csrf;
      const response = await fetch(`${url}/api/bots/v1/${path}`, { method: "POST", headers: { ...headers, "x-csrf-token": csrf }, body: JSON.stringify(body) });
      if (!response.ok) throw new Error(`${path}: ${response.status} ${await response.text()}`);
      return response.json();
    };
    const space = "household-garden";
    await api(`spaces/${space}/todo-source`, { source: "native" });
    // A ticket with a priority is also a step of the plan: the plan is then taller than the panel.
    for (const title of ["Prepare the beds for spring planting", "Repair the irrigation network", "Order compost and seeds", "Clean the greenhouse"]) {
      const top = (await api(`spaces/${space}/tickets`, { title, priority: 1 })).ticket;
      for (let at = 1; at <= 6; at += 1) await api(`spaces/${space}/tickets`, { title: `Step ${at} of the work: ${title.toLowerCase()}`, priority: 1, parent: top.id });
    }
    await api(`spaces/${space}/laws/items`, { kind: "law", text: "Check the greenhouse temperature before opening the windows, and write it down." });
    for (let at = 1; at <= 4; at += 1) await tool("remember", { space, text: `Watering schedule of the greenhouse ${at}\nThe seedlings are watered every evening in the warm months.`, tags: ["watering", "greenhouse", "season"] });

    const PAGES = [...["status", "plan", "memory", "todo", "laws", "truths", "config"].map((tab) => `#/f/${space}/${tab}`), "#/tree", "#/settings", "#/connections", "#/roles", "#/veilleur", "#/onboarding/3"];
    for (const [width, height, size] of [[1440, 900, 16], [1440, 900, 24], [390, 844, 24]]) {
      const phone = width < 700;
      const context = await browser.newContext({ viewport: { width, height }, locale: "en-US", ...(phone ? { hasTouch: true, isMobile: true } : {}) });
      await context.addInitScript(() => localStorage.setItem("scribe.ui.lang", "en"));
      const page = await context.newPage();
      const cdp = await context.newCDPSession(page);
      await cdp.send("Page.enable");
      await cdp.send("Page.setFontSizes", { fontSizes: { standard: size, fixed: size } });
      await page.goto(`${url}/#token=${SECRET}`);
      await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
      for (const route of PAGES) {
        await page.goto(`${url}/${route}`);
        await page.reload();
        await page.locator("#app[data-page]").waitFor();
        await page.waitForTimeout(500);
        const tag = `${width}x${height} text ${size} ${route}`;
        const found = await page.evaluate(() => {
          const seen = (el) => el.getClientRects().length > 0 && getComputedStyle(el).visibility !== "hidden";
          const texts = [];
          const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
          while (walker.nextNode()) if (seen(walker.currentNode.parentElement)) texts.push(walker.currentNode.textContent.trim());
          const stray = texts.filter((text) => /^(null|undefined|NaN)$/.test(text) || /^(config|set|live|plan|todo|tree|conn|roles|nav|veilleur)(\.[a-z_]+)+$/.test(text) || /Veilleur/.test(text));
          const cut = (selector) => [...document.querySelectorAll(selector)].filter((el) => seen(el) && (el.scrollWidth > el.clientWidth + 1 || el.scrollHeight > el.clientHeight + 1)).length;
          const tabs = [...document.querySelectorAll(".inspector .itabs [role=tab]")].filter(seen).filter((el) => {
            const box = el.getBoundingClientRect();
            const strip = el.parentElement.getBoundingClientRect();
            return box.left < strip.left - 1 || box.right > strip.right + 1;
          }).length;
          let outer = 0;
          for (let el = document.querySelector(".plan")?.parentElement; el && el !== document.body; el = el.parentElement) {
            if (/auto|scroll/.test(getComputedStyle(el).overflowY) && el.scrollHeight > el.clientHeight + 1) outer += 1;
          }
          // A note row has a fixed height: a preview squeezed by it runs into the tags below.
          const rows = [...document.querySelectorAll(".nrow-hit .ns")].filter((el) => seen(el) && el.scrollHeight > el.clientHeight + 2).length;
          const legend = document.querySelector(".tv-legend")?.getBoundingClientRect();
          const map = document.querySelector(".tv")?.getBoundingClientRect();
          const tools = [...document.querySelectorAll(".tv-pal > *, .tv-tools button")].filter(seen).filter((el) => el.getBoundingClientRect().right > innerWidth + 1).length;
          const sideways = [...document.querySelectorAll(".pane-body, .module-root")].filter((el) => seen(el) && getComputedStyle(el).overflowX !== "visible" && el.scrollWidth > el.clientWidth + 1).length;
          // Names a person needs to tell things apart are never cut.
          const names = cut(".nav-item > span, .crumbs .c, .tnode:not(.worker) .tname, .prow .pname, .trow .tname, .note-title, .todo-title, .conn-name, .composer-wrap .suggest .chip > span");
          // The hint of the chat field is on one line of it, whole.
          const hint = [...document.querySelectorAll("#chat-input")].filter((el) => seen(el) && !el.value).filter((el) => {
            const style = getComputedStyle(el);
            const measure = document.createElement("canvas").getContext("2d");
            measure.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
            return measure.measureText(el.placeholder).width > el.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) + 1;
          }).length;
          // A page scrolled by its pane is as tall as its content, so its bottom padding is kept.
          const spilled = [...document.querySelectorAll(".module-root")].filter((el) => el.clientHeight && getComputedStyle(el).overflowY === "visible" && el.scrollHeight > el.clientHeight + 4).length;
          const chosen = document.querySelector(".inspector .itabs [role=tab][aria-selected=true] .tl");
          const unnamed = Boolean(chosen && seen(chosen) && chosen.getBoundingClientRect().width <= 1);
          // The chip of a step goes under its title rather than squeezing it.
          const squeezed = [...document.querySelectorAll(".plan-row")].filter((el) => seen(el) && el.querySelector(".plan-title").getBoundingClientRect().width < el.getBoundingClientRect().width * 0.6).length;
          return { squeezed, names, hint, spilled, unnamed, sideways, stray, tabs, outer, rows, settings: location.hash === "#/settings" ? cut(".row .rt, .row .rs") : 0, legendOver: legend && map ? legend.height > 0 && map.height > 0 && legend.top < map.bottom - 1 : false, tools };
        });
        ok(found.stray.length === 0, `stray value, raw key or untranslated word ${tag}: ${found.stray.slice(0, 3).join(", ")}`);
        ok(found.names === 0, `${found.names} names or suggestions cut ${tag}`);
        ok(found.hint === 0, `the hint of the chat field is cut ${tag}`);
        ok(found.spilled === 0, `a page runs out of its box ${tag}`);
        ok(!found.unnamed, `the selected panel tab has no name ${tag}`);
        ok(found.tabs === 0, `${found.tabs} panel tabs clipped ${tag}`);
        ok(found.sideways === 0, `the panel scrolls sideways ${tag}`);
        ok(found.outer === 0, `the plan sits in a second scroll area ${tag}`);
        ok(found.squeezed === 0, `${found.squeezed} plan titles squeezed by their chip ${tag}`);
        ok(found.rows === 0, `${found.rows} note previews squeezed ${tag}`);
        ok(found.settings === 0, `${found.settings} settings labels cut ${tag}`);
        ok(!found.legendOver, `the tree legend covers the tree ${tag}`);
        ok(found.tools === 0, `${found.tools} tree tools cut off ${tag}`);
        const m = await measure(page);
        if (route !== "#/tree") ok(!m.scrollOverflow && !m.overflowing.length, `horizontal overflow ${tag} ${JSON.stringify(m.overflowing)}`);
        // What can be changed on a role is only said once there is a role.
        if (route === "#/roles") ok(await page.evaluate(() => !document.querySelector(".roles-page .banner") || Boolean(document.querySelector(".roles-page .boxed"))), `the roles notice shows without any role ${tag}`);
        if (route === "#/roles") ok(await page.evaluate(() => Boolean(document.querySelector(".roles-page .boxed, .roles-page a[href='#/connections']"))), `an empty role library points to a way to fill it ${tag}`);
        if (route === "#/veilleur") ok(!/\s:/.test(await page.locator(".vl-wake").first().innerText().catch(() => "")), `a space before the colon in English ${tag}`);
        if (route === "#/onboarding/3") ok(await page.locator(".onb-create").evaluate((el) => getComputedStyle(el).display === "grid" && el.querySelector(".btn").getBoundingClientRect().right <= el.getBoundingClientRect().right + 1), `the way to get a folder is not laid out ${tag}`);
        if (route.endsWith("/todo")) {
          const hidden = await page.evaluate(() => {
            const view = document.querySelector(".todo-scroll").getBoundingClientRect();
            const columns = [...document.querySelectorAll(".todo-col")].filter((el) => el.getBoundingClientRect().right > view.right + 1).length;
            return { columns, pager: (document.querySelector(".todo-pager")?.getClientRects().length || 0) > 0 };
          });
          ok(hidden.columns === 0 || hidden.pager, `nothing tells that ${hidden.columns} todo columns are out of view ${tag}`);
          if (hidden.pager) {
            const where = page.locator(".todo-pager .caption");
            const before = await where.textContent();
            await page.locator(".todo-pager button").last().click();
            await page.waitForTimeout(600);
            ok((await where.textContent()) !== before, `the todo pager does not move the board (${before}) ${tag}`);
            await page.evaluate(() => { document.querySelector(".todo-scroll").scrollLeft = 0; });
          }
          // Only whole columns, before and after scrolling sideways.
          for (const scroll of ["start", "step", "end"]) {
            const columns = await page.evaluate((where) => {
              const scroller = document.querySelector(".todo-scroll");
              if (where === "step") scroller.scrollBy(100, 0);
              if (where === "end") scroller.scrollLeft = scroller.scrollWidth;
              const view = scroller.getBoundingClientRect();
              const boxes = [...scroller.querySelectorAll(".todo-col")].map((el) => el.getBoundingClientRect());
              return {
                cut: boxes.filter((box) => [view.left, view.right].some((edge) => box.left < edge - 1 && box.right > edge + 1)).length,
                whole: boxes.filter((box) => box.left >= view.left - 1 && box.right <= view.right + 1).length,
              };
            }, scroll);
            ok(columns.cut === 0 && columns.whole > 0, `todo columns cut at scroll ${scroll} (${columns.cut} cut, ${columns.whole} whole) ${tag}`);
          }
        }
        if (route === "#/tree") {
          // The parent counts the cards of its sub-folders. Only the cards near the view exist:
          // search for the folder to bring its card in.
          await page.getByPlaceholder("Find a folder").fill("Household");
          await page.keyboard.press("Enter");
          const count = page.locator('.tnode[data-id="household"] .tn3 > span:first-child .num');
          const counted = await count.waitFor({ state: "attached", timeout: 5000 }).then(() => count.textContent(), () => null);
          ok(Number(counted) >= 15, `the tree does not count the todo cards (${counted}) ${tag}`);
        }
        if (shots) await page.screenshot({ path: join(shots, `${width}-text${size}-${route.replace(/[^a-z0-9]+/gi, "_")}.png`) });
      }
      await context.close();
    }
    // The French labels of the Watcher tabs are the longest: each one stays whole on a phone.
    for (const [width, height] of [[390, 844], [360, 740]]) {
      const context = await browser.newContext({ viewport: { width, height }, locale: "fr-FR", hasTouch: true, isMobile: true });
      await context.addInitScript(() => localStorage.setItem("scribe.ui.lang", "fr"));
      const page = await context.newPage();
      const cdp = await context.newCDPSession(page);
      await cdp.send("Page.enable");
      await cdp.send("Page.setFontSizes", { fontSizes: { standard: 24, fixed: 24 } });
      await page.goto(`${url}/#token=${SECRET}`);
      await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
      await page.goto(`${url}/#/veilleur`);
      await page.locator(".vl-root .itabs [role=tab]").first().waitFor();
      const clipped = await page.locator(".vl-root .itabs [role=tab]").evaluateAll((tabs) => tabs.filter((el) => {
        const box = el.getBoundingClientRect();
        const strip = el.parentElement.getBoundingClientRect();
        return box.left < strip.left - 1 || box.right > strip.right + 1 || el.scrollWidth > el.clientWidth + 1;
      }).length);
      ok(clipped === 0, `${clipped} Watcher tabs clipped ${width}x${height} text 24`);
      await context.close();
    }
  });
} finally {
  await browser?.close();
  server.kill();
  rmSync(dir, { recursive: true, force: true });
}

console.log(`${checks} checks, ${failures.length} failures`);
for (const failure of failures.slice(0, 60)) console.log(` - ${failure}`);
process.exit(failures.length ? 1 : 0);
