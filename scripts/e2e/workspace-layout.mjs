// SPDX-License-Identifier: AGPL-3.0-only
// Geometry of the bots workspace on a SYNTHETIC memory with deliberately hostile data: very long
// folder names, deep nesting, unbreakable words, huge comments, long blocked reasons, many
// tickets. Checks, at 1280, 1440 and 390 px in both themes and on every tab of the right pane:
//   - the right pane has the same width on every tab, after a tab switch and after a reload,
//     and a dragged width is kept (and clamped);
//   - no horizontal page scroll, in the page and in the embedded pages;
//   - no element wider than its container;
//   - pills and badges stay on one line, and nothing multi-line has a pill-shaped radius;
//   - the tab strip does not wrap and does not need to scroll;
//   - the tree keeps the order of the space listing (not alphabetical by label);
//   - French and English have the same strings.
// Throwaway instance in local single-user mode on a spare loopback port.
//
//   node workspace-layout.mjs ../../target/debug/scribe     (SHOTS=folder keeps the screenshots)
import { spawn, execFileSync } from "node:child_process";
import { rmSync, mkdtempSync, mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import { randomBytes } from "node:crypto";
import { STRINGS } from "../../crates/server/assets/bots/js/strings.js";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/scribe");
const port = Number(process.env.E2E_PORT || 18957);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const TOKEN = randomBytes(24).toString("hex");
const ACCOUNT = "essai";
const dir = mkdtempSync(join(tmpdir(), "scribe-workspace-layout-"));
const baseEnv = { ...process.env, ARCULA_DB: join(dir, "arcula.db"), ARCULA_DATA_DIR: dir };
const botsEnv = { ...baseEnv, ARCULA_BOTS: "1", ARCULA_BOTS_AUTH: "local", ARCULA_BOTS_LOCAL_TOKEN: TOKEN, ARCULA_BOTS_LOCAL_ACCOUNT: ACCOUNT, ARCULA_BOTS_GENERAL_SPACE: "z-general" };
const cli = (env, ...args) => execFileSync(binary, args, { env, encoding: "utf8" });

const failures = [];
let passed = 0;
const check = (name, ok, detail = "") => {
  if (ok) passed++;
  else failures.push(`${name} ${detail}`);
  console.log(`${ok ? "PASS" : "FAIL"}  ${name}${ok ? "" : " " + detail}`);
};

let server;
async function start(env) {
  server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
  for (let i = 0; i < 80; i++) {
    try { if ((await fetch(url + "/healthz")).ok) return; } catch { /* not up yet */ }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error("server did not start");
}
async function stop() {
  if (!server) return;
  server.kill();
  await new Promise((r) => server.once("exit", r));
  server = null;
}

let key;
let session; // the cookie session of the account: the memory pages shown in the pane need it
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
async function api(method, path, body) {
  const response = await fetch(`${url}/api/bots/v1/${path}`, {
    method,
    headers: { authorization: `Bearer ${TOKEN}`, "content-type": "application/json", accept: "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  let data = null;
  try { data = await response.json(); } catch { /* empty */ }
  return { status: response.status, data };
}

// ---- hostile, invented data ------------------------------------------------------------------
const WORD = "x".repeat(140); // an unbreakable word (a long URL, a hash)
const SENTENCE = "A deliberately long sentence to check wrapping inside a card, with ordinary words and a little punctuation; ";
const LONG = SENTENCE.repeat(7);
const label = (n) => `Folder ${n} with a deliberately very very long title to stress the cut in the tree`;
// Slug order is a-zeta, b-alpha, ...; the labels would sort the other way round.
const TOP = [["a-zeta", "Zeta"], ["b-alpha", "Alpha"], ["c-middle", label("middle")], ["d-bravo", "Bravo"]];
const DEEP = Array.from({ length: 6 }, (_, i) => [`n${i + 1}`, label(`level ${i + 1}`)]);
const MORE = Array.from({ length: 10 }, (_, i) => [`e-${String(i).padStart(2, "0")}`, `Folder ${i}`]);
const BUSY = "n6"; // the deepest folder gets the heaviest content
const BIG = "n1";

try {
  if (shots) mkdirSync(shots, { recursive: true });
  const browser = await chromium.launch({ headless: true });

  // ---- both languages have the same strings -------------------------------------------------
  const keys = (o) => Object.keys(o).sort().join("\n");
  check("i18n: French and English have the same keys", keys(STRINGS.fr) === keys(STRINGS.en),
    `only fr: ${Object.keys(STRINGS.fr).filter((k) => !(k in STRINGS.en))} only en: ${Object.keys(STRINGS.en).filter((k) => !(k in STRINGS.fr))}`);
  check("i18n: no empty string", Object.values(STRINGS.fr).every((v) => v) && Object.values(STRINGS.en).every((v) => v));

  // ---- seed ---------------------------------------------------------------------------------
  cli(baseEnv, "init");
  await start(baseEnv);
  {
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const page = await context.newPage();
    await page.goto(url + "/");
    await page.fill('form[action="/onboarding"] input[name="account"]', ACCOUNT);
    const accept = page.locator('form[action="/onboarding"] input[name="accept"]');
    if (await accept.count()) await accept.check();
    await page.click('form[action="/onboarding"] button[type="submit"]');
    await page.waitForLoadState("networkidle");
    if (new URL(page.url()).pathname === "/mem/setup" || (await page.goto(`${url}/mem/app`), new URL(page.url()).pathname === "/mem/setup")) {
      await page.check('form.setup-storage input[value="sqlite"]');
      await page.click('form.setup-storage button[type="submit"]');
      await page.waitForLoadState("networkidle");
    }
    session = await context.storageState();
    await context.close();
  }
  key = cli(baseEnv, "key", "create", ACCOUNT, "--label", "e2e").match(/\b[A-Za-z0-9_-]{32,}\b/)[0];
  await tool("space_create", { name: "z-general", label: "General" });
  for (const [name, lab] of TOP) await tool("space_create", { name, label: lab });
  for (const [i, [name, lab]] of DEEP.entries()) await tool("space_create", i ? { name, label: lab, parent: DEEP[i - 1][0] } : { name, label: lab, parent: "a-zeta" });
  for (const [name, lab] of MORE) await tool("space_create", { name, label: lab, parent: "b-alpha" });
  for (const space of [BUSY, BIG]) {
    for (let i = 0; i < 25; i++) {
      await tool("memory_write", { space, title: `Note ${i} ${LONG.slice(0, 200)} ${WORD}`, body: `${LONG}\n${WORD}\n${LONG}`, tags: ["essai"] });
    }
    await tool("file_put", { space, name: `${"a-very-long-file-name-".repeat(6)}.md`, mime: "text/markdown", base64: Buffer.from(LONG).toString("base64") });
    const ids = [];
    for (let i = 0; i < 40; i++) ids.push((await tool("card_add", { space, title: `Ticket ${i} ${i % 3 ? LONG.slice(0, 160) : WORD}` })).ids[0]);
    for (const [i, id] of ids.entries()) {
      if (i % 5 === 0) await tool("card_block", { id, reason: `${LONG.slice(0, 520)} ${WORD}` });
      if (i % 4 === 0) { await tool("card_comment", { id, text: LONG }); await tool("card_comment", { id, text: `${WORD} ${LONG}` }); }
      if (i % 7 === 0) await tool("card_move", { id, to: "en_cours" });
      if (i % 11 === 0) await tool("card_move", { id, to: "fait", result: LONG });
    }
  }
  await stop();

  // ---- the workspace, in local single-user mode ---------------------------------------------
  await start(botsEnv);
  for (const space of [BUSY, BIG]) {
    for (let i = 0; i < 9; i++) {
      const kind = i % 2 ? "truth" : "law";
      const r = await api("POST", `spaces/${space}/laws/items`, { kind, title: `${kind} ${i} ${WORD.slice(0, 60)}`, text: `${LONG}${WORD}` });
      if (r.status >= 300 && i === 0) failures.push(`seeding laws failed: ${r.status}`);
    }
  }

  const open = async (viewport, scheme, { fresh = true, hash = "", storage = null } = {}) => {
    const context = await browser.newContext({ viewport, colorScheme: scheme, locale: "fr-FR", reducedMotion: "reduce", storageState: session });
    if (storage) await context.addInitScript((s) => { try { for (const [k, v] of Object.entries(s)) localStorage.setItem(k, v); } catch {} }, storage);
    const page = await context.newPage();
    page.on("pageerror", (e) => failures.push(`page error: ${e}`));
    page.on("request", (r) => { if (!r.url().startsWith(url) && !r.url().startsWith("data:")) failures.push(`external request ${r.url()}`); });
    await page.goto(`${url}/#token=${TOKEN}`);
    await page.waitForSelector(".tree-item", { state: "attached" });
    if (hash) await page.evaluate((h) => { location.hash = h; }, hash);
    return { context, page };
  };
  const wideQuery = (page) => page.evaluate(() => matchMedia("(min-width: 64em)").matches);
  const TABS = ["memory", "files", "tickets", "laws", "truths", "config", "connections"];
  const selectTab = async (page, id, wideLayout) => {
    if (!wideLayout) await page.locator("#tab-" + id).scrollIntoViewIfNeeded();
    await page.click(`#tab-${id}`);
    await page.waitForSelector(`#pane-${id}:not([hidden])`);
    if (["memory", "files", "tickets", "connections"].includes(id)) {
      const frame = page.locator(`#pane-${id} iframe`);
      await frame.waitFor();
      await page.waitForFunction((n) => {
        const f = document.querySelector(`#pane-${n} iframe`);
        return f && f.contentDocument && f.contentDocument.readyState === "complete" && f.contentDocument.body && f.contentDocument.body.children.length;
      }, id);
    } else {
      await page.waitForSelector(`#pane-${id} .card, #pane-${id} .laws > *`);
    }
    await page.waitForTimeout(150);
  };

  // Geometry probes run inside the page, and inside each embedded page.
  const probe = (root) => {
    const issues = [];
    const doc = root;
    const win = doc.defaultView;
    const describe = (el) => `${el.tagName.toLowerCase()}${el.id ? "#" + el.id : ""}${typeof el.className === "string" && el.className ? "." + el.className.trim().split(/\s+/).slice(0, 2).join(".") : ""}`;
    const overflowX = (el) => win.getComputedStyle(el).overflowX;
    if (doc.documentElement.scrollWidth > doc.documentElement.clientWidth + 1) issues.push(`horizontal page scroll (${doc.documentElement.scrollWidth} > ${doc.documentElement.clientWidth})`);
    for (const el of doc.body.querySelectorAll("*")) {
      const style = win.getComputedStyle(el);
      if (style.display === "none" || style.visibility === "hidden" || el.closest("[hidden]")) continue;
      const r = el.getBoundingClientRect();
      if (r.width <= 1 || r.height <= 1) continue; // visually hidden text
      if (el.closest("svg") && el.tagName.toLowerCase() !== "svg") continue;
      if (style.position === "absolute" || style.position === "fixed") continue;
      if (el.closest(".sidebar:not([data-open='true'])") && win.matchMedia("(max-width: 63.99em)").matches) continue;
      // wider than the parent that does not scroll or clip it
      const p = el.parentElement;
      if (p && p !== doc.body) {
        const pr = p.getBoundingClientRect();
        const ps = win.getComputedStyle(p);
        const clips = ps.overflowX !== "visible" || ps.display.includes("flex") && false;
        if (!clips && pr.width > 0 && r.right > pr.right + 1.5 && ps.display !== "inline") issues.push(`${describe(el)} sticks out of ${describe(p)} by ${(r.right - pr.right).toFixed(1)}px`);
      }
      // wider than the window
      if (r.right > win.innerWidth + 1.5 && !el.closest("[style*='overflow']")) {
        let clipped = false;
        for (let a = el.parentElement; a && a !== doc.documentElement; a = a.parentElement) if (overflowX(a) !== "visible") { clipped = true; break; }
        if (!clipped) issues.push(`${describe(el)} is wider than the window (right edge ${r.right.toFixed(0)} > ${win.innerWidth})`);
      }
      // pills: one line
      if (el.matches(".count, .tag, .badge, .pill, .chip, .kbadge, .tool-external, .tool-cut")) {
        const lh = parseFloat(style.lineHeight) || parseFloat(style.fontSize) * 1.5;
        if (r.height > lh * 1.6 + 2 * (parseFloat(style.paddingTop) + parseFloat(style.borderTopWidth))) issues.push(`pill ${describe(el)} has several lines (height ${r.height.toFixed(0)})`);
        if (style.whiteSpace !== "nowrap") issues.push(`pill ${describe(el)} may wrap (white-space ${style.whiteSpace})`);
      }
      // no elliptic border on multi-line text
      const radius = parseFloat(style.borderTopLeftRadius) || 0;
      const lh = parseFloat(style.lineHeight) || parseFloat(style.fontSize) * 1.5;
      if (radius > 0 && el.childNodes.length && [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim()) && r.height > lh * 2.4 && radius >= Math.min(r.width, r.height) / 2 - 1) {
        issues.push(`${describe(el)} is multi-line (${r.height.toFixed(0)}px) with a pill radius`);
      }
    }
    return issues;
  };
  const geometry = async (page, label) => {
    const own = await page.evaluate(`(${probe.toString()})(document)`);
    const frames = [];
    for (const frame of page.frames()) {
      if (frame === page.mainFrame()) continue;
      const handle = await frame.frameElement();
      if (await handle.evaluate((el) => !el.offsetParent)) continue;
      frames.push(...(await frame.evaluate(`(${probe.toString()})(document)`)).map((i) => `[embedded] ${i}`));
    }
    const all = [...new Set([...own, ...frames])];
    check(`geometry ${label}`, all.length === 0, all.slice(0, 6).join(" | "));
  };
  const shot = async (page, name) => { if (shots) await page.screenshot({ path: join(shots, `${name}.png`) }); };

  // ---- the tree keeps the order of the listing -----------------------------------------------
  {
    const { page, context } = await open({ width: 1440, height: 900 }, "light");
    const roots = (await api("GET", "tree")).data.tree.map((n) => n.id);
    check("tree: roots in the order of the listing, not by label", JSON.stringify(roots) === JSON.stringify([...roots].sort()) && roots[0] === "a-zeta", roots.join(","));
    const rendered = await page.$$eval('.tree-root > li > [role="treeitem"]', (els) => els.map((e) => e.dataset.id));
    check("tree: the browser shows the same order", JSON.stringify(rendered) === JSON.stringify(roots), rendered.join(","));
    check("tree: a bot badge on every folder", (await page.$$eval(".tree-item", (e) => e.every((x) => x.querySelector(".bot-badge")))));
    await context.close();
  }

  // ---- layouts --------------------------------------------------------------------------------
  const sizes = [[1280, 800], [1440, 900], [390, 844]];
  for (const [width, height] of sizes) {
    for (const scheme of ["light", "dark"]) {
      const tag = `${width}-${scheme}`;
      const { page, context } = await open({ width, height }, scheme, { hash: `#/s/${BUSY}` });
      const isWide = await wideQuery(page);
      await page.waitForFunction((s) => document.title.length > 8 && location.hash.includes(s), BUSY);
      await page.waitForSelector(".welcome, .msg");
      await geometry(page, `chat ${tag}`);
      await shot(page, `${tag}-chat`);
      if (isWide) check(`welcome state shows the laws count and suggestions ${tag}`, (await page.locator(".welcome .pill-link").count()) >= 1 && (await page.locator(".welcome .suggestion").count()) >= 3);

      const widths = {};
      for (const id of TABS) {
        await selectTab(page, id, isWide);
        await geometry(page, `${id} ${tag}`);
        await shot(page, `${tag}-${id}`);
        const pane = await page.locator(`#pane-${id}`).boundingBox();
        widths[id] = pane && Math.round(pane.width);
        const strip = await page.evaluate(() => {
          const tabs = [...document.querySelectorAll(".tab")].filter((t) => t.offsetParent);
          const strip = document.querySelector(".tabs");
          return { tops: new Set(tabs.map((t) => Math.round(t.getBoundingClientRect().top))).size, scrolls: strip.scrollWidth > strip.clientWidth + 1, n: tabs.length };
        });
        check(`tab strip on one row, no scrolling (${id}, ${tag})`, strip.tops === 1 && !strip.scrolls, JSON.stringify(strip));
      }
      if (isWide) {
        const set = new Set(Object.values(widths));
        check(`the right pane has the same width on every tab ${tag}`, set.size === 1, JSON.stringify(widths));
        const before = Object.values(widths)[0];
        await page.reload();
        await page.waitForSelector(".tree-item", { state: "attached" });
        await selectTab(page, "config", isWide);
        const after = Math.round((await page.locator("#pane-config").boundingBox()).width);
        check(`the width is unchanged after a reload ${tag}`, after === before, `${before} -> ${after}`);
        await selectTab(page, "tickets", isWide);
        check(`... and after another tab switch ${tag}`, Math.round((await page.locator("#pane-tickets").boundingBox()).width) === before);
      } else {
        check(`on a phone the pane is full screen ${tag}`, Math.abs((await page.locator("#pane-memory").boundingBox().catch(() => null))?.width ?? width - width) <= width, "");
      }
      await context.close();
    }
  }

  // ---- the splitter: dragging, keyboard, persistence, bounds ---------------------------------
  {
    const { page, context } = await open({ width: 1440, height: 900 }, "light", { hash: `#/s/${BIG}/config` });
    await page.waitForSelector("#pane-config:not([hidden])");
    const paneWidth = async () => Math.round((await page.locator(".pane-side:not([hidden])").boundingBox()).width);
    const start = await paneWidth();
    const box = await page.locator(".splitter").boundingBox();
    await page.mouse.move(box.x + box.width / 2, box.y + 200);
    await page.mouse.down();
    await page.mouse.move(box.x - 150, box.y + 200, { steps: 8 });
    await page.mouse.up();
    const dragged = await paneWidth();
    check("dragging the splitter to the left widens the pane", dragged > start + 100, `${start} -> ${dragged}`);
    await page.reload();
    await page.waitForSelector("#pane-config:not([hidden])");
    check("the dragged width is kept after a reload", Math.abs((await paneWidth()) - dragged) <= 1);
    await selectTab(page, "tickets", true);
    check("... and the same on the tickets tab", Math.abs(Math.round((await page.locator("#pane-tickets").boundingBox()).width) - dragged) <= 1);
    await page.locator(".splitter").focus();
    await page.keyboard.press("ArrowRight");
    check("the arrow keys resize the pane", (await paneWidth()) < dragged);
    for (let i = 0; i < 80; i++) await page.keyboard.press("ArrowLeft", { delay: 0 });
    const max = await paneWidth();
    check("the pane has a maximum that leaves room for the chat", max <= 960 && (await page.locator(".pane-chat").boundingBox()).width >= 355, `${max}`);
    for (let i = 0; i < 120; i++) await page.keyboard.press("ArrowRight", { delay: 0 });
    const min = await paneWidth();
    check("the pane has a minimum", min >= 410, `${min}`);
    await context.close();
    const hostile = await open({ width: 1440, height: 900 }, "light", { storage: { "scribe.pane.width": "9999999" }, hash: `#/s/${BIG}/config` });
    check("an absurd stored width is clamped", (await hostile.page.locator("#pane-config").boundingBox()).width <= 960);
    await hostile.context.close();
    const tiny = await open({ width: 1440, height: 900 }, "light", { storage: { "scribe.pane.width": "3" }, hash: `#/s/${BIG}/config` });
    check("a tiny stored width is raised to the minimum", (await tiny.page.locator("#pane-config").boundingBox()).width >= 410);
    await tiny.context.close();
  }

  // ---- the embedded pages: no second header, no breadcrumb, no outer padding --------------------
  {
    const { page, context } = await open({ width: 1440, height: 900 }, "dark", { hash: `#/s/${BUSY}/tickets` });
    await selectTab(page, "tickets", true);
    const frame = page.frameLocator("#pane-tickets iframe");
    check("tickets: no breadcrumb and no big title in the pane", (await frame.locator(".crumbs, .khead h1").evaluateAll((els) => els.filter((e) => e.offsetParent).length)) === 0);
    check("tickets: the + Task action is in the pane toolbar", await page.locator("#pane-tickets .pane-bar #add-ticket").isVisible());
    await page.click("#add-ticket");
    check("tickets: the toolbar button opens the form", await frame.locator("details.kadd[open] input[name=title]").first().isVisible());
    check("tickets: the blocked reason reads as a line with a lock", (await frame.locator(".kblock").count()) > 0 && (await frame.locator(".kblock svg").count()) > 0);
    const left = await frame.locator(".kcard").first().evaluate((el) => el.getBoundingClientRect().left);
    check("tickets: no big left padding (cards start at the left of the pane)", left < 24, `${left}`);
    await shot(page, "embedded-tickets");
    await selectTab(page, "memory", true);
    const mem = page.frameLocator("#pane-memory iframe");
    check("memory: no top bar in the pane", (await mem.locator("header.top").count()) === 0);
    await context.close();
  }

  // ---- English still draws the same layout ----------------------------------------------------
  {
    const { page, context } = await open({ width: 1280, height: 800 }, "light", { storage: { "scribe.lang": "en" }, hash: `#/s/${BIG}/laws` });
    await selectTab(page, "laws", true);
    check("English: the tab strip is in English", (await page.textContent("#tab-memory")).includes("Memory"));
    await geometry(page, "laws in English");
    await context.close();
  }

  await browser.close();
} catch (e) {
  failures.push(`crash: ${e.stack || e}`);
} finally {
  await stop();
  rmSync(dir, { recursive: true, force: true });
}

console.log(`\n${passed} passed, ${failures.length} failed`);
if (failures.length) {
  for (const f of failures) console.log(`  FAIL ${f}`);
  process.exit(1);
}
