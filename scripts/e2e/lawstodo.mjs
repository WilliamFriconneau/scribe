// SPDX-License-Identifier: AGPL-3.0-only
// End-to-end check of the Laws and Todo tabs on a throwaway instance (local single-user mode)
// with invented, hostile data: 150-word lines, 190 lines in one folder, a six-level chain, 240-character
// card titles, 400-character blocked reasons, the git proxy fixtures.
//
//   node lawstodo.mjs ../../target/debug/scribe
//   SHOTS=/some/dir keeps screenshots (dark and light, desktop and phone)
//   AXE_PATH=/path/to/axe.min.js uses a local axe-core; otherwise the pinned cdnjs URL is fetched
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
const port = Number(process.env.E2E_PORT || 18833);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const SECRET = randomBytes(18).toString("hex");
const dir = mkdtempSync(join(tmpdir(), "scribe-ui-lawstodo-"));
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
if (process.env.SCRIBE_UI_DIR) env.SCRIBE_UI_DIR = process.env.SCRIBE_UI_DIR;
const cli = (...args) => execFileSync(binary, args, { env, encoding: "utf8" });
cli("init");
cli("account", "create", "essai");
const key = cli("key", "create", "essai", "--label", "e2e").match(/\b[A-Za-z0-9_-]{32,}\b/)[0];
const server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
await new Promise((r) => setTimeout(r, 1500));

const failures = [];
let checks = 0;
const ok = (condition, message) => {
  checks += 1;
  if (!condition) failures.push(message);
};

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

let csrf = null;
async function api(method, path, body) {
  const headers = { authorization: `Bearer ${SECRET}`, accept: "application/json" };
  if (body !== undefined) headers["content-type"] = "application/json";
  if (method !== "GET") {
    if (!csrf) csrf = (await (await fetch(`${url}/api/bots/v1/session`, { headers })).json()).csrf;
    headers["x-csrf-token"] = csrf;
  }
  const response = await fetch(`${url}/api/bots/v1/${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await response.text();
  const json = text ? JSON.parse(text) : null;
  if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${text.slice(0, 200)}`);
  return json;
}

const words = (n, seed = "word") => Array.from({ length: n }, (_, at) => `${seed}${at}`).join(" ");

// ---- invented data -----------------------------------------------------------------------------
const FOLDERS = [
  ["assistants", "Assistants"],
  ["household", "Household"], ["household-garden", "Garden", "household"], ["household-bed", "Spring vegetable bed", "household-garden"],
  ["deep1", "Level one"], ["deep2", "Level two", "deep1"], ["deep3", "Level three", "deep2"], ["deep4", "Level four", "deep3"], ["deep5", "Level five", "deep4"], ["deep6", "Level six", "deep5"],
  ["big", "A folder with very many lines"],
  ["empty", "Empty folder"],
  ["tasks", "Tasks"], ["tasks-sub", "Subfolder of tasks", "tasks"],
  // Cards in the subtree but no task source ever chosen: the list must show them, like the badge.
  ["unchosen", "Unchosen source"], ["unchosen-sub", "Unchosen subfolder", "unchosen"],
];
for (const [name, label, parent] of FOLDERS) await tool("space_create", { name, label, ...(parent ? { parent } : {}) });
const add = (space, kind, text) => api("POST", `spaces/${space}/laws/items`, { kind, text });
for (const text of ["Answer in French.", "Never write a secret into a note.", "Keep every answer short."]) await add("assistants", "law", text);
await add("assistants", "truth", "The person works on a phone and on a computer.");
for (const text of ["Ask before deleting anything.", "Amounts are in euros, with the date.", "Never mix home and work in one answer.", "Name the source of every figure."]) await add("household", "law", text);
await add("household", "truth", "The household has a garden and a kitchen.");
await add("household", "truth", "Heating is electric.");
for (const text of ["Water in the evening.", "Compost goes in the green bin.", "Order seeds before 15 March.", words(150, "h")]) {
  try { await add("household-garden", "law", text); } catch (error) { failures.push(`seed: ${error.message}`); }
}
await add("household-garden", "truth", "The soil is clay.");
await add("household-bed", "law", "Cover the bed when frost is announced.");
await add("deep1", "law", "Level one rule.");
await add("deep1", "law", "Keep the drafts in Téléchargements.");
await add("deep3", "truth", "Level three fact.");
for (let at = 0; at < 190; at += 1) await add("big", at % 5 === 0 ? "truth" : "law", `Line ${at + 1}: ${words(12, "w")}`);
// Legacy notes: pinned, tagged as old instructions.
const keep = async (space, text, tags) => {
  const made = await tool("remember", { space, text, tags });
  const id = made.fact?.id || made.id || made.note?.id || made.note_id;
  await tool("pin", { id });
};
await keep("household-garden", "Old garden instructions\nAlways water in the evening. Never use chemical products near the vegetables. Call the neighbour before cutting the hedge in spring.", ["consignes"]);
await keep("household", "Old todo of the house\nBuy a new hose before 20 April. Check the gutters once.", ["todo"]);
for (const text of ["First invented todo\nSweep the path.", "Second invented todo\nOil the hinge."]) await keep("deep1", text, ["todo"]);
// Tickets of the folder "tasks": hostile titles and reasons.
const longTitle = `${"A card title that never ends ".repeat(10)}`.slice(0, 240);
const day = (offset) => {
  const date = new Date();
  date.setHours(12, 0, 0, 0);
  date.setDate(date.getDate() + offset);
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
};
const PERIOD = { start: day(1), due: day(10), milestone: day(20) };
const made = [];
for (const [title, period] of [
  ["Write the plan", { start_date: PERIOD.start, due_date: PERIOD.due }],
  [longTitle, {}],
  ["Order the seeds", {}],
  ["Fix the **garden** `gate`", { due_date: PERIOD.milestone }],
  ["Review the budget", {}],
  ["Call the supplier", {}],
  ["Prepare the meeting", {}],
]) {
  made.push((await api("POST", "spaces/tasks/tickets", { title, body: "Invented description of the card.", ...period })).ticket);
}
await api("POST", `spaces/tasks/tickets/${made[2].id}/transition`, { state: "in_progress", expected_version: made[2].version });
await api("POST", `spaces/tasks/tickets/${made[4].id}/transition`, { state: "needs_you", expected_version: made[4].version, question: `${"Which budget line should be cut? ".repeat(14)}`.slice(0, 400) });
await api("POST", `spaces/tasks/tickets/${made[5].id}/transition`, { state: "waiting", expected_version: made[5].version, waiting_on: [made[0].id] });
await api("POST", `spaces/tasks/tickets/${made[6].id}/transition`, { state: "needs_review", expected_version: made[6].version });
await api("POST", "spaces/tasks-sub/tickets", { title: "A card of the subfolder" });
await api("POST", "spaces/tasks/todo-source", { source: "native" });
await api("POST", "spaces/unchosen/tickets", { title: "Card of the parent" });
await api("POST", "spaces/unchosen-sub/tickets", { title: "Card of the child one" });
await api("POST", "spaces/unchosen-sub/tickets", { title: "Card of the child two" });
await api("POST", "spaces/household-garden/todo-source", { source: "git", repo: "example-org/example-repo" });

const SIZES = [[1440, 900], [1280, 800], [390, 844], [360, 800]];
async function measure(page) {
  return page.evaluate(() => {
    const vw = innerWidth;
    const root = document.querySelector(".inspector") || document.body;
    const overflowing = [...root.querySelectorAll("*")].filter((el) => {
      const box = el.getBoundingClientRect();
      if (!box.width || box.right <= vw + 1) return false;
      if (el.closest(".tooltip,.toasts,.scrim,.popover,.law-pop,.tabs,.todo-scroll,.todo-board,.law-note-text")) return false;
      return getComputedStyle(el).position !== "fixed" && getComputedStyle(el).visibility !== "hidden";
    }).map((el) => `${el.tagName.toLowerCase()}.${String(el.className).slice(0, 30)}`);
    const lineOf = (el) => parseFloat(getComputedStyle(el).lineHeight) || 20;
    const bigRadius = [...document.querySelectorAll(".inspector *")].filter((el) => {
      const radius = parseFloat(getComputedStyle(el).borderTopLeftRadius) || 0;
      if (radius <= 12 || el.matches(".switch,.btn.circular,.dot,.badge,.todo-avatar")) return false;
      const box = el.getBoundingClientRect();
      return box.width > 0 && el.textContent.trim() && box.height > lineOf(el) * 1.8;
    }).length;
    const smallTargets = matchMedia("(pointer: coarse)").matches ? [...document.querySelectorAll(".inspector button, .inspector a.btn")].filter((el) => { const b = el.getBoundingClientRect(); return b.width && (b.height < 43 || b.width < 43) && !el.closest(".tabs,.tabbar"); }).map((el) => `${el.className}|${el.textContent.trim().slice(0, 12)}|${Math.round(el.getBoundingClientRect().width)}x${Math.round(el.getBoundingClientRect().height)}`) : [];
    return { scrollOverflow: document.documentElement.scrollWidth > vw, overflowing: overflowing.slice(0, 4), bigRadius, smallTargets };
  });
}

let axeSource = null;
async function axe(page, tag) {
  try {
    if (!axeSource) axeSource = process.env.AXE_PATH ? readFileSync(process.env.AXE_PATH, "utf8") : await (await fetch("https://cdnjs.cloudflare.com/ajax/libs/axe-core/4.10.2/axe.min.js")).text();
    await page.evaluate(axeSource);
    // Contrast is measured on what is painted: wait for a sheet that is still fading in.
    await page.evaluate(() => Promise.all(document.getAnimations().filter((a) => a.effect?.getComputedTiming().iterations !== Infinity).map((a) => a.finished.catch(() => {}))));
    const result = await page.evaluate(() => axe.run(document.querySelector(".inspector") || document, { runOnly: ["wcag2a", "wcag2aa", "wcag22aa"] }));
    const bad = result.violations.filter((v) => v.impact === "serious" || v.impact === "critical");
    ok(bad.length === 0, `axe ${tag}: ${bad.map((v) => `${v.id}(${v.nodes.length}) ${v.nodes[0].target.join(" ")}`).join("; ")}`);
  } catch (error) {
    console.log(`axe skipped (${tag}): ${error.message}`);
  }
}

async function section(name, fn) {
  try {
    await fn();
  } catch (error) {
    failures.push(`${name} stopped: ${String(error.message).split("\n").slice(0, 4).join(" ")}`);
  }
}

const shot = async (page, name) => {
  if (shots) await page.screenshot({ path: join(shots, `${name}.png`) });
};
async function openTab(page, route) {
  await page.goto(`${url}/${route}`);
  if (route.includes("?")) await page.reload();
  await page.locator(".inspector .module-root, .inspector .status-page").first().waitFor();
  await page.waitForFunction(() => !document.querySelector(".inspector .skeleton"), null, { timeout: 8000 }).catch(() => {});
  await page.waitForTimeout(250);
}

let browser;
try {
  if (shots) mkdirSync(shots, { recursive: true });
  browser = await chromium.launch({ headless: true });
  skipOnboarding(browser);

  // ---- geometry, every size and theme ------------------------------------------------------------
  const ROUTES = ["#/f/household-garden/laws", "#/f/household-bed/laws", "#/f/deep6/laws", "#/f/big/laws", "#/f/empty/laws", "#/f/assistants/laws", "#/f/tasks/todo", "#/f/tasks-sub/todo", "#/f/empty/todo", "#/f/household-garden/todo?fixture=rw", "#/f/household-garden/todo?fixture=ro", "#/f/household-garden/todo?fixture=failing", "#/f/household-garden/todo?fixture=missing"];
  for (const [width, height] of SIZES) {
    for (const scheme of ["light", "dark"]) {
      const context = await browser.newContext({ viewport: { width, height }, colorScheme: scheme, locale: "fr-FR", hasTouch: width < 600, isMobile: width < 600 });
      const page = await context.newPage();
      const errors = [];
      page.on("pageerror", (error) => errors.push(error.message));
      page.on("console", (message) => message.type() === "error" && !/Failed to load resource/.test(message.text()) && errors.push(message.text()));
      await page.goto(`${url}/#token=${SECRET}`);
      await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
      for (const route of ROUTES) {
        await openTab(page, route);
        const tag = `${width}x${height} ${scheme} ${route}`;
        const m = await measure(page);
        ok(!m.scrollOverflow && !m.overflowing.length, `horizontal overflow ${tag} ${JSON.stringify(m.overflowing)}`);
        ok(m.bigRadius === 0, `large radius around several lines ${tag}`);
        ok(m.smallTargets.length === 0, `touch target under 44 px ${tag}: ${m.smallTargets.join(" ; ")}`);
        const name = `${width}-${scheme}-${route.replace(/[^a-z0-9]+/gi, "_")}`;
        if (shots && (scheme === "dark" || width === 1440 || width === 390)) await shot(page, name);
      }
      ok(errors.length === 0, `script or console errors at ${width}x${height} ${scheme}: ${errors.slice(0, 2).join(" | ")}`);
      await context.close();
    }
  }

  // ---- phone with large text --------------------------------------------------------------------
  await section("large text", async () => {
    const context = await browser.newContext({ viewport: { width: 390, height: 844 }, locale: "fr-FR", hasTouch: true, isMobile: true });
    const page = await context.newPage();
    const cdp = await context.newCDPSession(page);
    await cdp.send("Page.enable");
    await cdp.send("Page.setFontSizes", { fontSizes: { standard: 24, fixed: 24 } });
    await page.goto(`${url}/#token=${SECRET}`);
    await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
    await openTab(page, "#/f/deep1/laws");
    const cut = await page.locator(".law-list .law-text").evaluateAll((els) => els.flatMap((el) => {
      const node = [...el.childNodes].find((child) => child.nodeType === 3) || el.firstChild?.firstChild;
      if (!node) return [];
      return [...node.textContent.matchAll(/\S+/g)].filter((word) => {
        const range = document.createRange();
        range.setStart(node, word.index);
        range.setEnd(node, word.index + word[0].length);
        return range.getClientRects().length > 1;
      }).map((word) => word[0]);
    }));
    ok(cut.length === 0, `words of a law are not cut in two: ${cut.join(" ")}`);
    const notice = page.locator(".laws-root .banner", { hasText: "Level one" });
    ok((await notice.count()) === 1, "the notice about pinned todo notes names the folder");
    await notice.getByRole("button", { name: "Voir les notes" }).click();
    await page.waitForFunction(() => location.hash.startsWith("#/f/deep1/memory"));
    ok(true, "and leads to its notes");
    await context.close();
  });

  // ---- laws behaviour ---------------------------------------------------------------------------
  await section("laws", async () => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 1000 }, colorScheme: "light", locale: "fr-FR" });
    const page = await context.newPage();
    await page.goto(`${url}/#token=${SECRET}`);
    await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
    await openTab(page, "#/f/household-garden/laws");
    const text = await page.locator(".laws-root").innerText();
    ok(text.includes("Une loi est permanente"), "definition text of a law");
    ok(/\d+ ici, \d+ héritées/.test(text), `counter tells own and inherited apart: ${text.slice(0, 220)}`);
    ok(/\d+ % de la place/.test(text), `size line present: ${text.slice(0, 220)}`);
    ok(await page.locator(".law-list").first().locator("li.law-row[data-id]").count() === 5, "five own laws, including the former truth");
    ok((await page.locator(".law-collapse-head").count()) === 3, "subfolders, inherited and legacy sections");
    ok((await page.locator(".law-collapse-head", { hasText: "Anciennes notes" }).count()) === 1, "legacy section present once");
    const childrenHead = page.locator(".law-collapse-head", { hasText: "sous-dossiers" });
    await childrenHead.waitFor();
    ok((await childrenHead.getAttribute("aria-expanded")) === "false", "laws of subfolders are collapsed at first");
    await childrenHead.click();
    ok((await page.locator(".laws-root").innerText()).includes("Cover the bed when frost is announced."), "the parent reads the laws of its subfolders");
    await childrenHead.click();
    const inheritedHead = page.locator(".law-collapse-head", { hasText: "Hérité" });
    await inheritedHead.waitFor();
    ok((await inheritedHead.getAttribute("aria-expanded")) === "false", "inherited laws are collapsed at first");
    ok(!(await page.locator(".laws-root").innerText()).includes("Answer in French."), "inherited laws are hidden while collapsed");
    // adding: counter, long hint, dated hint
    const box = page.locator(".law-input");
    await box.fill(words(25));
    ok((await page.locator(".law-count").first().innerText()).includes("25 / 20"), "live counter");
    ok((await page.locator(".law-msg").first().innerText()).includes("Trop long"), "gentle hint when long");
    ok(await page.getByRole("button", { name: "Ajouter", exact: true }).isDisabled(), "add is disabled when too long");
    await box.fill("Appeler le fournisseur avant le 15 mars");
    ok((await page.locator(".law-msg").first().innerText()).includes("date"), "dated hint");
    ok(await page.getByRole("button", { name: "Créer une tâche" }).first().isVisible(), "create a task instead is offered");
    await box.fill("Ferme le portail le soir.");
    await box.press("Enter");
    await page.locator(".law-text", { hasText: "Ferme le portail le soir." }).waitFor();
    ok(true, "a law is added with Enter");
    // keyboard reorder: grab the last row, move it up, drop
    const before = await page.locator(".law-list").first().locator("li[data-id] .law-text").allInnerTexts();
    const last = page.locator(".law-list").first().locator("li[data-id]").last().locator(".law-handle");
    await last.focus();
    await page.keyboard.press("Space");
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("Space");
    await page.waitForTimeout(600);
    const after = await page.locator(".law-list").first().locator("li[data-id] .law-text").allInnerTexts();
    ok(after.join() !== before.join() && after[after.length - 2] === before[before.length - 1], `keyboard reorder: ${before.length} ${after.length}`);
    // edit inline
    await page.locator(".law-list").first().locator("li[data-id]").first().getByRole("button", { name: "Modifier la ligne" }).click();
    const edit = page.locator(".law-edit textarea");
    await edit.fill("Arrose le soir, jamais en plein soleil.");
    await page.getByRole("button", { name: "Enregistrer" }).click();
    await page.locator(".law-text", { hasText: "jamais en plein soleil" }).waitFor();
    ok(true, "inline edit saves");
    // retire with undo
    const rowsBefore = await page.locator(".law-list").first().locator("li[data-id]").count();
    await page.locator(".law-list").first().locator("li[data-id]").first().getByRole("button", { name: "Autres actions" }).click();
    await page.getByRole("menuitem", { name: "Retirer" }).click();
    ok((await page.locator(".law-list").first().locator("li[data-id]").count()) === rowsBefore - 1, "retired line disappears at once");
    await page.locator(".toast button", { hasText: "Annuler" }).click();
    ok((await page.locator(".law-list").first().locator("li[data-id]").count()) === rowsBefore, "undo brings it back");
    // why popover
    await page.locator(".law-list").first().locator("li[data-id]").first().getByRole("button", { name: "Pourquoi cette ligne ?" }).click();
    ok(await page.locator(".law-pop").isVisible(), "why popover");
    await page.keyboard.press("Escape");
    // inherited is read only and has the exception action once expanded
    await shot(page, "laws-garden-light");
    await page.evaluate(() => { const el = document.querySelector(".laws-root"); el?.scrollTo(0, el.scrollHeight); window.scrollTo(0, document.body.scrollHeight); });
    await page.waitForTimeout(250);
    await shot(page, "laws-garden-bottom-light");
    await page.evaluate(() => { const el = document.querySelector(".laws-root"); el?.scrollTo(0, 0); window.scrollTo(0, 0); });
    await shot(page, "laws-garden-inherited-collapsed-light");
    await axe(page, "laws garden");
    await inheritedHead.click();
    await page.locator(".law-source:visible").first().waitFor();
    ok((await page.locator(".law-source:visible").count()) >= 2, "inherited laws are grouped by source folder");
    // legacy: open a note, select a passage, promote to a law
    await page.locator(".law-collapse-head", { hasText: "Anciennes notes" }).click();
    await page.getByRole("button", { name: /Trier la note/ }).first().click();
    await page.locator(".law-note-text").waitFor();
    await page.evaluate(() => {
      const node = document.querySelector(".law-note-text").firstChild;
      const text = node.textContent;
      const start = text.indexOf("Always water");
      const range = document.createRange();
      range.setStart(node, start);
      range.setEnd(node, start + "Always water in the evening.".length);
      getSelection().removeAllRanges();
      getSelection().addRange(range);
    });
    await page.waitForTimeout(150);
    await shot(page, "laws-legacy-dialog-light");
    ok(await page.getByRole("button", { name: "Faire une loi" }).isEnabled(), "promote enabled with a selection");
    await page.getByRole("button", { name: "Faire une loi" }).click();
    await page.waitForTimeout(500);
    const gardenLaws = await api("GET", "spaces/household-garden/laws");
    ok(gardenLaws.effective.laws.some((entry) => entry.text === "Always water in the evening."), "promote created the law");
    ok(!("truths" in gardenLaws.effective), "the effective list has no separate truth list");
    await page.locator(".scrim").getByRole("button", { name: "Fermer" }).click();
    // an inherited law can be set aside here with a reason, from the "..." menu
    const inheritedRow = page.locator(".law-source:visible").first().locator("li[data-id]").first();
    await inheritedRow.getByRole("button", { name: "Autres actions" }).click();
    await page.getByRole("menuitem", { name: "Retirer pour ce dossier" }).click();
    await page.locator(".scrim").waitFor();
    await page.waitForTimeout(250);
    await shot(page, "laws-garden-exception-dialog-light");
    await page.getByRole("button", { name: "Écarter" }).click();
    ok(await page.locator(".scrim .err").innerText().then((value) => value.includes("pourquoi")), "an exception needs a reason");
    await page.locator(".scrim textarea").fill("Pas de chauffage dans la serre.");
    await page.getByRole("button", { name: "Écarter" }).click();
    await page.locator("h3", { hasText: "Lois écartées ici" }).waitFor();
    ok(true, "an exception on an inherited law is declared with a reason");
    await shot(page, "laws-garden-exception-light");
    await page.getByRole("button", { name: "Rétablir" }).click();
    await page.waitForTimeout(400);
    ok((await page.locator("h3", { hasText: "Lois écartées ici" }).count()) === 0, "an exception can be restored");
    // convert to todo
    await openTab(page, "#/f/household-bed/laws");
    await page.locator("li[data-id]").first().getByRole("button", { name: "Autres actions" }).click();
    await page.getByRole("menuitem", { name: "Convertir en tâche" }).click();
    await page.waitForTimeout(700);
    const tickets = await api("GET", "spaces/household-bed/tickets");
    ok(tickets.tickets.some((t) => t.title.includes("Cover the bed")), "convert to todo creates a card");
    ok((await api("GET", "spaces/household-bed/laws")).effective.laws.every((entry) => !entry.text.includes("Cover the bed")), "convert to todo retires the law");
    // empty state and general folder
    await openTab(page, "#/f/empty/laws");
    ok((await page.locator(".status-page").count()) === 1, "empty state");
    await openTab(page, "#/f/assistants/laws");
    ok((await page.locator(".laws-root").innerText()).includes("tous les dossiers"), "the general folder says its lines apply everywhere");
    // the big folder: soft hint, budget
    await openTab(page, "#/f/big/laws");
    ok((await page.locator(".law-list").first().locator("li[data-id]").count()) >= 150, "many lines render");
    ok(await page.locator(".law-soft").count() === 1, "soft hint beyond 25 laws");
    await shot(page, "laws-big-light");
    await context.close();
  });

  // ---- todo behaviour ---------------------------------------------------------------------------
  await section("todo", async () => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 1000 }, colorScheme: "light", locale: "fr-FR" });
    const page = await context.newPage();
    await page.goto(`${url}/#token=${SECRET}`);
    await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
    await openTab(page, "#/f/tasks/todo");
    ok((await page.locator(".todo-col").count()) === 5, "five native columns without the done one");
    ok((await page.locator(".todo-hit").count()) >= 7, "cards of the folder and its subfolder");
    ok((await page.locator(".todo-ms", { hasText: "Subfolder of tasks" }).count()) >= 1 && !(await page.locator(".todo-scroll").innerText()).includes("tasks-sub"), "a card of a subfolder shows the folder name, not its identifier");
    const title = page.locator(".todo-title").nth(1);
    ok(await title.evaluate((el) => el.scrollWidth <= el.clientWidth + 1 && el.scrollHeight <= el.clientHeight + 1), "a long board title is shown whole");
    ok(await page.locator(".todo-blocked > span").first().evaluate((el) => el.scrollWidth <= el.clientWidth + 1 && el.scrollHeight <= el.clientHeight + 1), "a blocked reason is shown whole");
    ok((await page.locator(".todo-title", { hasText: "Fix the garden gate" }).count()) === 1, "a card title shows no Markdown marks");
    await shot(page, "todo-native-light");
    // keyboard move: first open card to the in-progress column
    const card = page.locator(".todo-col[data-col=open] .todo-hit").first();
    const label = await card.locator(".todo-title").innerText();
    await card.focus();
    await page.keyboard.press("Space");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("Space");
    await page.locator(".todo-col[data-col=in_progress] .todo-hit", { hasText: label.slice(0, 20) }).waitFor();
    ok(true, "keyboard move with the expected version");
    // stale version: change a card on the server, then move it from the stale page
    const target = page.locator(".todo-col[data-col=open] .todo-hit").first();
    const targetTitle = await target.locator(".todo-title").innerText();
    const list = (await api("GET", "spaces/tasks/tickets")).tickets;
    const row = list.find((t) => t.title === targetTitle);
    await api("POST", `spaces/tasks/tickets/${row.id}/transition`, { state: "needs_review", expected_version: row.version });
    await target.focus();
    await page.keyboard.press("Space");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("Space");
    await page.locator(".toast", { hasText: "La carte a changé" }).waitFor();
    ok(true, "a stale move is refused with a clear message");
    // detail sheet
    await page.locator(".todo-hit").first().click();
    await page.locator(".todo-sheet").waitFor();
    ok(
      await page
        .waitForFunction(() => {
          const el = document.querySelector(".todo-sheet");
          return el && (document.activeElement === el || el.contains(document.activeElement));
        }, null, { timeout: 3000 })
        .then(() => true, () => false),
      "the sheet takes the focus",
    );
    await shot(page, "todo-sheet-light");
    await axe(page, "todo sheet");
    await page.keyboard.press("Escape");
    ok((await page.locator(".todo-sheet").count()) === 0, "Escape closes the sheet");
    // list view
    await page.getByRole("button", { name: "Liste" }).click();
    ok((await page.locator(".todo-row").count()) >= 7, "list view");
    await shot(page, "todo-list-light");
    await axe(page, "todo list");
    // hierarchy view: one todo, subfolder items shown once with their folder path, choice remembered per folder
    await page.getByRole("button", { name: "Hiérarchie" }).click();
    await page.locator(".plan .plan-item").first().waitFor();
    ok((await page.locator(".plan .plan-item").count()) >= 7, "hierarchy view lists every task of the folder and its subfolder");
    ok((await page.locator(".plan-from", { hasText: "Subfolder of tasks" }).count()) === 1, "a subfolder task shows its folder path once");
    await shot(page, "todo-hierarchy-light");
    await page.reload();
    await page.locator(".plan .plan-item").first().waitFor();
    ok((await page.getByRole("button", { name: "Hiérarchie" }).getAttribute("aria-pressed")) === "true", "the hierarchy view is remembered for this folder");
    await openTab(page, "#/f/tasks-sub/todo");
    ok((await page.locator(".plan").count()) === 0 && (await page.locator(".todo-board, .todo-list").count()) >= 1, "another folder keeps its own chosen view");
    // plan view: the same todo on a timeline, dates edited in the sheet, choice remembered per folder
    await openTab(page, "#/f/tasks/todo");
    await page.locator('.todo-views [data-view="plan"]').click();
    await page.locator(".todo-plan .todo-timeline").waitFor();
    ok((await page.locator(".todo-timeline .todo-bar").count()) >= 1, "plan view draws a bar for a ticket with a period");
    ok((await page.locator(".todo-timeline .todo-milestone").count()) >= 1, "plan view draws a milestone for a due date alone");
    ok((await page.locator(".todo-undated-row", { hasText: "A card of the subfolder" }).count()) === 1, "undated tasks include the subfolder card in the tray");
    ok((await page.locator(".todo-timeline").innerText()).includes("Fix the garden gate"), "a milestone title is shown without Markdown marks");
    const rangeBefore = await page.locator(".todo-range-label").innerText();
    await page.getByRole("button", { name: "Sept jours après" }).click();
    const rangeAfter = await page.locator(".todo-range-label").innerText();
    ok(rangeAfter !== rangeBefore, "next week moves the window");
    await page.getByRole("button", { name: "Aujourd’hui" }).click();
    ok((await page.locator(".todo-range-label").innerText()) === rangeBefore, "today returns to the first window");
    await shot(page, "todo-plan-light");
    await axe(page, "todo plan");
    await page.reload();
    await page.locator(".todo-plan .todo-timeline").waitFor();
    ok((await page.locator('.todo-views [data-view="plan"]').getAttribute("aria-pressed")) === "true", "the plan view is remembered for this folder");
    // date sheet: edit the due date of a dated ticket, then clear it
    await page.locator(".todo-timeline .todo-bar").first().click();
    await page.locator(".todo-period").waitFor();
    ok((await page.locator(".todo-period").getByLabel("Début").inputValue()) === PERIOD.start && (await page.locator(".todo-period").getByLabel("Échéance").inputValue()) === PERIOD.due, "the sheet shows the ticket period");
    await page.locator(".todo-period").getByLabel("Échéance").fill(day(12));
    await page.getByRole("button", { name: "Enregistrer les dates" }).click();
    await page.locator(".toast", { hasText: "Dates enregistrées" }).waitFor();
    let periodTickets = (await api("GET", "spaces/tasks/tickets")).tickets;
    ok(periodTickets.find((t) => t.title === "Write the plan").due_date === day(12), "saving dates calls the ticket API");
    ok(periodTickets.find((t) => t.title === "Write the plan").start_date === PERIOD.start, "the other date is kept");
    await page.getByRole("button", { name: "Effacer les dates" }).click();
    for (let attempt = 0; attempt < 30; attempt += 1) {
      periodTickets = (await api("GET", "spaces/tasks/tickets")).tickets;
      if (periodTickets.find((t) => t.title === "Write the plan").due_date === null) break;
      await new Promise((resolveWait) => setTimeout(resolveWait, 100));
    }
    const cleared = periodTickets.find((t) => t.title === "Write the plan");
    ok(cleared.start_date === null && cleared.due_date === null, "clearing dates sends nulls");
    await page.keyboard.press("Escape");
    await page.locator(".todo-undated-row", { hasText: "Write the plan" }).waitFor();
    ok(true, "a cleared ticket returns to the no-date tray");
    await page.locator(".todo-undated-row", { hasText: "Write the plan" }).getByRole("button", { name: "Dater" }).click();
    await page.locator(".todo-period").waitFor();
    ok(await page.evaluate(() => document.activeElement?.matches(".todo-period input")), "the date button opens the sheet on the period field");
    await page.keyboard.press("Escape");
    // create with dates from the dialog
    await openTab(page, "#/f/tasks-sub/todo");
    ok(await page.getByRole("button", { name: "Nouvelle tâche" }).count() === 1, "an empty todo offers one button to add a task");
    await page.getByRole("button", { name: "Nouvelle tâche" }).click();
    await page.locator(".scrim input[type=text]").fill("A task made by the test");
    await page.locator(".scrim").getByLabel("Début").fill(day(3));
    await page.locator(".scrim").getByLabel("Échéance").fill(day(8));
    await page.getByRole("button", { name: "Créer" }).click();
    await page.locator(".todo-title", { hasText: "A task made by the test" }).waitFor();
    const subTickets = (await api("GET", "spaces/tasks-sub/tickets")).tickets;
    const created = subTickets.find((t) => t.title === "A task made by the test");
    ok(created && created.start_date === day(3) && created.due_date === day(8), "creating a task sends its period");
    await page.locator('.todo-views [data-view="plan"]').click();
    await page.locator(".todo-tl-row", { hasText: "A task made by the test" }).first().waitFor();
    ok((await page.locator(".todo-timeline .todo-bar").count()) >= 1, "a dated task created in the dialog appears on the plan");
    // badge
    ok((await page.locator('.itabs [data-tab=todo] .badge').innerText()).trim().length > 0, "the Todo tab shows the open count");
    // git proxy states
    await page.getByRole("button", { name: "Tableau" }).click();
    await openTab(page, "#/f/household-garden/todo?fixture=ro");
    ok(await page.locator(".banner", { hasText: "Lecture seule" }).count() === 1, "read-only banner");
    ok(await page.locator(".todo-new").isDisabled(), "new ticket disabled when read only");
    ok((await page.locator(".todo-col").count()) >= 3, "milestone columns");
    await shot(page, "todo-git-ro-light");
    await openTab(page, "#/f/household-garden/todo?fixture=rw");
    ok(await page.locator(".todo-new").isEnabled(), "new ticket enabled when read-write");
    await page.getByRole("radio", { name: "Priorité" }).click();
    ok((await page.locator(".todo-col").count()) === 4, "priority columns");
    await shot(page, "todo-git-rw-light");
    await openTab(page, "#/f/household-garden/todo?fixture=failing");
    ok(await page.locator(".banner.danger", { hasText: "Connexion GitHub coupée" }).count() === 1, "connection failing banner");
    await shot(page, "todo-git-failing-light");
    await openTab(page, "#/f/household-garden/todo?fixture=missing");
    ok(await page.locator(".status-page", { hasText: "Connecter un dépôt" }).count() === 1, "connect a repository state");
    await openTab(page, "#/f/household-garden/todo");
    ok(await page.locator(".status-page", { hasText: "Connecter un dépôt" }).count() === 1, "no proxy backend: connect a repository state");
    await openTab(page, "#/f/empty/todo");
    ok(await page.locator(".status-page", { hasText: "Pas encore de todo" }).count() === 0, "an empty folder does not ask to choose a source");
    // Native cards of the subtree are listed although no source was chosen, and the badge agrees.
    await openTab(page, "#/f/unchosen/todo");
    ok(await page.locator(".todo-col .todo-hit").count() === 3, "cards of the folder and its subtree listed without a chosen source");
    ok(await page.locator(".status-page", { hasText: "Pas encore de todo" }).count() === 0, "no choose state when native cards exist");
    const badge = async (tab) => (await page.locator(`[role=tab][data-tab=${tab}] .badge`).first().innerText({ timeout: 1500 }).catch(() => "")).trim();
    ok((await badge("todo")) === "3", `todo badge on the todo tab: "${await badge("todo")}"`);
    for (const tab of ["memory", "files", "laws", "config"]) {
      await openTab(page, `#/f/unchosen/${tab}`);
      ok((await badge("todo")) === "3", `todo badge kept on the ${tab} tab: "${await badge("todo")}"`);
    }
    await context.close();
    // plan view on a phone: weekly list instead of the grid, no overflow, touch targets
    const phone = await browser.newContext({ viewport: { width: 390, height: 844 }, locale: "fr-FR", hasTouch: true, isMobile: true });
    const mp = await phone.newPage();
    await mp.goto(`${url}/#token=${SECRET}`);
    await mp.locator("#app .sidebar").first().waitFor({ state: "attached" });
    await openTab(mp, "#/f/tasks/todo");
    await mp.locator('.todo-views [data-view="plan"]').click();
    await mp.locator(".todo-plan-mobile").waitFor();
    ok(await mp.locator(".todo-plan-mobile").isVisible(), "plan view on a phone shows the weekly list");
    ok(!(await mp.locator(".todo-timeline").isVisible()), "the six-week grid is hidden on a phone");
    ok((await mp.locator(".todo-m-row").count()) >= 2, "weekly list rows");
    const mm = await measure(mp);
    ok(!mm.scrollOverflow && !mm.overflowing.length, `plan phone overflow: ${JSON.stringify(mm.overflowing)}`);
    ok(mm.bigRadius === 0, "plan phone radii");
    ok(mm.smallTargets.length === 0, `plan phone touch targets: ${mm.smallTargets.join(" ; ")}`);
    await shot(mp, "todo-plan-mobile-light");
    await axe(mp, "todo plan phone");
    await phone.close();
  });
} finally {
  await browser?.close();
  server.kill();
  rmSync(dir, { recursive: true, force: true });
}

console.log(`${checks} checks, ${failures.length} failures`);
for (const failure of failures) console.log(` - ${failure}`);
process.exit(failures.length ? 1 : 0);
