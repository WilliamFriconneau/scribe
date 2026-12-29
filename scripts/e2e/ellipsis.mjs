// SPDX-License-Identifier: AGPL-3.0-only
// End to end for long titles: note titles and space labels on one line with
// an ellipsis, counter aligned to the right, no sideways scrolling, Geist font,
// and creating a note through the form. Desktop and phone, invented data.
//
//   node ellipsis.mjs ../../target/debug/arcula      (SHOTS=folder keeps the screenshots)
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
const dir = mkdtempSync(join(tmpdir(), "arcula-ellipsis-"));
const env = { ...process.env, ARCULA_DB: join(dir, "arcula.db"), ARCULA_DATA_DIR: dir };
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

const LONG_LABEL = "Outillage d'exemple (coffre, intégration continue, poste de développement, sauvegardes)";
const FIRST_LINE = "Compte rendu d'exemple : réunion du lundi sur le planning, les congés et la suite (semaine 12, 14 h 30)";
const AUTO_TITLE = [...FIRST_LINE].slice(0, 80).join("");

// DOM measurements: every note title and the long label fit on one line with an ellipsis.
const measure = (label) => {
  const cs = (el) => getComputedStyle(el);
  const titles = [...document.querySelectorAll("ul.notes .nt")].map((el) => ({
    text: el.textContent,
    textOverflow: cs(el).textOverflow,
    whiteSpace: cs(el).whiteSpace,
    overflow: cs(el).overflowX,
    lines: Math.round(el.getBoundingClientRect().height / parseFloat(cs(el).lineHeight)),
    scrollWidth: el.scrollWidth,
    clientWidth: el.clientWidth,
  }));
  const span = [...document.querySelectorAll(".tree .t")].find((el) => el.textContent === label);
  let tree = null;
  if (span && span.getBoundingClientRect().width > 0) {
    const li = span.closest("li");
    const count = li.querySelector(":scope > .count");
    const a = span.getBoundingClientRect(), c = count.getBoundingClientRect(), row = li.getBoundingClientRect();
    tree = {
      textOverflow: cs(span).textOverflow,
      whiteSpace: cs(span).whiteSpace,
      scrollWidth: span.scrollWidth,
      clientWidth: span.clientWidth,
      sameLine: Math.abs((a.top + a.bottom) / 2 - (c.top + c.bottom) / 2) < 4,
      countRightGap: Math.round(row.right - c.right),
      countAfterLabel: c.left >= a.right - 1,
    };
  }
  return {
    titles,
    tree,
    pageScrollWidth: document.documentElement.scrollWidth,
    pageClientWidth: document.documentElement.clientWidth,
    font: cs(document.body).fontFamily,
    geistLoaded: document.fonts.check('16px "Geist"'),
  };
};

const checkTitles = (m, where) => {
  assert.ok(m.titles.length > 0, `${where}: note titles present`);
  for (const t of m.titles) {
    assert.equal(t.textOverflow, "ellipsis", `${where}: ellipsis on "${t.text}"`);
    assert.equal(t.whiteSpace, "nowrap", `${where}: one line for "${t.text}"`);
    assert.equal(t.overflow, "hidden", `${where}: hidden overflow for "${t.text}"`);
    assert.equal(t.lines, 1, `${where}: "${t.text}" on a single line`);
  }
  assert.ok(m.pageScrollWidth <= m.pageClientWidth, `${where}: no horizontal scrolling (${m.pageScrollWidth} > ${m.pageClientWidth})`);
  assert.ok(/^"?Geist/.test(m.font), `${where}: Geist font (${m.font})`);
};

try {
  if (shots) mkdirSync(shots, { recursive: true });
  const browser = await chromium.launch({ headless: true });
  const desktop = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "fr-FR" });
  const page = await desktop.newPage();
  await page.goto(url + "/");
  await page.fill('form[action="/onboarding"] input[name="account"]', "essai");
  const accept = page.locator('form[action="/onboarding"] input[name="accept"]');
  if (await accept.count()) await accept.check();
  await page.click('form[action="/onboarding"] button[type="submit"]');
  await page.waitForLoadState("networkidle");
  if (new URL(page.url()).pathname === "/mem/setup" || (await page.goto(`${url}/mem/app`), new URL(page.url()).pathname === "/mem/setup")) {
    await page.check('form.setup-storage input[value="sqlite"]');
    await page.click('form.setup-storage button[type="submit"]');
    await page.waitForLoadState("networkidle");
  }
  key = cli("key", "create", "essai", "--label", "e2e").match(/\b[A-Za-z0-9_-]{32,}\b/)[0];

  await tool("space_create", { name: "projets", label: "Projets" });
  await tool("space_create", { name: "outillage", label: LONG_LABEL, parent: "projets" });
  for (let i = 1; i <= 17; i++) await tool("memory_write", { space: "outillage", title: `Note courte ${i}`, body: `contenu ${i}` });
  await tool("memory_write", { space: "outillage", title: AUTO_TITLE, body: `${FIRST_LINE}\nDétail inventé.`, tags: ["Projet", "À relire"] });
  const shoot = async (p, name) => { if (shots) await p.screenshot({ path: join(shots, `${name}.png`), scale: "css" }); };

  // Desktop: home, long label in the spaces bar.
  await page.goto(`${url}/mem/app`);
  await page.evaluate(() => document.fonts.ready);
  let m = await page.evaluate(measure, LONG_LABEL);
  const edition = page.locator(".note-edition").first();
  const columns = (grid) => grid.evaluate(node => getComputedStyle(node).gridTemplateColumns.split(" ").length);
  assert.equal(await columns(edition), 6); // desktop: six columns, pattern 4+2, 2+2+2, 3+3
  assert.ok((await edition.locator("li").nth(0).boundingBox()).width >
    (await edition.locator("li").nth(1).boundingBox()).width);
  assert.ok(await edition.getByText("Projet", { exact: true }).isVisible());
  assert.ok(m.geistLoaded, "Geist loaded");
  const cut = (await edition.locator(".note-title").first().innerText()).trim();
  assert.ok(cut.endsWith("…") && FIRST_LINE.startsWith(cut.slice(0, -1)), `title cut at a word with "…": ${cut}`);
  assert.ok(m.tree, "long label visible in the spaces bar");
  assert.equal(m.tree.textOverflow, "ellipsis");
  assert.equal(m.tree.whiteSpace, "nowrap");
  assert.ok(m.tree.scrollWidth > m.tree.clientWidth, "the long label is indeed shortened");
  assert.ok(m.tree.sameLine, "counter on the same line as the label");
  assert.ok(m.tree.countAfterLabel && m.tree.countRightGap <= 2, `counter aligned to the right (gap ${m.tree.countRightGap})`);
  await shoot(page, "home-desktop");
  console.log("desktop", JSON.stringify({ title: cut, space: m.tree }));

  // Space view and search: same titles on one line.
  await page.goto(`${url}/mem/app/space/outillage`);
  checkTitles(await page.evaluate(measure, LONG_LABEL), "space desktop");
  await page.goto(`${url}/mem/app/search?q=exemple`);
  checkTitles(await page.evaluate(measure, LONG_LABEL), "search desktop");

  // "New note" form on this test base: the note is created then displayed.
  await page.goto(`${url}/mem/app/new`);
  await page.selectOption("select#space", "outillage");
  await page.fill("input#title", "Note créée par le formulaire");
  await page.fill("textarea#body", "Texte inventé.");
  await page.click('form.note-form button[type="submit"]');
  await page.waitForURL(/\/mem\/app\/note\/outillage\//);
  assert.equal((await page.locator(".mem-main > h1").innerText()).trim(), "Note créée par le formulaire");

  // Phone: same session, home then open spaces drawer.
  const phone = await browser.newContext({ viewport: { width: 390, height: 844 }, locale: "fr-FR", deviceScaleFactor: 2, isMobile: true, hasTouch: true, storageState: await desktop.storageState() });
  const mobile = await phone.newPage();
  for (const path of ["/mem/app/space/outillage", "/mem/app/search?q=exemple"]) {
    await mobile.goto(url + path);
    checkTitles(await mobile.evaluate(measure, LONG_LABEL), `phone ${path}`);
  }
  for (const path of ["/mem/app/new", (await page.url()).replace(url, "")]) {
    await mobile.goto(url + path);
    const width = await mobile.evaluate(() => [document.documentElement.scrollWidth, document.documentElement.clientWidth]);
    assert.ok(width[0] <= width[1], `phone ${path}: no horizontal scrolling (${width})`);
  }
  await mobile.goto(`${url}/mem/app`);
  const feed = mobile.getByRole("region", { name: "Arrivé récemment" });
  assert.match((await feed.locator(".feed-views a[aria-current]").innerText()).trim(), /^Tout\b/, "the feed opens on \"Tout\"");
  assert.match(await feed.locator(".note-day time").first().getAttribute("datetime"), /^\d{4}-\d{2}-\d{2}$/);
  const noteLinks = feed.locator("ul.note-edition li > a");
  const hrefs = () => noteLinks.evaluateAll(links => links.map(link => link.getAttribute("href")));
  const firstBatch = await hrefs();
  assert.equal(firstBatch.length, 15);
  assert.equal(await columns(feed.locator(".note-edition").first()), 1);
  const fab = await mobile.getByRole("link", { name: "Nouvelle note", exact: true }).boundingBox();
  assert.ok(fab.width >= 44 && fab.height >= 44);
  const geometry = await mobile.evaluate(() => {
    const bounds = (selector) => document.querySelector(selector).getBoundingClientRect();
    const card = bounds(".note-edition li");
    const nav = bounds("nav.tabs");
    return { top: bounds("header").height, bottom: nav.height, cardBottom: card.bottom,
      navTop: nav.top, noOverflow: document.documentElement.scrollWidth === document.documentElement.clientWidth };
  });
  assert.ok(geometry.top + geometry.bottom <= 844 * .15, JSON.stringify(geometry));
  assert.ok(geometry.noOverflow && geometry.cardBottom < geometry.navTop, JSON.stringify(geometry));
  const firstLink = await feed.locator("ul.note-edition li > a").first().boundingBox();
  assert.ok(firstLink.height >= 44 && firstLink.y + firstLink.height <= 844, "first note visible and reachable by touch");
  await shoot(mobile, "home-phone");

  // An ordinary link works with the keyboard and puts focus at the start of the batch.
  const older = feed.getByRole("link", { name: "Afficher les notes précédentes" });
  await older.scrollIntoViewIfNeeded();
  const nextBox = await older.boundingBox();
  assert.ok(nextBox.height >= 44, "batch link reachable by touch");
  await older.focus();
  const batchResponse = mobile.waitForResponse(r => r.url().includes("fragment=1") && r.ok());
  await older.press("Enter");
  assert.doesNotMatch(await (await batchResponse).text(), /<html/);
  await feed.getByRole("status").filter({ hasText: "Notes précédentes affichées." }).waitFor();
  assert.equal(new URL(mobile.url()).pathname + new URL(mobile.url()).search, "/mem/app");
  const allLinks = await hrefs();
  assert.equal(allLinks.length, 19);
  assert.equal(new Set(allLinks).size, allLinks.length);
  assert.deepEqual(allLinks.slice(0, firstBatch.length), firstBatch);
  const dateHeaders = await feed.locator(".note-day time").evaluateAll(nodes => nodes.map(n => n.dateTime));
  assert.equal(new Set(dateHeaders).size, dateHeaders.length);
  assert.equal(await mobile.evaluate(() => document.activeElement.querySelector("a").getAttribute("href")), allLinks[15]);
  const resumedId = await mobile.evaluate(() => document.activeElement.id);
  assert.match(resumedId, /^feed-note-/);
  await mobile.keyboard.press("Tab");
  assert.equal(await mobile.evaluate(() => document.activeElement.getAttribute("href")), allLinks[15]);
  assert.equal(await older.count(), 0);
  await mobile.keyboard.press("Enter");
  await mobile.waitForURL("**/mem/app/note/**");
  await mobile.goBack();
  assert.ok(new URL(mobile.url()).searchParams.has("before"));
  assert.equal(new URL(mobile.url()).hash, "#" + resumedId);
  await mobile.waitForFunction(id => document.activeElement.id === id, resumedId);
  assert.equal(await mobile.evaluate(() => document.activeElement.querySelector("a").getAttribute("href")), allLinks[15]);

  const fallback = await browser.newContext({ javaScriptEnabled: false, locale: "fr-FR", storageState: await desktop.storageState() });
  const plain = await fallback.newPage();
  await plain.goto(url + "/mem/app");
  await plain.getByRole("link", { name: "Afficher les notes précédentes" }).click();
  assert.equal(await plain.locator(".note-feed ul.note-edition li").count(), 4);
  await plain.getByRole("link", { name: "Revenir au début du fil" }).click();
  assert.equal(await plain.locator(".note-feed ul.note-edition li").count(), 15);
  await fallback.close();

  // The create link stays in the bar while scrolling. A late response
  // from the feed leaves focus where the person put it in the meantime.
  await mobile.goto(url + "/mem/app");
  await older.scrollIntoViewIfNeeded();
  const topFab = mobile.getByRole("link", { name: "Nouvelle note", exact: true });
  assert.ok((await topFab.boundingBox()).y >= 0 && (await topFab.boundingBox()).y < 60);
  let deliver;
  const waitForDelivery = new Promise(resolve => { deliver = resolve; });
  let intercepted;
  const waitForRequest = new Promise(resolve => { intercepted = resolve; });
  await mobile.route("**/app?before=*&fragment=1", async route => {
    intercepted();
    await waitForDelivery;
    await route.continue();
  });
  await older.focus();
  await older.press("Enter");
  await waitForRequest;
  await mobile.keyboard.press("Tab");
  await topFab.focus();
  deliver();
  await feed.getByRole("status").filter({ hasText: "Notes précédentes affichées." }).waitFor();
  assert.ok(await topFab.evaluate(link => document.activeElement === link), "loading does not reclaim a moved focus");
  const last = noteLinks.last();
  await last.focus();
  await mobile.waitForFunction(() => {
    const bounds = document.activeElement.getBoundingClientRect();
    const nav = document.querySelector("nav.tabs").getBoundingClientRect();
    return bounds.bottom <= nav.top && bounds.top >= document.querySelector("header").getBoundingClientRect().bottom;
  });
  await mobile.unroute("**/app?before=*&fragment=1");

  await mobile.locator(".tree-drawer summary").click();
  m = await mobile.evaluate(measure, LONG_LABEL);
  assert.ok(m.tree && m.tree.sameLine && m.tree.textOverflow === "ellipsis", `phone: long label on one line (${JSON.stringify(m.tree)})`);

  // Touch targets: search, account button, menu links and sign-out at least 44 px.
  const targets = await mobile.evaluate(() => {
    const r = (sel) => { const el = document.querySelector(sel); return el ? { w: Math.round(el.getBoundingClientRect().width), h: Math.round(el.getBoundingClientRect().height) } : null; };
    return { find: r(".find input"), bubble: r(".acct > summary") };
  });
  assert.ok(targets.find && targets.find.h >= 44, `phone: search field ≥ 44 px (${JSON.stringify(targets.find)})`);
  assert.ok(targets.bubble && targets.bubble.w >= 44 && targets.bubble.h >= 44, `phone: account button ≥ 44 × 44 px (${JSON.stringify(targets.bubble)})`);
  await mobile.locator(".acct > summary").click();
  const menu = await mobile.evaluate(() => {
    const links = [...document.querySelectorAll(".acct-menu a")].map((a) => Math.round(a.getBoundingClientRect().height));
    const out = document.querySelector(".acct-out");
    return { links, out: out ? Math.round(out.getBoundingClientRect().height) : null };
  });
  assert.ok(menu.links.length >= 1 && menu.links.every((h) => h >= 44), `phone: account menu links ≥ 44 px (${menu.links})`);
  assert.ok(menu.out >= 44, `phone: sign-out ≥ 44 px (${menu.out})`);
  await mobile.locator(".acct > summary").click();
  console.log("phone", JSON.stringify({ space: m.tree }));
  await browser.close();
  console.log("ok: long titles (notes, spaces), right-aligned counter, no scrolling, Geist, note form");
} finally {
  server.kill();
  rmSync(dir, { recursive: true, force: true });
}
