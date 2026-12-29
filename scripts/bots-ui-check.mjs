// Browser checks for the bots workspace front-end (crates/server/assets/bots).
// It needs no Rust build: a tiny static server serves crates/server/assets and
// the page talks to the in-page mock API (assets/bots/dev/mock-api.js).
//
//   node scripts/bots-ui-check.mjs [--shots DIR] [--port 18931]
//
// Playwright is only needed here (PLAYWRIGHT_PATH may point at it).
import { createRequire } from "node:module";
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "crates", "server", "assets");
const arg = (name, fallback) => { const i = process.argv.indexOf(name); return i > 0 ? process.argv[i + 1] : fallback; };
const port = Number(arg("--port", 18931));
const shots = arg("--shots", "");
if (shots) fs.mkdirSync(shots, { recursive: true });

const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".png": "image/png", ".webmanifest": "application/manifest+json" };
const server = http.createServer((req, res) => {
  let p = decodeURIComponent(new URL(req.url, "http://x").pathname);
  if (p.endsWith("/")) p += "index.html";
  const file = path.join(root, p);
  if (!file.startsWith(root) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) { res.writeHead(404).end("not found"); return; }
  res.writeHead(200, { "Content-Type": TYPES[path.extname(file)] || "application/octet-stream" });
  fs.createReadStream(file).pipe(res);
}).listen(port, "127.0.0.1");
const base = `http://127.0.0.1:${port}/bots/`;

const failures = [];
let passed = 0;
const check = (name, ok, detail = "") => { if (ok) passed++; else failures.push(`${name} ${detail}`); console.log(`${ok ? "PASS" : "FAIL"}  ${name}${ok ? "" : " " + detail}`); };

const browser = await chromium.launch({ headless: true });
const errors = [];
async function open(opts = {}, url = base + "dev/index.html") {
  const context = await browser.newContext({ viewport: opts.viewport || { width: 1280, height: 800 }, colorScheme: opts.scheme || "light", serviceWorkers: "allow" });
  const page = await context.newPage();
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
  page.on("request", (r) => { if (!r.url().startsWith(`http://127.0.0.1:${port}`) && !r.url().startsWith("data:")) errors.push(`external request ${r.url()}`); });
  await page.goto(url);
  if (opts.largeText) await page.addStyleTag({ content: "html{font-size:200% !important}" });
  return { context, page };
}
const noSideways = (page) => page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1);
const shot = (page, name) => shots && page.screenshot({ path: path.join(shots, name), fullPage: false });

// 1. Widget catalogue against the mock
{
  const { context, page } = await open({}, base + "dev/widgets-test.html");
  await page.waitForFunction(() => document.body.dataset.result, null, { timeout: 20000 });
  const lines = await page.$$eval("#results li", (li) => li.map((x) => `${x.dataset.ok === "true" ? "ok" : "FAIL"} ${x.textContent}`));
  const bad = lines.filter((l) => l.startsWith("FAIL"));
  check(`widget catalogue test page (${lines.length} checks)`, bad.length === 0, bad.join(" | "));
  await context.close();
}

// 2. The app at desktop and phone width, both themes, plus large text
for (const [label, viewport, scheme, largeText] of [
  ["1280-light", { width: 1280, height: 800 }, "light", false],
  ["1280-dark", { width: 1280, height: 800 }, "dark", false],
  ["390-light", { width: 390, height: 844 }, "light", false],
  ["390-dark", { width: 390, height: 844 }, "dark", false],
  ["390-large-text", { width: 390, height: 844 }, "light", true],
  ["zoom-200-dark", { width: 640, height: 800 }, "dark", true],
]) {
  const { context, page } = await open({ viewport, scheme, largeText });
  await page.waitForSelector(".tree-item", { state: "attached" });
  await page.waitForFunction(() => document.querySelector(".link-status")?.textContent === "Connected");
  if (viewport.width < 1100) await page.click(".menu-btn"), await page.click('.tree-item[data-id="garden"]');
  else await page.click('.tree-item[data-id="garden"]');
  await page.waitForFunction(() => document.title.startsWith("Garden"));
  await page.waitForFunction(() => document.querySelector(".link-status")?.textContent === "Connected");
  await page.fill("#composer-input", "demo");
  await page.press("#composer-input", "Enter");
  await page.waitForSelector('.widget[data-kind="attachment"]');
  await page.waitForFunction(() => !document.querySelector(".messages[aria-busy]"));
  check(`${label}: no sideways scroll`, await noSideways(page));
  const clipped = await page.evaluate(() => [...document.querySelectorAll(".widget, .bubble, .tab, .btn, .input")].filter((e) => e.offsetParent && e.scrollWidth > e.clientWidth + 1 && getComputedStyle(e).overflowX === "visible").map((e) => e.className).slice(0, 5));
  check(`${label}: nothing clipped`, clipped.length === 0, clipped.join(","));
  check(`${label}: theme applied`, (await page.evaluate(() => getComputedStyle(document.body).backgroundColor)) === (scheme === "dark" ? "rgb(14, 16, 19)" : "rgb(246, 247, 249)"));
  if (viewport.width < 1100) await page.keyboard.press("Escape");
  await page.evaluate(() => { document.querySelector(".messages").scrollTo(0, 0); window.scrollTo(0, 0); });
  await shot(page, `${label}-chat.png`);
  await page.evaluate(() => { const m = document.querySelector(".messages"); m.scrollTop = m.scrollHeight; window.scrollTo(0, document.body.scrollHeight); });
  await shot(page, `${label}-chat-end.png`);
  for (const tab of ["tickets", "config", "terminal"]) {
    await page.click(`#tab-${tab}`);
    await page.waitForTimeout(150);
    check(`${label}: ${tab} tab without sideways scroll`, await noSideways(page));
    check(`${label}: ${tab} tab has no stray "null" or "undefined" text`, !/\b(null|undefined)\b/.test(await page.evaluate(() => document.body.innerText)));
    if (viewport.width < 1100) check(`${label}: ${tab} tab hides the chat pane`, await page.isHidden("#pane-chat") && await page.isVisible(`#pane-${tab}`));
    if (label === "390-large-text" || label === "1280-dark" || label === "390-light") await shot(page, `${label}-${tab}.png`);
  }
  await context.close();
}

// 3. Keyboard, names, focus, switch
{
  const { context, page } = await open({ viewport: { width: 1280, height: 800 } });
  await page.waitForSelector(".tree-item");
  check("switch: Home is current, Memory links to /mem", (await page.getAttribute(".switch-link[aria-current]", "aria-current")) === "page" && (await page.getAttribute('.switch-link:not([aria-current])', "href")) === "/mem");
  await page.keyboard.press("Tab");
  check("skip link is first and visible on focus", await page.evaluate(() => document.activeElement.classList.contains("skip") && document.activeElement.getBoundingClientRect().top >= 0));
  const treeItem = page.locator('.tree-item[tabindex="0"]');
  await treeItem.focus();
  const ring = await page.evaluate(() => { const s = getComputedStyle(document.activeElement); return parseFloat(s.outlineWidth) >= 2 && s.outlineStyle !== "none"; });
  check("focus ring visible on tree item", ring);
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => !document.title.startsWith("Workspace"));
  await page.waitForFunction(() => document.querySelector(".link-status")?.textContent === "Connected");
  check("tree: arrow keys and Enter select a space", /^.+ · Scribe$/.test(await page.title()) && (await page.getAttribute('[role=treeitem][aria-selected=true]', "data-id")) !== null);
  await page.focus('.tree-item[aria-selected="true"]');
  const selectedId = await page.getAttribute('.tree-item[aria-selected="true"]', "data-id");
  await page.keyboard.press("ArrowLeft");
  const movedTo = await page.evaluate(() => document.activeElement.dataset.id);
  check("tree: ArrowLeft on a leaf moves to its parent", !!movedTo && movedTo !== selectedId, `${selectedId} -> ${movedTo}`);
  const unnamed = await page.evaluate(() => [...document.querySelectorAll("button, input, select, textarea, a[href]")].filter((e) => e.offsetParent).filter((e) => {
    const labelled = e.getAttribute("aria-label") || e.getAttribute("aria-labelledby") || (e.labels && e.labels.length) || e.textContent.trim();
    return !labelled;
  }).map((e) => e.outerHTML.slice(0, 80)));
  check("every visible control has an accessible name", unnamed.length === 0, unnamed.join(" | "));
  await page.fill("#composer-input", "form");
  await page.press("#composer-input", "Enter");
  await page.waitForSelector('.widget[data-kind="form"]');
  await page.focus('.widget[data-kind="form"] input[name="title"]');
  await page.keyboard.type("Keyboard ticket");
  await page.keyboard.press("Tab"); await page.keyboard.press("Tab"); await page.keyboard.press("Space");
  await page.keyboard.press("Tab"); await page.keyboard.press("Enter");
  await page.waitForSelector('.widget[data-kind="form"][data-state="done"]');
  check("form is operable with the keyboard alone", true);
  const live = await page.evaluate(() => [document.querySelector(".messages").getAttribute("role"), !!document.querySelector(".w-status[role=status]")]);
  check("conversation is a log region; widgets have status regions", live[0] === "log" && live[1]);
  check("terminal tab is marked unavailable and never connected", await (async () => {
    await page.click("#tab-terminal");
    await page.waitForSelector(".pane-state h3");
    return (await page.textContent(".pane-state h3")) === "Terminal unavailable" && !(await page.evaluate(() => window.__termOpened));
  })());
  await context.close();
}

// 3b. Tickets panel on the ticket routes: claim with a lease, comment, states, versions, close guard
{
  const { context, page } = await open({});
  await page.waitForSelector(".tree-item");
  await page.click("#tab-tickets");
  await page.waitForSelector(".ticket");
  const card = () => page.locator(".ticket", { hasText: "Panel check" });
  await page.fill(".ticket-form input", "Panel check");
  await page.click(".ticket-form button[type=submit]");
  await card().waitFor();
  check("tickets: a ticket is created through the route and listed open", /Open/.test(await card().locator(".badge").textContent()));
  await card().getByRole("button", { name: "Claim" }).click();
  await page.waitForFunction(() => [...document.querySelectorAll(".ticket")].some((t) => /Panel check/.test(t.textContent) && /Claimed by alice/.test(t.textContent)));
  check("tickets: a claim is a lease held by the person and shows In progress", /In progress/.test(await card().locator(".badge").textContent()) && (await card().getByRole("button", { name: "Release" }).count()) === 1);
  await card().locator("form input").fill("Started");
  await card().getByRole("button", { name: "Comment", exact: true }).click();
  await page.waitForFunction(() => [...document.querySelectorAll(".ticket")].some((t) => /alice: Started/.test(t.textContent)));
  check("tickets: a comment is listed with its author", true);
  await card().locator("select").selectOption("needs_you");
  await card().getByRole("button", { name: "Set state" }).click();
  check("tickets: needs_you without a question is refused with a message", await card().locator(".panel-status", { hasText: "question is required" }).waitFor({ timeout: 3000 }).then(() => true, () => false));
  await card().locator('input[maxlength="600"]').first().fill("Which colour?");
  await card().getByRole("button", { name: "Set state" }).click();
  await page.waitForFunction(() => [...document.querySelectorAll(".ticket")].some((t) => /Needs you/.test(t.textContent) && /Question: Which colour/.test(t.textContent)));
  await card().locator("select").selectOption("done");
  await card().getByRole("button", { name: "Set state" }).click();
  check("tickets: a ticket with an unanswered question cannot be closed", await card().locator(".panel-status", { hasText: "Cannot close: unanswered question" }).waitFor({ timeout: 3000 }).then(() => true, () => false));
  await card().locator("form input").fill("Blue");
  await card().getByRole("button", { name: "Comment", exact: true }).click();
  await page.waitForFunction(() => [...document.querySelectorAll(".ticket")].some((t) => /Panel check/.test(t.textContent) && /Open/.test(t.querySelector(".badge").textContent)));
  check("tickets: the person's comment answers the question", true);
  await card().locator("select").selectOption("done");
  await card().getByRole("button", { name: "Set state" }).click();
  await page.waitForFunction(() => ![...document.querySelectorAll(".ticket")].some((t) => /Panel check/.test(t.textContent)));
  await page.check(".tickets-done, #pane-tickets input[type=checkbox]");
  await card().waitFor();
  check("tickets: a done ticket leaves the list and comes back with Show done", /Done/.test(await card().locator(".badge").textContent()));
  await page.reload();
  await page.waitForSelector(".tree-item");
  await page.click("#tab-tickets");
  await page.waitForSelector(".ticket");
  check("tickets: the list is read from the server again after a reload", (await card().count()) === 0);
  await context.close();
}

// 4. Terminal offered, auth gate, reconnect, offline shell, PWA files
{
  const { context, page } = await open({}, base + "dev/index.html?terminal=1");
  await page.waitForSelector(".tree-item");
  await page.click("#tab-terminal");
  await page.waitForSelector(".xterm", { timeout: 8000 });
  check("terminal connects when the server offers it", (await page.evaluate(() => window.__termOpened)) === 1);
  await page.waitForFunction(() => document.querySelector(".xterm-rows")?.textContent.includes("mock terminal"));
  check("terminal shows output from the server", true);
  await shot(page, "1280-terminal-available.png");
  await context.close();
}
{
  const { context, page } = await open({}, base + "dev/index.html?auth=token");
  await page.waitForSelector(".gate");
  check("401 shows a sign-in gate instead of data", (await page.textContent(".gate h2")) === "Sign in required" && (await page.locator(".tree-item").count()) === 0);
  await shot(page, "1280-gate.png");
  await page.fill("#token-input", "dev-token");
  await page.press("#token-input", "Enter");
  await page.waitForSelector(".tree-item");
  await page.waitForFunction(() => document.querySelector(".link-status")?.textContent === "Connected");
  check("bearer token unlocks the workspace (REST and WebSocket)", true);
  check("token is not left in the URL", !page.url().includes("dev-token"));
  await context.close();
}
{
  const { context, page } = await open();
  await page.waitForFunction(() => document.querySelector(".link-status")?.textContent === "Connected");
  await page.evaluate(() => [...window.__mockSockets].forEach((s) => s.drop()));
  await page.waitForFunction(() => /Reconnecting/.test(document.querySelector(".link-status").textContent));
  check("dropped socket: composer disabled while reconnecting", await page.isDisabled("#composer-input"));
  await page.waitForFunction(() => document.querySelector(".link-status")?.textContent === "Connected", null, { timeout: 8000 });
  check("socket reconnects by itself", !(await page.isDisabled("#composer-input")));
  await context.setOffline(true);
  await page.evaluate(() => window.dispatchEvent(new Event("offline")));
  check("offline banner shown", await page.isVisible(".banner"));
  await shot(page, "1280-offline.png");
  const sw = await page.evaluate(async () => { const r = await navigator.serviceWorker.ready; return !!r.active; });
  check("service worker active", sw);
  await context.setOffline(false);
  await context.close();
}
{
  // The real index.html (no mock) is precached by the service worker at install.
  const mark = errors.length; // the missing API and the offline reload log errors on purpose
  const { context, page } = await open({}, base);
  await page.waitForSelector(".gate");
  await page.evaluate(async () => { const r = await navigator.serviceWorker.ready; return !!r.active; });
  await page.waitForTimeout(500);
  await context.setOffline(true);
  await page.reload();
  await page.waitForSelector(".header");
  check("offline reload serves the precached app shell", (await page.locator(".switch").count()) === 1);
  check("offline without a server: clear retry state, no blank page", (await page.textContent(".gate h2")) === "Cannot load the workspace");
  await shot(page, "1280-offline-shell.png");
  errors.length = mark;
  await context.setOffline(false);
  await context.close();
}
{
  const { context, page } = await open();
  const manifest = await page.evaluate(async () => { const r = await fetch(document.querySelector('link[rel=manifest]').href); return r.json(); });
  check("manifest has name, start_url, standalone display", manifest.name && manifest.start_url && manifest.display === "standalone");
  const icons = await Promise.all(manifest.icons.map(async (i) => (await page.evaluate(async (u) => (await fetch(u)).status, new URL(i.src, base).href)) === 200));
  check("every manifest icon exists", icons.every(Boolean), JSON.stringify(manifest.icons.map((i) => i.src)));
  await context.close();
}

check("no console errors, page errors or external requests", errors.length === 0, errors.slice(0, 4).join(" | "));
await browser.close();
server.close();
console.log(`\n${passed} passed, ${failures.length} failed`);
if (failures.length) { console.log(failures.join("\n")); process.exit(1); }
