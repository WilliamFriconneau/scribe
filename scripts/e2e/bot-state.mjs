// SPDX-License-Identifier: AGPL-3.0-only
// End-to-end check of the bot run state in the folder tree and folder header (#337):
// working with elapsed time and task title, waiting on a person, another bot or a build,
// idle with the last activity time, stopped on an error, a collapsed parent with an active
// child, live updates without a reload within 2 s, timer tick, and a server restart that
// never leaves a bot shown as working.
//
//   node bot-state.mjs ../../target/debug/scribe      (SHOTS=<dir> keeps screenshots)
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
const port = Number(process.env.E2E_PORT || 18857);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const SECRET = randomBytes(18).toString("hex");
const dir = mkdtempSync(join(tmpdir(), "scribe-bot-state-"));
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

function startServer() {
  const child = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
  return child;
}
async function waitServer() {
  for (let at = 0; at < 60; at += 1) {
    try {
      const response = await fetch(`${url}/healthz`);
      if (response.ok) return;
    } catch { /* starting */ }
    await new Promise((resolveWait) => setTimeout(resolveWait, 100));
  }
  throw new Error("the server did not answer");
}
let server = startServer();
await waitServer();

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

async function api(path, method = "GET", body) {
  const response = await fetch(`${url}/api/bots/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${SECRET}`, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await response.text();
  const parsed = text ? JSON.parse(text) : null;
  if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${text}`);
  return parsed;
}

const FOLDERS = [
  ["state-idle", "Idle corner"],
  ["state-working", "Working corner"],
  ["state-waiting", "Waiting corner"],
  ["state-error", "Error corner"],
  ["active-parent", "Active parent"],
  ["active-child", "Active child", "active-parent"],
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
    failures.push(`${name} section stopped: ${String(error.stack || error.message).split("\n").slice(0, 4).join(" ")}`);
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

  async function openPage({ width = 1440, height = 900, scheme = "light", lang = "en", mobile = false, largeText = 0, route = "#/" } = {}) {
    const context = await browser.newContext({
      viewport: { width, height },
      colorScheme: scheme,
      locale: lang === "fr" ? "fr-FR" : "en-US",
      reducedMotion: "reduce",
      ...(mobile ? { hasTouch: true, isMobile: true } : {}),
    });
    await context.addInitScript((code) => {
      try { localStorage.setItem("scribe.ui.lang", code); } catch { /* storage blocked */ }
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
    await page.goto(`${url}/${route}`);
    await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
    return { context, page };
  }

  async function openChat(page, folder) {
    await page.goto(`${url}/#/f/${folder}/chat`);
    await page.locator("#chat-input").waitFor();
    await page.waitForFunction(() => /^(Ready|No engine linked · Fix)$/.test(document.querySelector(".chat-state")?.textContent.trim() ?? ""), null, { timeout: 8000 });
    await page.locator(`.sidebar .trow[data-id="${folder}"]`).waitFor({ state: "visible" });
  }

  async function say(page, text) {
    await page.locator("#chat-input").fill(text);
    await page.locator("#chat-input").press("Enter");
  }

  async function ready(page) {
    await page.waitForFunction(() => /^(Ready|No engine linked)/.test(document.querySelector(".chat-state")?.textContent.trim() ?? ""), null, { timeout: 15000 });
  }

  const rowState = (page, folder) => page.locator(`.sidebar .trow[data-id="${folder}"] .state-block`).first();
  const headerState = (page) => page.locator(".chat-pane > .hb .folder-state");

  // ---- four states, wait reasons, collapsed parent, live within 2 s -----------------------------
  await section("live states", async () => {
    const { context, page } = await openPage({ route: "#/f/state-idle/chat" });
    await page.locator('.sidebar .trow[data-id="state-idle"]').waitFor();
    const initial = await rowState(page, "state-idle").innerText();
    ok(initial.includes("Idle") && initial.includes("No activity yet"), `idle before any turn says no activity (${initial})`);

    // Idle after a turn: last activity time in row and header.
    await openChat(page, "state-idle");
    await say(page, "hello");
    await ready(page);
    await page.waitForFunction(() => document.querySelector('.sidebar .trow[data-id="state-idle"] .bot-detail')?.textContent.startsWith("Last activity"), null, { timeout: 2000 });
    ok((await rowState(page, "state-idle").innerText()).includes("Last activity"), "idle row shows the time of the last activity");
    ok((await headerState(page).innerText()).includes("Last activity"), "idle header shows the time of the last activity");
    ok((await headerState(page).innerText()).includes("Idle"), "idle header names the state");
    await shoot(page, "1440-light-header-idle");

    // Working: a slow turn shows within 2 s, with elapsed time, task title, and a live timer.
    await openChat(page, "state-working");
    const started = Date.now();
    await say(page, "slow");
    await page.waitForFunction(() => document.querySelector('.sidebar .trow[data-id="state-working"] .state-block')?.dataset.botState === "working", null, { timeout: 2000 });
    const appeared = Date.now() - started;
    ok(appeared <= 2000, `working appears in the tree within 2 s (${appeared} ms)`);
    const workingRow = await rowState(page, "state-working").innerText();
    const workingHead = await headerState(page).innerText();
    ok(/Working for \d+ (s|min)/.test(workingRow), `working row says for how long (${workingRow})`);
    ok(workingRow.includes("slow"), `working row shows the task title (${workingRow})`);
    ok(/Working for \d+ (s|min)/.test(workingHead) && workingHead.includes("slow"), `working header says elapsed time and task title (${workingHead})`);
    ok(await page.locator('.sidebar .trow[data-id="state-working"] .dot.busy').count() === 1, "working uses the busy dot shape");
    ok(await page.locator('.sidebar .trow[data-id="state-working"] .dot.warn').count() === 0, "working is not only a colour change");
    await shoot(page, "1440-light-header-working");
    await page.waitForFunction(() => /Working for [1-9]\d* s/.test(document.querySelector('.sidebar .trow[data-id="state-working"] .bot-label')?.textContent ?? ""), null, { timeout: 2500 });
    ok(true, "elapsed time ticks while the bot works");

    // Finish: stopping the turn brings the row and header back to idle within 2 s.
    const stop = page.locator('button[aria-label="Stop the reply"]');
    await stop.waitFor({ timeout: 5000 });
    const stopping = Date.now();
    await stop.click();
    await page.waitForFunction(() => document.querySelector('.sidebar .trow[data-id="state-working"] .state-block')?.dataset.botState === "idle", null, { timeout: 2000 });
    const finished = Date.now() - stopping;
    ok(finished <= 2000, `finishing reaches the tree within 2 s (${finished} ms)`);
    ok((await headerState(page).innerText()).includes("Idle"), "finishing updates the header to idle");
    await ready(page);

    // Error: a failed turn shows stopped on an error within 2 s.
    await openChat(page, "state-error");
    const failing = Date.now();
    await say(page, "error");
    await page.waitForFunction(() => document.querySelector('.sidebar .trow[data-id="state-error"] .state-block')?.dataset.botState === "error", null, { timeout: 2000 });
    const failed = Date.now() - failing;
    ok(failed <= 2000, `failure reaches the tree within 2 s (${failed} ms)`);
    const errorRow = await rowState(page, "state-error").innerText();
    const errorHead = await headerState(page).innerText();
    ok(errorRow.includes("Stopped on an error") && errorHead.includes("Stopped on an error"), `error is spelled out in row and header (${errorRow} / ${errorHead})`);
    ok(await page.locator('.sidebar .trow[data-id="state-error"] .dot.danger').count() === 1, "error uses the diamond dot shape");
    await shoot(page, "1440-light-header-error");
    await ready(page);

    // Waiting for a person: an approval waits; row and header say what it waits for.
    await openChat(page, "state-waiting");
    const waitingAt = Date.now();
    await say(page, "approval");
    await page.waitForFunction(() => document.querySelector('.sidebar .trow[data-id="state-waiting"] .state-block')?.dataset.botState === "waiting", null, { timeout: 2000 });
    const waited = Date.now() - waitingAt;
    ok(waited <= 2000, `waiting reaches the tree within 2 s (${waited} ms)`);
    const waitRow = await rowState(page, "state-waiting").innerText();
    const waitHead = await headerState(page).innerText();
    ok(waitRow.includes("Waiting for a person") && waitRow.includes("Read notes in the current scope"), `waiting on a person names the reason (${waitRow})`);
    ok(waitHead.includes("Waiting for a person") && waitHead.includes("Read notes in the current scope"), `waiting header names the reason (${waitHead})`);
    ok(await page.locator('.sidebar .trow[data-id="state-waiting"] .dot.warn').count() === 1, "waiting uses the triangle dot shape");
    await page.waitForFunction(() => {
      const badge = document.querySelector('a[data-page="approvals"] .badge');
      return badge && !badge.hidden && badge.textContent === "1";
    }, null, { timeout: 2000 });
    ok(true, "the approvals badge shows a pending request within 2 s");
    await shoot(page, "1440-light-header-waiting");

    // Settle the approval, then wait on a build, then on another bot, all live without reload.
    await page.locator(".widget.w-approval").first().getByRole("button", { name: "Approve" }).click();
    await page.waitForFunction(() => document.querySelector('.sidebar .trow[data-id="state-waiting"] .state-block')?.dataset.botState === "idle", null, { timeout: 2000 });
    ok(true, "settling the approval brings the bot back to idle within 2 s");
    await page.waitForFunction(() => document.querySelector('a[data-page="approvals"] .badge')?.hidden === true, null, { timeout: 2000 });
    ok(true, "the approvals badge clears within 2 s");
    await ready(page);

    const build = (await api("/spaces/state-waiting/tickets", "POST", { title: "Compile the release build" })).ticket;
    const draft = (await api("/spaces/state-waiting/tickets", "POST", { title: "Draft the release notes" })).ticket;
    const buildStarted = Date.now();
    await api(`/spaces/state-waiting/tickets/${draft.id}/transition`, "POST", {
      state: "waiting", expected_version: draft.version, waiting_on: [build.id],
    });
    await page.waitForFunction(() => {
      const row = document.querySelector('.sidebar .trow[data-id="state-waiting"] .state-block');
      return row?.dataset.botState === "waiting" && row.textContent.includes("Waiting for a build") && row.textContent.includes("Compile the release build");
    }, null, { timeout: 2000 });
    ok(Date.now() - buildStarted <= 2000, "waiting on a build updates the tree within 2 s");
    ok((await headerState(page).innerText()).includes("Waiting for a build"), "the header says waiting for a build");

    const current = (await api(`/spaces/state-waiting/tickets/${draft.id}`)).ticket;
    await api(`/spaces/state-waiting/tickets/${draft.id}/transition`, "POST", { state: "done", expected_version: current.version, result: "Drafted" });
    const other = (await api("/spaces/state-waiting/tickets", "POST", { title: "Water the garden" })).ticket;
    const check = (await api("/spaces/state-waiting/tickets", "POST", { title: "Check the pond" })).ticket;
    await api(`/spaces/state-waiting/tickets/${check.id}/transition`, "POST", {
      state: "waiting", expected_version: check.version, waiting_on: [other.id],
    });
    await page.waitForFunction(() => {
      const row = document.querySelector('.sidebar .trow[data-id="state-waiting"] .state-block');
      return row?.dataset.botState === "waiting" && row.textContent.includes("Waiting for another bot") && row.textContent.includes("Water the garden");
    }, null, { timeout: 2000 });
    ok(true, "waiting on another bot names the bot and its ticket");

    // A collapsed parent still says a child is active (waiting child, parent folded).
    await openChat(page, "active-child");
    await say(page, "approval");
    await page.waitForFunction(() => document.querySelector('.sidebar .trow[data-id="active-child"] .state-block')?.dataset.botState === "waiting", null, { timeout: 2000 });
    const parentRow = page.locator('.sidebar .trow[data-id="active-parent"]');
    if ((await parentRow.getAttribute("aria-expanded")) === "true") await parentRow.locator(".tw").click();
    await page.waitForFunction(() => document.querySelector('.sidebar .trow[data-id="active-parent"]')?.getAttribute("aria-expanded") === "false", null, { timeout: 2000 });
    ok(!(await page.locator('.sidebar .trow[data-id="active-child"]').count()), "the active child is hidden under its collapsed parent");
    const collapsed = await parentRow.innerText();
    ok(collapsed.includes("Subfolder waiting"), `the collapsed parent says its child waits (${collapsed})`);
    ok(await parentRow.locator('.bot-line[data-bot-state="child"] .dot.warn').count() === 1, "the parent waiting line has the triangle shape");
    await shoot(page, "1440-light-collapsed");
    await openChat(page, "active-parent");
    ok((await headerState(page).innerText()).includes("Subfolder waiting"), "the folder header of the parent says its child waits");
    ok(page.errors.length === 0, `no page error ${page.errors.slice(0, 2).join(" | ")}`);
    await context.close();
  });

  // ---- the Tree page cards agree with the sidebar and update in place live ----------------------
  await section("tree page", async () => {
    const { context, page } = await openPage({ width: 1440, height: 1050, route: "#/" });
    await page.locator('.tnode[data-id="state-working"]').waitFor({ timeout: 8000 });
    const status = (folder) => page.locator(`.tnode[data-id="${folder}"] .status`).innerText();
    ok(/Idle · Last activity \d\d:\d\d/.test(await status("state-idle")), `tree card idle shows last activity (${await status("state-idle")})`);
    ok((await status("state-error")).includes("Stopped on an error"), `tree card error says stopped (${await status("state-error")})`);
    ok((await status("state-waiting")).includes("Waiting for another bot") && (await status("state-waiting")).includes("Water the garden"), `tree card waiting says what it waits for (${await status("state-waiting")})`);
    const parentCard = page.locator('.tnode[data-id="active-parent"]');
    if ((await parentCard.getAttribute("aria-expanded")) === "true") await parentCard.locator(".tog").click();
    await page.waitForFunction(() => document.querySelector('.tnode[data-id="active-parent"]')?.getAttribute("aria-expanded") === "false" && !document.querySelector('.tnode[data-id="active-child"]'));
    ok((await parentCard.locator(".status").innerText()).includes("Subfolder waiting"), `collapsed tree card says its child waits (${await parentCard.locator(".status").innerText()})`);
    ok(await parentCard.locator(".dot.warn").count() === 1, "the parent tree card uses the waiting triangle");
    const trigger = await openPage({ width: 900, height: 700, route: "#/f/state-working/chat" });
    await trigger.page.locator("#chat-input").waitFor();
    await trigger.page.waitForFunction(() => /^(Ready|No engine linked)/.test(document.querySelector(".chat-state")?.textContent.trim() ?? ""), null, { timeout: 8000 });
    await say(trigger.page, "slow");
    await page.waitForFunction(() => document.querySelector('.tnode[data-id="state-working"] .status')?.textContent.includes("Working for") && document.querySelector('.tnode[data-id="state-working"] .status')?.textContent.includes("slow"), null, { timeout: 2000 });
    ok(await page.locator('.tnode[data-id="state-working"] .dot.busy').count() === 1, "tree card working updates live with elapsed time and title");
    await shoot(page, "1440-light-tree-page");
    await trigger.page.locator('button[aria-label="Stop the reply"]').click();
    await page.waitForFunction(() => !document.querySelector('.tnode[data-id="state-working"] .status')?.textContent.includes("Working for"), null, { timeout: 2000 });
    ok(page.errors.length === 0, `tree page error ${page.errors.slice(0, 2).join(" | ")}`);
    await trigger.context.close();
    await context.close();
  });

  // ---- screenshots: four states + collapsed active parent in every variant ----------------------
  const variants = [
    { name: "1440-light-states", width: 1440, height: 900, scheme: "light", lang: "en", largeText: 0 },
    { name: "1440-dark-states", width: 1440, height: 900, scheme: "dark", lang: "en", largeText: 0 },
    { name: "1440-large-states", width: 1440, height: 900, scheme: "light", lang: "en", largeText: 24 },
    { name: "1440-french-states", width: 1440, height: 900, scheme: "light", lang: "fr", largeText: 0 },
    { name: "390-light-states", width: 390, height: 844, scheme: "light", lang: "en", mobile: true, largeText: 0 },
    { name: "390-large-states", width: 390, height: 844, scheme: "light", lang: "en", mobile: true, largeText: 24 },
  ];
  for (const variant of variants) {
    await section(`shots ${variant.name}`, async () => {
      const { context, page } = await openPage({ ...variant, route: variant.mobile ? "#/" : "#/f/state-idle/chat" });
      await page.locator('.sidebar .trow[data-id="state-working"]').waitFor();
      if (!variant.mobile) await page.locator("#chat-input").waitFor({ timeout: 8000 });
      const parent = page.locator('.sidebar .trow[data-id="active-parent"]');
      if ((await parent.getAttribute("aria-expanded")) === "true") await parent.locator(".tw").click();
      await page.waitForFunction(() => document.querySelector('.sidebar .trow[data-id="active-parent"]')?.getAttribute("aria-expanded") === "false");
      const trigger = await openPage({ width: 900, height: 700, route: "#/f/state-working/chat" });
      await trigger.page.locator("#chat-input").waitFor();
      await trigger.page.waitForFunction(() => /^(Ready|No engine linked)/.test(document.querySelector(".chat-state")?.textContent.trim() ?? ""), null, { timeout: 8000 });
      await say(trigger.page, "slow");
      await page.waitForFunction(() => document.querySelector('.sidebar .trow[data-id="state-working"] .state-block')?.dataset.botState === "working", null, { timeout: 2000 });
      if (!variant.mobile) await page.locator(".chat-pane > .hb .folder-state").waitFor({ timeout: 5000 });
      const shown = await page.evaluate(() => {
        const states = [...document.querySelectorAll(".sidebar .state-block")].map((el) => el.dataset.botState);
        const parentRow = document.querySelector('.sidebar .trow[data-id="active-parent"]');
        return {
          states,
          collapsed: parentRow?.getAttribute("aria-expanded") === "false" && (parentRow?.textContent.includes("Subfolder waiting") || parentRow?.textContent.includes("Sous-dossier en attente")),
          childHidden: !document.querySelector('.sidebar .trow[data-id="active-child"]'),
          overflow: document.documentElement.scrollWidth > innerWidth + 1,
          working: document.querySelector('.sidebar .trow[data-id="state-working"] .state-block')?.textContent ?? "",
          waiting: document.querySelector('.sidebar .trow[data-id="state-waiting"] .state-block')?.textContent ?? "",
          error: document.querySelector('.sidebar .trow[data-id="state-error"] .state-block')?.textContent ?? "",
          idle: document.querySelector('.sidebar .trow[data-id="state-idle"] .state-block')?.textContent ?? "",
          header: document.querySelector(".chat-pane > .hb .folder-state")?.textContent ?? "",
          parentShape: Boolean(parentRow?.querySelector('.bot-line[data-bot-state="child"] .dot.warn')),
          aligned: (() => {
            const row = document.querySelector('.sidebar .trow[data-id="state-waiting"]');
            const tw = row?.querySelector(".tw")?.getBoundingClientRect();
            const icon = row?.querySelector(".ficon")?.getBoundingClientRect();
            const name = row?.querySelector(".tname")?.getBoundingClientRect();
            if (!tw || !icon || !name) return false;
            const middle = name.top + name.height / 2;
            return Math.abs(tw.top + tw.height / 2 - middle) < 1.5 && Math.abs(icon.top + icon.height / 2 - middle) < 1.5;
          })(),
          footRows: new Set([...document.querySelectorAll(".side-foot .nav-item")].map((el) => Math.round(el.getBoundingClientRect().top))).size,
        };
      });
      ok(["working", "waiting", "error", "idle"].every((state) => shown.states.includes(state)), `${variant.name}: all four states are visible (${shown.states})`);
      ok(shown.collapsed && shown.childHidden, `${variant.name}: parent is collapsed and says its child waits`);
      ok(shown.parentShape, `${variant.name}: the parent waiting line keeps its triangle shape`);
      ok(shown.aligned, `${variant.name}: the chevron and folder icon centre on the folder name`);
      ok(!variant.mobile || shown.footRows <= 2, `${variant.name}: the phone bottom bar stays on two rows (${shown.footRows})`);
      ok(!shown.overflow, `${variant.name}: no horizontal overflow`);
      const language = variant.lang === "fr"
        ? [shown.working.includes("En cours depuis"), shown.waiting.includes("En attente"), shown.error.includes("Arrêté sur une erreur"), shown.idle.includes("Dernière activité")]
        : [shown.working.includes("Working for"), shown.waiting.includes("Waiting for"), shown.error.includes("Stopped on an error"), shown.idle.includes("Last activity")];
      ok(language.every(Boolean), `${variant.name}: states are written in the interface language (${shown.working} | ${shown.waiting} | ${shown.error} | ${shown.idle})`);
      if (!variant.mobile) ok(shown.header.includes(variant.lang === "fr" ? "Dernière activité" : "Last activity"), `${variant.name}: the folder header shows the bot state (${shown.header})`);
      ok(page.errors.length === 0, `${variant.name}: no page error ${page.errors.slice(0, 2).join(" | ")}`);
      await shoot(page, variant.name);
      await trigger.page.locator('button[aria-label="Stop the reply"], button[aria-label="Arrêter la réponse"]').click().catch(() => {});
      await trigger.context.close();
      await context.close();
    });
  }

  // ---- extra screenshots: phone header, tree page variants and outline view --------------------
  await section("shots phone header", async () => {
    for (const variant of [
      { name: "390-light-phone-header", largeText: 0 },
      { name: "390-large-phone-header", largeText: 24 },
    ]) {
      const { context, page } = await openPage({
        width: 390, height: 844, scheme: "light", lang: "en", mobile: true, largeText: variant.largeText,
        route: "#/f/state-waiting/memory",
      });
      await page.locator(".phone-state").waitFor({ state: "visible", timeout: 8000 });
      await page.waitForFunction(() => document.querySelector(".phone-state")?.textContent.includes("Waiting for another bot"), null, { timeout: 4000 });
      const phone = await page.evaluate(() => ({
        text: document.querySelector(".phone-state")?.textContent ?? "",
        overflow: document.documentElement.scrollWidth > innerWidth + 1,
      }));
      ok(phone.text.includes("Water the garden"), `${variant.name}: phone header names the waiting bot and ticket (${phone.text})`);
      ok(!phone.overflow, `${variant.name}: phone header has no horizontal overflow`);
      ok(page.errors.length === 0, `${variant.name}: no page error ${page.errors.slice(0, 2).join(" | ")}`);
      await shoot(page, variant.name);
      await context.close();
    }
  });

  await section("shots tree page variants", async () => {
    for (const variant of [
      { name: "1440-dark-tree-page", width: 1440, height: 1050, scheme: "dark", lang: "en", mobile: false, largeText: 0, route: "#/" },
      { name: "1440-large-tree-page", width: 1440, height: 1500, scheme: "light", lang: "en", mobile: false, largeText: 24, route: "#/" },
      { name: "390-light-tree-page", width: 390, height: 900, scheme: "light", lang: "en", mobile: true, largeText: 0, route: "#/tree" },
      { name: "390-large-tree-page", width: 390, height: 1600, scheme: "light", lang: "en", mobile: true, largeText: 24, route: "#/tree" },
    ]) {
      const { context, page } = await openPage(variant);
      const selector = variant.mobile ? '.prow[data-id="active-parent"]' : '.tnode[data-id="active-parent"]';
      await page.locator(selector).waitFor({ timeout: 8000 });
      await page.waitForFunction((sel) => document.querySelector(sel)?.textContent.includes("Subfolder waiting"), selector, { timeout: 4000 });
      const trigger = await openPage({ width: 900, height: 700, route: "#/f/state-working/chat" });
      await trigger.page.locator("#chat-input").waitFor();
      await trigger.page.waitForFunction(() => /^(Ready|No engine linked)/.test(document.querySelector(".chat-state")?.textContent.trim() ?? ""), null, { timeout: 8000 });
      await say(trigger.page, "slow");
      await page.waitForFunction(() => {
        const status = document.querySelector('.prow[data-id="state-working"] .status, .tnode[data-id="state-working"] .status');
        return status?.textContent.includes("Working for") && status?.textContent.includes("slow");
      }, null, { timeout: 2000 });
      const tree = await page.evaluate(() => ({
        text: document.querySelector('.prow[data-id="active-parent"], .tnode[data-id="active-parent"]')?.textContent ?? "",
        overflow: document.documentElement.scrollWidth > innerWidth + 1,
      }));
      ok(tree.text.includes("Subfolder waiting"), `${variant.name}: the parent card names the waiting child (${tree.text})`);
      ok(!tree.overflow, `${variant.name}: tree page has no horizontal overflow`);
      ok(page.errors.length === 0, `${variant.name}: no page error ${page.errors.slice(0, 2).join(" | ")}`);
      await shoot(page, variant.name);
      await trigger.page.locator('button[aria-label="Stop the reply"], button[aria-label="Arrêter la réponse"]').click().catch(() => {});
      await trigger.context.close();
      await context.close();
    }
  });

  await section("shots outline", async () => {
    const { context, page } = await openPage({ width: 1440, height: 1050, route: "#/" });
    await page.locator('.tnode[data-id="active-parent"]').waitFor({ timeout: 8000 });
    await page.locator('.segmented [data-value="plan"]').click();
    await page.locator('.prow[data-id="active-parent"]').waitFor({ state: "visible", timeout: 4000 });
    await page.waitForFunction(() => document.querySelector('.prow[data-id="active-parent"]')?.textContent.includes("Subfolder waiting"), null, { timeout: 4000 });
    const trigger = await openPage({ width: 900, height: 700, route: "#/f/state-working/chat" });
    await trigger.page.locator("#chat-input").waitFor();
    await trigger.page.waitForFunction(() => /^(Ready|No engine linked)/.test(document.querySelector(".chat-state")?.textContent.trim() ?? ""), null, { timeout: 8000 });
    await say(trigger.page, "slow");
    await page.waitForFunction(() => document.querySelector('.prow[data-id="state-working"] .status')?.textContent.includes("Working for"), null, { timeout: 2000 });
    await shoot(page, "1440-light-outline");
    ok(page.errors.length === 0, `outline page error ${page.errors.slice(0, 2).join(" | ")}`);
    await trigger.page.locator('button[aria-label="Stop the reply"], button[aria-label="Arrêter la réponse"]').click().catch(() => {});
    await trigger.context.close();
    await context.close();
  });

  // ---- server restart: no bot stays shown as working -------------------------------------------
  await section("restart", async () => {
    const before = await openPage({ route: "#/f/state-working/chat" });
    await before.page.locator("#chat-input").waitFor();
    await before.page.waitForFunction(() => /^(Ready|No engine linked)/.test(document.querySelector(".chat-state")?.textContent.trim() ?? ""), null, { timeout: 8000 });
    await say(before.page, "slow");
    await before.page.waitForFunction(() => document.querySelector('.sidebar .trow[data-id="state-working"] .state-block')?.dataset.botState === "working", null, { timeout: 2000 });
    server.kill();
    await new Promise((resolveExit) => server.once("exit", resolveExit));
    server = startServer();
    await waitServer();
    await before.page.reload();
    await before.page.locator('.sidebar .trow[data-id="state-working"]').waitFor();
    await before.page.waitForFunction(() => document.querySelector('.sidebar .trow[data-id="state-working"] .state-block')?.dataset.botState !== "working", null, { timeout: 4000 });
    const after = await before.page.evaluate(() => ({
      working: document.querySelectorAll('.sidebar .state-block[data-bot-state="working"]').length,
      state: document.querySelector('.sidebar .trow[data-id="state-working"] .state-block')?.dataset.botState,
      text: document.querySelector('.sidebar .trow[data-id="state-working"] .state-block')?.textContent ?? "",
      header: document.querySelector(".chat-pane > .hb .folder-state")?.textContent ?? "",
    }));
    ok(after.working === 0, `after restart no bot is shown working (${after.working})`);
    ok(after.state === "error" && after.text.includes("Stopped on an error"), `the interrupted turn is shown stopped on an error (${after.text})`);
    ok(after.header.includes("Stopped on an error"), `after restart the header is not left working (${after.header})`);
    ok(before.page.errors.length === 0, `restart page error ${before.page.errors.slice(0, 2).join(" | ")}`);
    await before.context.close();
  });
} finally {
  await browser?.close();
  server?.kill();
}

if (failures.length) {
  console.error(`${failures.length} failure(s) out of ${checks} checks:`);
  for (const failure of failures) console.error(`- ${failure}`);
  process.exit(1);
}
console.log(`bot-state: ${checks} checks passed`);
