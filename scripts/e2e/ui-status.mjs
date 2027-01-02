// SPDX-License-Identifier: AGPL-3.0-only
// End-to-end check of the live status panel (Scribe 2 interface) on a throwaway instance (local
// single-user mode) with invented folders, tickets, a goal, limits, spend, a live run and a pending
// approval. Checks that it opens by default on a folder with sub-folders, that every section draws
// only real data, the Approve and Discard actions, the phone layout and the accessibility scan.
//
//   node ui-status.mjs ../../target/debug/scribe
//   SHOTS=/some/dir   keeps screenshots (light and dark, desktop and phone)
//   AXE_PATH=/path/to/axe.min.js  uses a local axe-core; otherwise the pinned cdnjs URL is fetched
//   SCRIBE_UI_DIR=<ui dir>  (debug build) reads the interface from disk
import { skipOnboarding } from "./skip-onboarding.mjs";
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import { randomBytes } from "node:crypto";
import { DatabaseSync } from "node:sqlite";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/scribe");
const port = Number(process.env.E2E_PORT || 18851);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const SECRET = randomBytes(18).toString("hex");
const dir = mkdtempSync(join(tmpdir(), "scribe-ui-status-"));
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
const api = async (path, method = "GET", body) => {
  const response = await fetch(`${url}/api/bots/v1/${path}`, { method, headers: { authorization: `Bearer ${SECRET}`, ...(body ? { "content-type": "application/json" } : {}) }, body: body ? JSON.stringify(body) : undefined });
  return { status: response.status, body: await response.json().catch(() => null) };
};

const failures = [];
let checks = 0;
const ok = (condition, message) => {
  checks += 1;
  if (!condition) failures.push(message);
};

// ---- invented data -----------------------------------------------------------------------------
const FOLDERS = [
  ["assistants", "Assistants"],
  ["studio", "Studio"], ["studio-design", "Design", "studio"], ["studio-build", "Construction", "studio"], ["studio-qa", "Qualité", "studio"],
  ["empty", "Atelier vide"], ["empty-kid", "Sous-dossier", "empty"], ["idle", "Atelier au repos"], ["idle-kid", "Sous-dossier calme", "idle"],
  ["solo", "Dossier seul"],
  ["jardin", "Jardin"], ["jardin-design", "Conception", "jardin"], ["jardin-build", "Fabrication", "jardin"],
];
for (const [name, label, parent] of FOLDERS) await tool("space_create", { name, label, ...(parent ? { parent } : {}) });

// One state note per folder: the State tab reads the note tagged state in the folder itself.
const stateCreated = await api("spaces/studio/notes", "POST", {
  text: "# Studio state\n\n## Current work\n\n- Structure mounted\n- **Tests** still to run\n\n| Step | Status |\n|---|---|\n| Build | In progress |\n| Review | Waiting |",
  tags: ["state"],
});
if (stateCreated.status !== 201 || !stateCreated.body?.id) throw new Error(`state note: ${stateCreated.status} ${JSON.stringify(stateCreated.body)}`);
const stateId = stateCreated.body.id;
const childState = await api("spaces/studio-design/notes", "POST", { text: "# Design state\n\nOnly in Design.", tags: ["state"] });
if (childState.status !== 201) throw new Error(`child state note: ${childState.status}`);

const made = [];
async function ticket(space, title, { parent, state, question, priority } = {}) {
  const created = await api(`spaces/${space.split("-")[0]}/tickets`, "POST", { title, space, ...(parent ? { parent } : {}), ...(priority ? { priority } : {}) });
  if (created.status !== 201) throw new Error(`ticket ${title}: ${created.status} ${JSON.stringify(created.body)}`);
  let current = created.body.ticket;
  if (state && state !== "open") {
    if (state === "in_progress" || state === "done") {
      const claimed = await api(`spaces/${space}/tickets/${current.id}/claim`, "POST", { expected_version: current.version });
      if (claimed.status === 200) current = claimed.body.ticket;
    }
    if (state === "in_progress" && current.state === "in_progress") {
      made.push(current);
      return current;
    }
    const moved = await api(`spaces/${space}/tickets/${current.id}/transition`, "POST", { state, expected_version: current.version, ...(question ? { question } : {}), ...(state === "done" ? { result: "Finished." } : {}) });
    if (moved.status !== 200) throw new Error(`move ${title} to ${state}: ${moved.status} ${JSON.stringify(moved.body)}`);
    current = moved.body.ticket;
  }
  made.push(current);
  return current;
}
const phase = async (space, title) => ticket(space, title, { priority: 1 });
const p1 = await phase("studio", "Phase 1 : cadrage");
for (const title of ["Recueillir le besoin", "Écrire le brief", "Valider le périmètre"]) await ticket("studio-design", title, { priority: 1, parent: p1.id, state: "done" });
{
  const fresh = (await api(`spaces/studio/tickets/${p1.id}`)).body.ticket;
  const closed = await api(`spaces/studio/tickets/${p1.id}/transition`, "POST", { state: "done", expected_version: fresh.version, result: "Finished." });
  if (closed.status !== 200) throw new Error(`close phase 1: ${closed.status} ${JSON.stringify(closed.body)}`);
}
const p2 = await phase("studio", "Phase 2 : fabrication");
const building = await ticket("studio-build", "Monter la structure", { priority: 1, parent: p2.id, state: "in_progress" });
await ticket("studio-build", "Poser le revêtement", { priority: 1, parent: p2.id, state: "in_progress" });
await ticket("studio-build", "Câbler l’éclairage", { priority: 1, parent: p2.id });
const p3 = await phase("studio", "Phase 3 : contrôle");
await ticket("studio-qa", "Tester chaque accès", { priority: 1, parent: p3.id });
await ticket("studio-qa", "Photographier le résultat", { priority: 1, parent: p3.id });
const p4 = await phase("studio", "Phase 4 : livraison");
await ticket("studio-qa", "Choisir le mode d’emballage", { priority: 1, parent: p4.id, state: "needs_you", question: "Quel format pour la livraison ?" });
const suggestionA = await ticket("studio-qa", "Ajouter des repères lumineux le long de l’escalier pour qu’on voie le chemin la nuit");
const suggestionB = await ticket("studio-design", "Laisser le lierre pousser sur le mur nord");
const mine = await ticket("studio-design", "Une tâche posée à la main");

// A parent folder whose roadmap gathers steps from two child projects.
const jardinDesign = await phase("jardin-design", "Croquis et matières");
await ticket("jardin-design", "Tracer les plans", { priority: 1, parent: jardinDesign.id, state: "done" });
await ticket("jardin-design", "Valider les teintes", { priority: 1, parent: jardinDesign.id });
const jardinBuild = await phase("jardin-build", "Assembler la pièce");
await ticket("jardin-build", "Découper le bois", { priority: 1, parent: jardinBuild.id, state: "done" });
await ticket("jardin-build", "Coller et sécher", { priority: 1, parent: jardinBuild.id, state: "done" });
{
  const fresh = (await api(`spaces/jardin-build/tickets/${jardinBuild.id}`)).body.ticket;
  const closed = await api(`spaces/jardin-build/tickets/${jardinBuild.id}/transition`, "POST", { state: "done", expected_version: fresh.version, result: "Finished." });
  if (closed.status !== 200) throw new Error(`close jardin phase: ${closed.status} ${JSON.stringify(closed.body)}`);
}

// What the API cannot write: who created a ticket (a plan bot), the spend, a live run. The database is
// opened by a second connection (the memory of the account); the engine reads it on the next request.
const db = new DatabaseSync(join(dir, "accounts", "essai", "arcula.db"));
const now = Math.floor(Date.now() / 1000);
for (const t of [suggestionA, suggestionB]) {
  const changed = db.prepare("UPDATE ticket_meta SET created_by = 'bot:studio' WHERE card_id = ?").run(t.id);
  if (process.env.E2E_DEBUG) console.error("update", t.id, JSON.stringify(changed), JSON.stringify(db.prepare("SELECT card_id, created_by FROM ticket_meta WHERE card_id = ?").all(t.id)));
}
db.prepare("UPDATE ticket_meta SET created_by = 'person:essai' WHERE card_id = ?").run(mine.id);
const ledger = db.prepare("INSERT INTO autonomy_ledger (account, space, harness, credential, at, input_tokens, output_tokens, cost_micro) VALUES ('essai', ?, 'claude', '', ?, ?, ?, ?)");
ledger.run("studio-build", now - 600, 310000, 52000, 2400000);
ledger.run("studio-design", now - 7200, 120000, 21000, 900000);
db.prepare("INSERT INTO autonomy_runs (account, space, card_id, harness, state, holder, started_at, last_event_at) VALUES ('essai', 'studio-build', ?, 'claude', 'running', 'e2e', ?, ?)").run(building.id, now - 437, now - 3);
db.close();

for (const [period, tokens, cost] of [["day", 2000000, 20], ["week", 9000000, 90]]) {
  const set = await api("autonomy/limits", "PUT", { scope: "global", key: "", period, max_tokens: tokens, max_cost: cost, soft_percent: 80 });
  ok(set.status === 200, `limit ${period}: ${set.status}`);
}
const goal = await api("autonomy/goals", "POST", { text: "Une maquette complète, livrée et prête à présenter.", folders: ["studio"] });
ok(goal.status === 201 || goal.status === 200, `goal created: ${goal.status} ${JSON.stringify(goal.body).slice(0, 120)}`);

if (process.env.E2E_DEBUG) {
  const t = (await api("spaces/studio/tickets?include_done=1")).body.tickets;
  console.error(JSON.stringify(t.filter((x) => /repères|lierre/.test(x.title)).map((x) => [x.title.slice(0, 12), x.author, x.state, x.claimed_by, x.parent])), JSON.stringify((await api("autonomy/modes")).body));
}
const SIZES = [[1440, 900], [1280, 800], [390, 844], [360, 800]];
async function measure(page) {
  return page.evaluate(() => {
    const vw = innerWidth;
    const overflowing = [...document.querySelectorAll("body *")].filter((el) => {
      const box = el.getBoundingClientRect();
      if (!box.width || box.right <= vw + 1) return false;
      if (el.closest(".tooltip,.toasts,.scrim,.popover,.tabs")) return false;
      return getComputedStyle(el).position !== "fixed" && getComputedStyle(el).visibility !== "hidden";
    }).map((el) => `${el.tagName.toLowerCase()}.${String(el.className).slice(0, 24)}`);
    return { scrollOverflow: document.documentElement.scrollWidth > vw, overflowing: overflowing.slice(0, 3) };
  });
}
const labelLayout = (road) => road.evaluate((sec) => [...sec.querySelectorAll(".live-phase")].map((phase) => {
  const label = phase.querySelector(".live-phase-project");
  const title = phase.querySelector(".live-phase-title");
  if (!label || !title) return null;
  const range = document.createRange();
  range.selectNodeContents(label);
  const l = range.getBoundingClientRect();
  const t = title.getBoundingClientRect();
  const box = label.getBoundingClientRect();
  return { title: title.textContent, left: l.left - t.left, gap: l.top - t.bottom, width: box.width, height: box.height };
}).filter(Boolean));
const shot = async (page, name) => shots && page.screenshot({ path: join(shots, `${name}.png`) });
async function open(browser, width, height, scheme, hash, extra = {}) {
  const context = await browser.newContext({ viewport: { width, height }, colorScheme: scheme, locale: "fr-FR", reducedMotion: "reduce", ...extra });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => message.type() === "error" && !/Failed to load resource/.test(message.text()) && errors.push(message.text()));
  await page.goto(`${url}/#token=${SECRET}`);
  await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
  await page.goto(`${url}/${hash}`);
  return { context, page, errors };
}

let browser;
try {
  if (shots) mkdirSync(shots, { recursive: true });
  browser = await chromium.launch({ headless: true });
  skipOnboarding(browser);

  // ---- an approval waits in a sub-folder: the demo bot asks for one --------------------------------
  {
    const { context, page } = await open(browser, 1440, 900, "light", "#/f/studio-qa/memory");
    await page.locator("#chat-input").waitFor();
    await page.waitForFunction(() => /^(Prêt|Aucun moteur relié · Corriger)$/.test(document.querySelector(".chat-state")?.textContent.trim() ?? ""), null, { timeout: 8000 }).catch(() => {});
    await page.locator("#chat-input").fill("approval");
    await page.locator("#chat-input").press("Enter");
    await page.locator(".widget.w-approval").first().waitFor({ timeout: 10000 });
    await context.close();
  }

  // ---- the panel opens by default on a folder with sub-folders --------------------------------------
  {
    const { context, page, errors } = await open(browser, 1440, 900, "light", "#/f/studio");
    await page.locator(".live .live-sec").first().waitFor();
    ok((await page.locator(".itabs [role=tab][aria-selected=true]").getAttribute("data-tab")) === "status", "a folder with sub-folders opens on the live status");
    const text = await page.locator(".live").innerText();
    const firstSection = page.locator(".live > .live-sec").first();
    ok(await firstSection.evaluate((el) => el.classList.contains("live-state")), "the state page is shown first");
    ok((await page.locator(".live-state h2").innerText()).trim() === "Studio state", "the state page shows the note title");
    ok((await page.locator(".live-state h3").innerText()).trim() === "Current work", "the state page renders a Markdown heading");
    ok(await page.locator(".live-state ul li").count() === 2, "the state page renders a Markdown list");
    ok((await page.locator(".live-state ul strong").first().innerText()).trim() === "Tests", "the state page renders simple emphasis");
    ok(await page.locator(".live-state table thead th").count() === 2 && await page.locator(".live-state table tbody tr").count() === 2, "the state page renders a Markdown table");
    const stateText = await page.locator(".live-state").innerText();
    ok(/Mis à jour le/.test(stateText) && await page.locator(".live-state time").count() === 1, "the state page shows its update date");
    ok(/Structure mounted/.test(stateText) && !/Only in Design|Design state/.test(stateText), "only the state note of this folder is shown");
    const order = await page.locator(".live > section").evaluateAll((els) => els.map((el) => el.className));
    const stateAt = order.findIndex((name) => /live-state/.test(name));
    const computedAt = order.findIndex((name) => /live-sec/.test(name) && !/live-state/.test(name));
    ok(stateAt >= 0 && computedAt > stateAt, `computed sections stay below the state page (${order.join(" | ")})`);
    ok(/Budgets/.test(text), "budgets section");
    ok(/Aujourd’hui/.test(text) && /Semaine/.test(text), "day and week budgets");
    ok(/jetons/.test(text), "the budget is counted in tokens against the token limit");
    ok(await page.locator('.live-bar[role=meter]').count() >= 2, "budget bars are meters");
    ok(/attend votre accord/.test(text), "approval banner");
    // Its summary is cut short, so the banner offers no answer, only the way to the whole request.
    ok(await page.locator(".live-approval").getByRole("button").count() === 0 && await page.getByRole("button", { name: "Approuver" }).count() === 0, "no approval from a cut summary");
    ok(/Bots au travail/.test(text), "bots at work section");
    ok(/2 en cours · 4 terminées · \d+ ouvertes?/.test(text), `the counts come from the tickets: ${(text.match(/\d+ en cours[^\n]*/) || [""])[0]}`);
    ok(await page.locator(".live-segs > i").count() > 0 && await page.locator(".live-segs > i.done").count() === 4, "segments of the progress bar");
    ok(/Monter la structure/.test(text) && /7:\d\d/.test(text), "a bot row shows what it does and the time since the run started");
    ok(await page.locator(".live-row .live-doing", { hasText: "Poser le revêtement" }).count() === 1, "a ticket at work without a run has a row");
    ok(!/restantes/.test(text), "no time left is shown when the server gives no time budget");
    ok(/Propositions des bots/.test(text) && /repères lumineux/.test(text) && /lierre/.test(text), "suggestions of the plan bot");
    ok(!/Une tâche posée à la main/.test(await page.locator(".live-sugs").innerText()), "a ticket made by a person is not a suggestion");
    ok(/Feuille de route/.test(text) && (await page.locator(".live-sec", { hasText: "Feuille de route" }).locator(".live-finished").count()) === 1 && !(await page.locator(".live-finished").evaluate((el) => el.open)), "roadmap section, finished phases folded");
    ok(await page.getByRole("link", { name: "Ouvrir la todo" }).count() === 1, "the compact plan links to the Todo hierarchy view");
    ok(/^Voir (la tâche terminée|les \d+ tâches terminées)$/.test((await page.locator(".live-sec", { hasText: "Feuille de route" }).locator(".live-finished summary").innerText()).trim()), "the folded phases are offered as something to open");
    ok(await page.locator(".live-phase.current").count() === 1 && /fabrication/.test(await page.locator(".live-phase.current").innerText()), "the current phase is the one being worked on");
    ok(await page.locator(".live-phase .live-tag.wait").count() === 1, "the phase that waits for the owner is tagged");
    ok(/Une maquette complète/.test(text), "the final goal is shown");
    ok(!/h left|restantes/.test(await page.locator(".live-sec", { hasText: "Feuille de route" }).locator(".live-phases").last().innerText()), "no estimate of the time left on the roadmap");
    await shot(page, "1440-light-status");
    ok(errors.length === 0, `errors: ${errors.slice(0, 2).join(" | ")}`);
    const m = await measure(page);
    ok(!m.scrollOverflow && !m.overflowing.length, `no horizontal overflow ${JSON.stringify(m.overflowing)}`);

    // Discard a suggestion: the ticket is closed with the marker, the counts do not move.
    await page.getByRole("button", { name: /Écarter la proposition : Laisser le lierre/ }).click();
    await page.locator(".live-sug", { hasText: "lierre" }).waitFor({ state: "detached" });
    const after = await api(`spaces/studio/tickets?include_done=1`);
    const discarded = after.body.tickets.find((t) => t.id === suggestionB.id);
    ok(discarded?.state === "done" && /Discarded/.test(discarded.result), "a discarded suggestion is closed on the server with the marker");
    const again = await page.locator(".live").innerText();
    ok(/2 en cours · 4 terminées/.test(again), "a discarded suggestion is not counted as work done");

    // The banner leads to the whole request, which is answered there.
    await page.locator(".live-approval").getByRole("link", { name: "Examiner" }).click();
    await page.locator(".ap-card").getByRole("button", { name: "Approuver", exact: true }).click();
    await page.locator(".ap-card").getByText("Approuvé").first().waitFor({ timeout: 10000 });
    ok((await api("approvals")).body.approvals.length === 0, "the approval was answered on the server");
    await page.goto(`${url}/#/f/studio`);
    await page.locator(".live .live-sec").first().waitFor();
    ok(await page.locator(".live-approval").count() === 0, "the banner leaves with the request");
    ok(await page.locator(".live-sec").count() >= 4, "the sections stay after the answer");
    // the same word means the same number on State and on the Todo board
    const summary = await page.locator(".live-summary").innerText();
    await page.goto(`${url}/#/f/studio/todo`);
    await page.locator(".todo-col[data-col=open]").waitFor();
    const column = async (col) => Number(await page.locator(`.todo-col[data-col=${col}] > header .badge`).innerText());
    const said = (word) => Number((summary.match(new RegExp(`(\\d+) ${word}`)) || [0, 0])[1]);
    for (const [col, word] of [["open", "ouverte"], ["in_progress", "en cours"], ["waiting", "en attente"], ["needs_review", "à relire"]]) {
      const [a, b] = [said(word), await column(col)];
      ok(a === b, `State and Todo agree on ${word}: ${a} and ${b}`);
    }
    await context.close();
  }

  // ---- the state page changes when its note is superseded ------------------------------------------
  {
    const { context, page, errors } = await open(browser, 1440, 900, "light", "#/f/studio");
    await page.locator(".live-state").waitFor();
    const updated = await api(`spaces/studio/notes/${stateId}`, "POST", {
      text: "# Studio state\n\n## Updated page\n\n- Fresh item\n\n| Metric | Value |\n|---|---|\n| Done | 4 |",
      reason: "e2e state update",
    });
    ok(updated.status === 200, `state note superseded: ${updated.status} ${JSON.stringify(updated.body).slice(0, 120)}`);
    // The State tab polls: the replaced page shows without a reload.
    await page.locator(".live-state", { hasText: "Fresh item" }).waitFor({ timeout: 12000 });
    const stateText = await page.locator(".live-state").innerText();
    ok(/Updated page/.test(stateText) && /Fresh item/.test(stateText) && !/Structure mounted/.test(stateText), "the State tab shows the replaced state note");
    ok(await page.locator(".live-state table tbody tr").count() === 1 && /Done/.test(await page.locator(".live-state table").innerText()), "the updated table is drawn");
    ok(errors.length === 0, `state update errors: ${errors.slice(0, 2).join(" | ")}`);
    await context.close();
  }

  // ---- tab behaviour --------------------------------------------------------------------------------
  {
    const { context, page } = await open(browser, 1440, 900, "light", "#/f/studio");
    await page.locator(".live .live-sec").first().waitFor();
    await page.locator('.itabs [data-tab="laws"]').click();
    await page.locator('.itabs [role=tab][aria-selected=true][data-tab="laws"]').waitFor();
    await page.waitForFunction(() => localStorage.getItem("scribe.ui.tab.studio") === "laws");
    await page.goto(`${url}/#/f/studio-design`);
    await page.locator(".crumbs .c.last", { hasText: "Design" }).waitFor();
    ok((await page.locator(".itabs [role=tab][aria-selected=true]").getAttribute("data-tab")) === "laws", `a leaf keeps the tab used last (${await page.locator(".itabs [role=tab][aria-selected=true]").getAttribute("data-tab")})`);
    await page.goto(`${url}/#/f/studio`);
    await page.locator(".crumbs .c.last", { hasText: "Studio" }).waitFor();
    ok((await page.locator(".itabs [role=tab][aria-selected=true]").getAttribute("data-tab")) === "laws", `the tab chosen on a folder is kept for that folder (${await page.locator(".itabs [role=tab][aria-selected=true]").getAttribute("data-tab")})`);
    await page.locator('.itabs [data-tab="status"]').click();
    await page.locator(".live").waitFor();
    await page.goto(`${url}/#/f/studio/status`);
    ok(await page.locator(".live").count() === 1, "the status tab has a deep link");
    await context.close();
  }

  // ---- the Plan tab: nested steps, add a step, add a sub-task, persistence, and the bots read it --------------
  {
    const { context, page, errors } = await open(browser, 1440, 900, "light", "#/f/studio/plan");
    await page.locator(".plan .plan-item").first().waitFor();
    const text = await page.locator(".plan").innerText();
    ok(/Phase 2 : fabrication/.test(text) && /Monter la structure/.test(text), "steps and their sub-tasks are shown nested");
    ok(await page.locator(".plan-item .plan-list.nested").count() >= 3, "sub-tasks are nested lists under their step");
    ok(await page.locator(".plan-item.done").count() >= 3, "done items stay in the plan");
    ok(await page.locator('.plan-check[aria-checked="true"]').count() >= 3, "a done item is a checked checkbox");
    ok(/Une tâche posée à la main/.test(text) && /repères lumineux/.test(text), "every task of the single todo is listed, whatever its priority");
    // add a step
    await page.getByRole("textbox", { name: "Nouvelle tâche" }).fill("Phase 5 : bilan");
    await page.getByRole("button", { name: "Ajouter une tâche" }).click();
    await page.locator(".plan-item", { hasText: "Phase 5 : bilan" }).waitFor();
    // add a sub-task to it, then one under that sub-task (three levels)
    await page.getByRole("button", { name: "Ajouter une sous-tâche à : Phase 5 : bilan" }).click();
    await page.getByRole("textbox", { name: "Nouvelle sous-tâche de : Phase 5 : bilan" }).fill("Rédiger le compte rendu");
    await page.keyboard.press("Enter");
    await page.locator(".plan-item .plan-item", { hasText: "Rédiger le compte rendu" }).waitFor();
    await page.getByRole("button", { name: "Ajouter une sous-tâche à : Rédiger le compte rendu" }).click();
    await page.getByRole("textbox", { name: "Nouvelle sous-tâche de : Rédiger le compte rendu" }).fill("Relire");
    await page.keyboard.press("Enter");
    await page.locator(".plan-item .plan-item .plan-item", { hasText: "Relire" }).waitFor();
    // check, then uncheck, a leaf
    const relire = page.locator(".plan-item .plan-item .plan-item", { hasText: "Relire" });
    await relire.getByRole("checkbox").click();
    await page.locator('.plan-item .plan-item .plan-item.done', { hasText: "Relire" }).waitFor();
    await relire.getByRole("checkbox").click();
    await page.locator('.plan-item .plan-item .plan-item:not(.done)', { hasText: "Relire" }).waitFor();
    // a step with open sub-tasks cannot be checked
    await page.locator(".plan-item", { hasText: "Phase 5 : bilan" }).first().getByRole("checkbox").first().click();
    await page.locator(".plan-note").first().waitFor();
    ok(/sous-tâches/.test(await page.locator(".plan-note").first().innerText()), "closing a step with open sub-tasks says why");
    // persistence: the server holds it, a reload shows it, and nothing else created it
    await page.reload();
    await page.locator(".plan-item .plan-item .plan-item", { hasText: "Relire" }).waitFor();
    ok(await page.locator(".plan-item .plan-item .plan-item", { hasText: "Relire" }).count() === 1, "the nested plan survives a reload");
    const stored = (await api("spaces/studio/tickets?include_done=1")).body.tickets;
    const step = stored.find((t) => t.title === "Phase 5 : bilan");
    const sub = stored.find((t) => t.title === "Rédiger le compte rendu");
    ok(step && step.priority > 0 && sub && sub.parent === step.id && sub.priority > 0, "a hierarchy item is a ticket on the shared todo, a sub-task has its parent link");
    // the plan bot reads it in its instructions (the shared todo of the domain)
    const laws = (await api("spaces/studio/laws")).body;
    ok(/Phase 5 : bilan/.test(laws.text || "") && /Rédiger le compte rendu/.test(laws.text || ""), "the instructions of the bot contain the plan items");
    await shot(page, "1440-light-plan");
    ok(errors.length === 0, `plan errors: ${errors.slice(0, 2).join(" | ")}`);
    // the compact view of the status panel reads the same object
    await page.goto(`${url}/#/f/studio/status`);
    await page.locator(".live .live-sec", { hasText: "Feuille de route" }).waitFor();
    ok(/Phase 5 : bilan/.test(await page.locator(".live-sec", { hasText: "Feuille de route" }).innerText()), "the status panel shows the new step");
    await context.close();
  }

  // ---- roadmap of a parent folder: project labels, links, progress per project ---------------------------
  {
    const { context, page, errors } = await open(browser, 1440, 900, "light", "#/f/jardin/status");
    await page.locator(".live .live-sec").first().waitFor();
    const road = page.locator(".live-sec", { hasText: "Feuille de route" });
    await road.waitFor();
    const stepA = road.locator(".live-phase", { hasText: "Croquis et matières" });
    const stepB = road.locator(".live-phase", { hasText: "Assembler la pièce" });
    ok((await stepA.locator(".live-phase-project").innerText()).trim() === "Conception", "a roadmap step shows its project label");
    ok((await stepA.locator(".live-phase-project").getAttribute("href")) === "#/f/jardin-design", "the project label links to the project folder");
    await road.locator(".live-finished summary").click();
    ok(await stepB.locator(".live-phase-project").isVisible(), "a finished step shows its project label when unfolded");
    ok((await stepB.locator(".live-phase-project").innerText()).trim() === "Fabrication", "a step of another project shows its own label");
    ok((await stepB.locator(".live-phase-project").getAttribute("href")) === "#/f/jardin-build", "a finished step links to its project folder");
    const taskStyle = await page.evaluate(() => {
      const task = document.querySelector(".live-work .live-step-bot");
      if (!task) return null;
      const title = task.closest(".live-line-row")?.querySelector(".live-step-title");
      if (!title) return null;
      const range = document.createRange();
      range.selectNodeContents(task);
      const t = range.getBoundingClientRect();
      const cs = getComputedStyle(task);
      return { color: cs.color, fontSize: cs.fontSize, fontWeight: cs.fontWeight, fontFamily: cs.fontFamily, textDecorationLine: cs.textDecorationLine, top: t.top };
    });
    const labelStyle = await stepA.locator(".live-phase-project").evaluate((label) => {
      const cs = getComputedStyle(label);
      const box = label.getBoundingClientRect();
      return { color: cs.color, fontSize: cs.fontSize, fontWeight: cs.fontWeight, fontFamily: cs.fontFamily, textDecorationLine: cs.textDecorationLine, width: box.width, height: box.height };
    });
    ok(taskStyle && ["color", "fontSize", "fontWeight", "fontFamily", "textDecorationLine"].every((key) => labelStyle[key] === taskStyle[key]), `step label matches the task list label style: ${JSON.stringify({ labelStyle, taskStyle })}`);
    const layout = await labelLayout(road);
    ok(layout.length === 2 && layout.every((item) => Math.abs(item.left) < 1.5 && item.gap >= -1 && item.gap <= 3), `project labels sit under their step titles, left aligned: ${JSON.stringify(layout)}`);
    ok(layout.length === 2 && layout.every((item) => item.height >= 33.5 && item.width >= 33.5), `project labels keep a usable desktop target: ${JSON.stringify(layout)}`);
    await stepA.locator(".live-phase-project").click();
    await page.locator(".crumbs .c.last", { hasText: "Conception" }).waitFor();
    ok(page.url().endsWith("#/f/jardin-design"), "the project label opens the project folder");
    await page.goto(`${url}/#/f/jardin/status`);
    await page.locator(".live-road-project").first().waitFor();
    const projectRows = await road.locator(".live-road-project").allInnerTexts();
    ok(projectRows.length === 2 && projectRows.some((text) => /Conception/.test(text) && /50 % réalisé/.test(text)) && projectRows.some((text) => /Fabrication/.test(text) && /100 % réalisé/.test(text)), `progress per project: ${projectRows.join(" | ")}`);
    ok(/1 sur 2 tâches/.test(await road.innerText()) && /75 % réalisé/.test(await road.innerText()), "overall progress stays shown");
    ok(/Conception|Fabrication/.test(await page.locator(".live-work").innerText()), "the task list labels its tasks with the project");
    await road.locator(".live-finished summary").click();
    await road.evaluate((el) => el.scrollIntoView({ block: "start" }));
    await shot(page, "1440-light-roadmap-projects");
    ok(errors.length === 0, `roadmap project errors: ${errors.slice(0, 2).join(" | ")}`);
    const m = await measure(page);
    ok(!m.scrollOverflow && !m.overflowing.length, `roadmap project no overflow ${JSON.stringify(m.overflowing)}`);
    await context.close();
  }
  {
    const { context, page } = await open(browser, 1440, 900, "light", "#/f/jardin-design/status");
    const road = page.locator(".live-sec", { hasText: "Feuille de route" });
    await road.waitFor();
    ok(await road.locator(".live-phase").count() >= 1, "a single project still shows its roadmap");
    ok(await road.locator(".live-phase-project").count() === 0 && await road.locator(".live-road-project").count() === 0, "no project label or per-project progress on a single project");
    await context.close();
  }

  // ---- the layout follows the role of the bot, not the number of bots at work ----------------------------
  {
    // A leaf bot with one step at work: the one-agent layout (steps, current step, next steps), never the team one.
    const { context, page } = await open(browser, 1440, 900, "light", "#/f/studio-build/status");
    await page.locator(".live .live-sec").first().waitFor();
    ok((await page.locator(".itabs [role=tab][aria-selected=true]").getAttribute("data-tab")) === "status", "a leaf can open its live status");
    ok(await page.locator(".live-work.agent").count() === 1 && await page.locator(".live-work.team").count() === 0, "a leaf bot shows the one-agent layout");
    ok(/Agent au travail/.test(await page.locator(".live-work").innerText()), "one-agent title");
    ok(await page.locator(".live-work.agent .live-row").count() === 2 && await page.locator(".live-work.agent .live-line-row.todo").count() === 1, "its two steps at work and its next step");
    ok(await page.locator(".live-work .live-bot").count() === 0, "no per-bot rows for one agent");
    await shot(page, "1440-light-status-agent");
    await context.close();
  }
  {
    // A manager (plan mode) always gets the team layout, even with no bot at work; an exec bot with sub-folders does not.
    const planned = await api("autonomy/modes/solo", "PUT", { mode: "plan" });
    ok(planned.status === 200, `mode plan on a leaf: ${planned.status}`);
    await ticket("solo", "Une seule étape en cours", { state: "in_progress" });
    const { context, page } = await open(browser, 1440, 900, "light", "#/f/solo/status");
    await page.locator(".live .live-sec").first().waitFor();
    ok(await page.locator(".live-work.team").count() === 1, "a plan bot shows the team layout even with one bot at work");
    await context.close();
    const exec = await api("autonomy/modes/studio-qa", "PUT", { mode: "exec" });
    ok(exec.status === 200, `mode exec: ${exec.status}`);
    const second = await open(browser, 1440, 900, "light", "#/f/studio-qa/status");
    await second.page.locator(".live .live-sec").first().waitFor();
    ok(await second.page.locator(".live-work.agent").count() === 1, "an exec bot shows the one-agent layout");
    await api("autonomy/modes/studio-qa", "PUT", { mode: null });
    await second.context.close();
    // A manager with nothing at work still shows the team layout once it has tickets.
    const idle = await ticket("idle-kid", "Une étape à venir");
    ok(!!idle, "ticket in the idle manager");
    const third = await open(browser, 1440, 900, "light", "#/f/idle/status");
    await third.page.locator(".live .live-sec").first().waitFor();
    ok(await third.page.locator(".live-work.team").count() === 1, "a manager with no bot at work shows the team layout");
    await third.context.close();
  }

  // ---- an empty folder hides every section that has no data -------------------------------------------
  {
    const { context, page } = await open(browser, 1440, 900, "light", "#/f/empty");
    await page.locator(".itabs [role=tab][aria-selected=true]").waitFor();
    await page.waitForTimeout(500);
    const text = await page.locator(".inspector").innerText();
    ok(!/Bots au travail|Propositions des bots|attend votre accord/.test(text), "no section without data");
    ok(/Aucune tâche dans la todo/.test(text), "a manager always shows its todo section, empty here");
    await shot(page, "1440-light-status-empty");
    await context.close();
  }

  // ---- roadmap on a phone: labels, links, no overflow, big touch targets --------------------------------
  for (const [width, height] of SIZES.filter(([w]) => w < 500)) {
    const { context, page, errors } = await open(browser, width, height, "light", "#/f/jardin/status", { hasTouch: true, isMobile: true });
    await page.locator(".live .live-sec").first().waitFor();
    const road = page.locator(".live-sec", { hasText: "Feuille de route" });
    await road.waitFor();
    ok(await road.locator(".live-phase-project").count() >= 2, `${width}: project labels show on the phone`);
    ok((await road.locator(".live-phase", { hasText: "Croquis et matières" }).locator(".live-phase-project").innerText()).trim() === "Conception", `${width}: the right project label is on each step`);
    ok(await road.locator(".live-road-project").count() === 2, `${width}: progress per project on the phone`);
    await road.locator(".live-finished summary").click();
    const layout = await labelLayout(road);
    ok(layout.length === 2 && layout.every((item) => Math.abs(item.left) < 1.5 && item.gap >= -1 && item.gap <= 3), `${width}: project labels sit under their step titles, left aligned: ${JSON.stringify(layout)}`);
    const m = await measure(page);
    ok(!m.scrollOverflow && !m.overflowing.length, `${width}: roadmap no horizontal overflow ${JSON.stringify(m.overflowing)}`);
    const small = await page.evaluate(() => [...document.querySelectorAll(".live .btn, .live a, .live summary")].filter((el) => {
      const box = el.getBoundingClientRect();
      return box.width && el.offsetParent !== null && (box.height < 43.5 || box.width < 43.5);
    }).map((el) => `${el.className} ${Math.round(el.getBoundingClientRect().width)}x${Math.round(el.getBoundingClientRect().height)}`));
    ok(small.length === 0, `${width}: roadmap touch targets under 44 px: ${small.slice(0, 4).join(", ")}`);
    if (width === 390) {
      await road.evaluate((el) => el.scrollIntoView({ block: "start" }));
      await shot(page, "390-light-roadmap-projects");
    }
    ok(errors.length === 0, `${width}: roadmap errors ${errors.slice(0, 2).join(" | ")}`);
    await context.close();
  }

  // ---- phone: a tab in the More sheet, no overflow, big touch targets ------------------------------------
  for (const [width, height] of SIZES.filter(([w]) => w < 500)) {
    const { context, page, errors } = await open(browser, width, height, "light", "#/f/studio", { hasTouch: true, isMobile: true });
    await page.locator(".tabbar").waitFor();
    await page.locator(".tabbar button", { hasText: "Plus" }).click();
    const dialog = page.getByRole("dialog");
    await dialog.waitFor();
    await page.waitForTimeout(250);
    await shot(page, `${width}-light-more-sheet`);
    ok(await dialog.getByText("État").isVisible(), `${width}: the More sheet lists the live status`);
    await dialog.getByText("État").click();
    await page.locator(".live .live-sec").first().waitFor();
    ok(await page.locator(".inspector").isVisible() && !(await page.locator(".chat-pane").isVisible()), `${width}: the status is a page on a phone`);
    ok(await page.locator(".live-state table tbody tr").count() === 1 && /Updated page/.test(await page.locator(".live-state").innerText()), `${width}: the state page keeps its table and wording on a phone`);
    const m = await measure(page);
    ok(!m.scrollOverflow && !m.overflowing.length, `${width}: no horizontal overflow ${JSON.stringify(m.overflowing)}`);
    const small = await page.evaluate(() => [...document.querySelectorAll(".live .btn, .live a, .live summary")].filter((el) => {
      const box = el.getBoundingClientRect();
      return box.width && el.offsetParent !== null && (box.height < 43.5 || box.width < 43.5);
    }).map((el) => `${el.className} ${Math.round(el.getBoundingClientRect().width)}x${Math.round(el.getBoundingClientRect().height)}`));
    ok(small.length === 0, `${width}: touch targets under 44 px: ${small.slice(0, 4).join(", ")}`);
    if (width === 390) {
      await shot(page, "390-light-status");
      await page.evaluate(() => document.querySelector(".live").scrollTo(0, 99999));
      await shot(page, "390-light-status-end");
    }
    ok(errors.length === 0, `${width}: errors ${errors.slice(0, 2).join(" | ")}`);
    await context.close();
  }

  // ---- dark theme, narrow desktop ---------------------------------------------------------------------
  for (const [width, height, scheme] of [[1440, 900, "dark"], [1280, 800, "light"]]) {
    const { context, page } = await open(browser, width, height, scheme, "#/f/studio");
    await page.locator(".live .live-sec").first().waitFor();
    const m = await measure(page);
    ok(!m.scrollOverflow && !m.overflowing.length, `${width} ${scheme}: no horizontal overflow ${JSON.stringify(m.overflowing)}`);
    ok(await page.locator(".live-state table tbody tr").count() === 1 && /Updated page/.test(await page.locator(".live-state").innerText()), `${width} ${scheme}: the state page is drawn with its table`);
    await shot(page, `${width}-${scheme}-status`);
    await context.close();
  }

  // ---- roadmap in dark theme and in large text, desktop and phone -------------------------------------
  {
    const { context, page } = await open(browser, 1440, 900, "dark", "#/f/jardin/status");
    const road = page.locator(".live-sec", { hasText: "Feuille de route" });
    await road.waitFor();
    ok(await road.locator(".live-phase-project").count() >= 2 && await road.locator(".live-road-project").count() === 2, "dark theme keeps labels and progress per project");
    await road.locator(".live-finished summary").click();
    const layout = await labelLayout(road);
    ok(layout.length === 2 && layout.every((item) => Math.abs(item.left) < 1.5 && item.gap >= -1 && item.gap <= 3), `dark theme: project labels sit under their step titles: ${JSON.stringify(layout)}`);
    await road.evaluate((el) => el.scrollIntoView({ block: "start" }));
    await shot(page, "1440-dark-roadmap-projects");
    await context.close();
  }
  {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: "light", locale: "fr-FR", reducedMotion: "reduce" });
    const page = await context.newPage();
    const cdp = await context.newCDPSession(page);
    await cdp.send("Page.enable");
    await cdp.send("Page.setFontSizes", { fontSizes: { standard: 24, fixed: 24 } });
    await page.goto(`${url}/#token=${SECRET}`);
    await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
    await page.goto(`${url}/#/f/jardin/status`);
    const road = page.locator(".live-sec", { hasText: "Feuille de route" });
    await road.waitFor();
    ok(await road.locator(".live-phase-project").count() >= 2 && await road.locator(".live-road-project").count() === 2, "large text keeps labels and progress per project");
    const m = await measure(page);
    ok(!m.scrollOverflow && !m.overflowing.length, `large text desktop roadmap: no horizontal overflow ${JSON.stringify(m.overflowing)}`);
    await road.locator(".live-finished summary").click();
    const layout = await labelLayout(road);
    ok(layout.length === 2 && layout.every((item) => Math.abs(item.left) < 1.5 && item.gap >= -1 && item.gap <= 3), `large text desktop: project labels sit under their step titles: ${JSON.stringify(layout)}`);
    await road.evaluate((el) => el.scrollIntoView({ block: "start" }));
    await shot(page, "1440-large-roadmap-projects");
    await context.close();
  }

  // ---- large text on a phone: the state page keeps its width -----------------------------------------
  {
    const context = await browser.newContext({ viewport: { width: 390, height: 844 }, colorScheme: "light", locale: "fr-FR", reducedMotion: "reduce", hasTouch: true, isMobile: true });
    const page = await context.newPage();
    const cdp = await context.newCDPSession(page);
    await cdp.send("Page.enable");
    await cdp.send("Page.setFontSizes", { fontSizes: { standard: 24, fixed: 24 } });
    await page.goto(`${url}/#token=${SECRET}`);
    await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
    await page.goto(`${url}/#/f/studio/status`);
    await page.locator(".live-state").waitFor();
    const m = await measure(page);
    ok(!m.scrollOverflow && !m.overflowing.length, `large text state: no horizontal overflow ${JSON.stringify(m.overflowing)}`);
    ok(/Updated page/.test(await page.locator(".live-state").innerText()) && await page.locator(".live-state table tbody tr").count() === 1, "large text keeps the state page and its table");
    await shot(page, "390-large-status");
    await context.close();
  }

  // ---- roadmap in large text on a phone -----------------------------------------------------------------
  {
    const context = await browser.newContext({ viewport: { width: 390, height: 844 }, colorScheme: "light", locale: "fr-FR", reducedMotion: "reduce", hasTouch: true, isMobile: true });
    const page = await context.newPage();
    const cdp = await context.newCDPSession(page);
    await cdp.send("Page.enable");
    await cdp.send("Page.setFontSizes", { fontSizes: { standard: 24, fixed: 24 } });
    await page.goto(`${url}/#token=${SECRET}`);
    await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
    await page.goto(`${url}/#/f/jardin/status`);
    const road = page.locator(".live-sec", { hasText: "Feuille de route" });
    await road.waitFor();
    ok(await road.locator(".live-phase-project").count() >= 2 && await road.locator(".live-road-project").count() === 2, "large text phone keeps labels and progress per project");
    const m = await measure(page);
    ok(!m.scrollOverflow && !m.overflowing.length, `large text phone roadmap: no horizontal overflow ${JSON.stringify(m.overflowing)}`);
    await road.locator(".live-finished summary").click();
    const layout = await labelLayout(road);
    ok(layout.length === 2 && layout.every((item) => Math.abs(item.left) < 1.5 && item.gap >= -1 && item.gap <= 3), `large text phone: project labels sit under their step titles: ${JSON.stringify(layout)}`);
    await road.evaluate((el) => el.scrollIntoView({ block: "start" }));
    await shot(page, "390-large-roadmap-projects");
    await context.close();
  }

  // ---- accessibility with axe-core ----------------------------------------------------------------------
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
        const context = await browser.newContext({ viewport: { width, height }, colorScheme: scheme, bypassCSP: true, locale: "fr-FR" });
        const page = await context.newPage();
        await page.goto(`${url}/#token=${SECRET}`);
        await page.locator("[role=treeitem]").first().waitFor();
        await page.goto(`${url}/#/f/studio/status`);
        await page.locator(".live .live-sec").first().waitFor();
        await page.addScriptTag({ content: axeSource });
        const result = await page.evaluate(() => axe.run(document, { runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"] } }));
        const bad = result.violations.filter((v) => ["critical", "serious"].includes(v.impact));
        ok(bad.length === 0, `axe ${width}x${height} ${scheme}: ${bad.map((v) => `${v.id}(${v.nodes.length})`).join(", ")}`);
        await context.close();
      }
    }
  }
} finally {
  await browser?.close();
  server.kill();
  rmSync(dir, { recursive: true, force: true });
}

console.log(`${checks} checks, ${failures.length} failures`);
for (const failure of failures.slice(0, 60)) console.log(` - ${failure}`);
process.exit(failures.length ? 1 : 0);
