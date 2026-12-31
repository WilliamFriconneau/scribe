// SPDX-License-Identifier: AGPL-3.0-only
// End-to-end check of the new-folder wizard (#348) on a throwaway instance (local single-user mode,
// invented folders): name and parent, templates, mode, role and editable job description and
// workflow, summary before creation, cancel creates nothing, duplicate refused, desktop and phone,
// French and English, light/dark and large text. Nothing here touches a real account.
//
//   node new-folder.mjs ../../target/debug/scribe      (SHOTS=<dir> keeps screenshots)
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
const port = Number(process.env.E2E_PORT || 18847);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const SECRET = randomBytes(18).toString("hex");
const dir = mkdtempSync(join(tmpdir(), "scribe-new-folder-"));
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
async function api(method, path, body) {
  const response = await fetch(`${url}/api/bots/v1/${path}`, {
    method,
    headers: { authorization: `Bearer ${SECRET}`, ...(body === undefined ? {} : { "content-type": "application/json" }) },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await response.text();
  return { status: response.status, body: text ? JSON.parse(text) : null };
}

// Invented data: the general folder, two roles with a skill, a household branch.
const FOLDERS = [
  ["assistants", "Assistants"],
  ["roles", "Roles", "assistants"],
  ["developer", "Developer", "roles"],
  ["house", "Household"],
  ["house-garden", "Garden", "house"],
];
for (const [name, label, parent] of FOLDERS) await tool("space_create", { name, label, ...(parent ? { parent } : {}) });
const skill = await api("POST", "roles/developer/skills", { name: "Build an app", description: "Build a small app from a folder.", procedure: "1. Read the need.\n2. Build and test." });
if (skill.status !== 201) throw new Error(`role skill: ${skill.status} ${JSON.stringify(skill.body)}`);

const L = {
  fr: {
    action: "Nouveau dossier",
    title: "Nouveau dossier",
    name: "Nom",
    parent: "Dossier parent",
    next: "Suivant",
    create: "Créer le dossier",
    cancel: "Annuler",
    step: (n) => `Étape ${n} sur 5`,
    errorName: "Donnez un nom au dossier.",
    errorDuplicate: "Un dossier porte déjà ce nom. Choisissez un autre nom.",
    template: { software: "Projet logiciel", object: "Objet à fabriquer", game: "Campagne de jeu" },
    needle: { software: ["logiciel", "Compétences"], object: ["objet", "CAO"], game: ["campagne", "Compétences"] },
    mode: { plan: "Planificateur", exec: "Exécutant", hybrid: "Hybride" },
    modeText: { plan: "Ordonne la todo", exec: "Prend les tickets", hybrid: "Les deux." },
    role: "Rôle",
    roleNone: "Aucun rôle",
    roleSkills: "Compétences du rôle :",
    job: "Fiche de poste",
    workflow: "Déroulement du travail",
    root: "Racine",
    created: (name) => `Dossier « ${name} » créé.`,
  },
  en: {
    action: "New folder",
    title: "New folder",
    name: "Name",
    parent: "Parent folder",
    next: "Next",
    create: "Create folder",
    cancel: "Cancel",
    step: (n) => `Step ${n} of 5`,
    errorName: "Give the folder a name.",
    errorDuplicate: "A folder already has this name. Choose another name.",
    template: { software: "Software project", object: "Object to build", game: "Game campaign" },
    needle: { software: ["software", "Skills"], object: ["object", "CAD"], game: ["campaign", "Skills"] },
    mode: { plan: "Planner", exec: "Executor", hybrid: "Hybrid" },
    modeText: { plan: "Orders the todo", exec: "Takes the tickets", hybrid: "Both." },
    role: "Role",
    roleNone: "No role",
    roleSkills: "Role skills:",
    job: "Job description",
    workflow: "Workflow",
    root: "Root",
    created: (name) => `Folder "${name}" created.`,
  },
};

const failures = [];
let checks = 0;
const ok = (condition, message) => {
  checks += 1;
  if (!condition) failures.push(message);
};
const slugOf = (name) => name.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");
const escape = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
function findNode(nodes, id) {
  for (const node of nodes || []) {
    if (node.id === id) return node;
    const found = findNode(node.children, id);
    if (found) return found;
  }
  return null;
}
function findParent(nodes, id, parent = null) {
  for (const node of nodes || []) {
    if (node.id === id) return parent;
    const found = findParent(node.children, id, node.id);
    if (found !== undefined) return found;
  }
  return undefined;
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
  const shoot = async (page, name) => shots && page.screenshot({ path: join(shots, `${name}.png`) });

  async function newPage({ width = 1440, height = 900, scheme = "light", lang = "fr", mobile = false, largeText = 0 } = {}) {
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
    await page.goto(`${url}/#/`);
    await page.locator(".sidebar").waitFor({ state: "visible" });
    return { context, page };
  }

  async function checkLayout(page, tag, { mobile = false } = {}) {
    const layout = await page.evaluate(() => {
      const dialog = document.querySelector(".dialog");
      const box = dialog?.getBoundingClientRect();
      const footer = dialog?.querySelector("footer")?.getBoundingClientRect();
      return {
        scroll: document.documentElement.scrollWidth > innerWidth + 1,
        dialogRight: box ? box.right - innerWidth : 0,
        dialogLeft: box ? box.left : 0,
        dialogBottom: box ? innerHeight - (box.y + box.height) : null,
        footerBottom: footer ? innerHeight - footer.bottom : null,
        footerRight: footer ? footer.right - innerWidth : 0,
      };
    });
    ok(!layout.scroll, `${tag}: no horizontal page overflow`);
    ok(layout.dialogLeft >= -1 && layout.dialogRight <= 1, `${tag}: the dialog stays inside the screen (${JSON.stringify(layout)})`);
    ok(layout.footerBottom >= -1 && layout.footerRight <= 1, `${tag}: the dialog footer stays inside the screen`);
    if (mobile) ok(Math.abs(layout.dialogBottom) <= 2, `${tag}: on a phone the wizard is a bottom sheet (${layout.dialogBottom}px from the bottom)`);
  }

  async function openWizard(page, l) {
    const opener = page.locator(".sidebar").getByRole("button", { name: l.action, exact: true });
    await opener.waitFor({ state: "visible" });
    await opener.click();
    const dialog = page.locator(".dialog");
    await dialog.waitFor();
    await dialog.locator(".dbody input[type=text]").waitFor({ timeout: 8000 });
    return dialog;
  }

  async function goToSummary(page, dialog, l, opts) {
    const { name, parent, template, mode, editJob, editWorkflow, roleId = "developer", shotPrefix, mobile, largeText } = opts;
    // Step 1: empty name is refused, then the name and parent are accepted.
    ok((await dialog.locator("h2").innerText()).trim() === l.title, `${shotPrefix}: dialog title`);
    ok((await dialog.locator(".nf-progress").innerText()).trim() === l.step(1), `${shotPrefix}: step 1 announced`);
    if (shotPrefix) await shoot(page, `${shotPrefix}-step1`);
    await dialog.getByRole("button", { name: l.next, exact: true }).click();
    ok((await dialog.locator(".nf-step .err").innerText()).trim() === l.errorName, `${shotPrefix}: empty name refused with a sentence`);
    await dialog.getByLabel(l.name, { exact: true }).fill(name);
    await dialog.getByLabel(l.parent, { exact: true }).selectOption(parent || "");
    await checkLayout(page, `${shotPrefix} step1`, { mobile });
    await dialog.getByRole("button", { name: l.next, exact: true }).click();

    // Step 2: template prefill, editable later.
    ok((await dialog.locator(".nf-progress").innerText()).trim() === l.step(2), `${shotPrefix}: step 2 announced`);
    ok((await dialog.getByRole("radio").count()) === 4, `${shotPrefix}: four templates (blank included)`);
    await dialog.getByRole("radio", { name: new RegExp(escape(l.template[template])) }).check();
    if (shotPrefix) await shoot(page, `${shotPrefix}-step2`);
    await checkLayout(page, `${shotPrefix} step2`, { mobile });
    await dialog.getByRole("button", { name: l.next, exact: true }).click();

    // Step 3: mode with one line each.
    ok((await dialog.locator(".nf-progress").innerText()).trim() === l.step(3), `${shotPrefix}: step 3 announced`);
    ok((await dialog.getByRole("radio").count()) === 3, `${shotPrefix}: three modes`);
    const step3 = await dialog.locator(".nf-step").innerText();
    for (const key of ["plan", "exec", "hybrid"]) ok(step3.includes(l.mode[key]) && step3.includes(l.modeText[key]), `${shotPrefix}: mode ${key} has its name and one line`);
    const defaultMode = parent ? "hybrid" : "plan";
    ok(await dialog.getByRole("radio", { name: new RegExp(escape(l.mode[defaultMode])) }).isChecked(), `${shotPrefix}: tree position sets the default mode (${defaultMode})`);
    await dialog.getByRole("radio", { name: new RegExp(escape(l.mode[mode])) }).check();
    if (shotPrefix) await shoot(page, `${shotPrefix}-step3`);
    await checkLayout(page, `${shotPrefix} step3`, { mobile });
    await dialog.getByRole("button", { name: l.next, exact: true }).click();

    // Step 4: prefilled job description and workflow (with skills), editable, role chosen.
    ok((await dialog.locator(".nf-progress").innerText()).trim() === l.step(4), `${shotPrefix}: step 4 announced`);
    const job = dialog.getByLabel(l.job, { exact: true });
    const workflow = dialog.getByLabel(l.workflow, { exact: true });
    const jobText = await job.inputValue();
    const workflowText = await workflow.inputValue();
    ok(jobText.includes(l.needle[template][0]), `${shotPrefix}: the template prefilled the job description (${jobText.slice(0, 40)})`);
    ok(workflowText.includes(l.needle[template][1]), `${shotPrefix}: the template prefilled the workflow and its skills (${workflowText.slice(0, 40)})`);
    const jobFinal = `${jobText}${editJob}`;
    const workflowFinal = `${workflowText}${editWorkflow}`;
    await job.fill(jobFinal);
    await workflow.fill(workflowFinal);
    const roleSelect = dialog.getByLabel(l.role, { exact: true });
    ok((await roleSelect.locator("option").first().innerText()).trim() === l.roleNone, `${shotPrefix}: no role is the first choice`);
    await roleSelect.selectOption(roleId);
    const roleInfo = dialog.locator(".nf-roleinfo");
    await roleInfo.waitFor({ state: "visible" });
    ok((await roleInfo.innerText()).includes(l.roleSkills) && (await roleInfo.innerText()).includes("Build an app"), `${shotPrefix}: the chosen role shows its skills`);
    if (shotPrefix) await shoot(page, `${shotPrefix}-step4`);
    await checkLayout(page, `${shotPrefix} step4`, { mobile });
    if (largeText) {
      ok(await page.evaluate(() => [...document.querySelectorAll(".dialog .entry, .dialog .nf-choice")].every((el) => el.scrollWidth <= el.clientWidth + 1)), `${shotPrefix}: fields and choices hold at ${largeText}px text`);
    }
    await dialog.getByRole("button", { name: l.next, exact: true }).click();

    // Step 5: summary before creation.
    ok((await dialog.locator(".nf-progress").innerText()).trim() === l.step(5), `${shotPrefix}: step 5 announced`);
    const summary = await dialog.locator(".nf-summary").innerText();
    for (const expected of [name, parent ? opts.parentLabel : l.root, l.template[template], l.mode[mode], opts.roleLabel || "Developer", jobFinal.slice(0, 30), workflowFinal.slice(0, 30)]) {
      ok(summary.includes(expected), `${shotPrefix}: summary shows ${expected} (${summary.replace(/\s+/g, " ").slice(0, 180)})`);
    }
    if (shotPrefix) await shoot(page, `${shotPrefix}-step5`);
    await checkLayout(page, `${shotPrefix} step5`, { mobile });
    return { jobFinal, workflowFinal };
  }

  async function runFlow(opts) {
    const { lang, width = 1440, height = 900, scheme = "light", mobile = false, largeText = 0, create = true, name, parent = "", parentLabel = "", template, mode, roleLabel = "Developer", editJob = " Checked by hand.", editWorkflow = "\nHand step added.", shotPrefix, shotTree = false, expectParentLabel } = opts;
    const l = L[lang];
    const { context, page } = await newPage({ width, height, scheme, lang, mobile, largeText });
    const dialog = await openWizard(page, l);
    const slug = slugOf(name);
    const { jobFinal, workflowFinal } = await goToSummary(page, dialog, l, { ...opts, shotPrefix, mobile, largeText, roleId: "developer", roleLabel });
    const before = await api("GET", "tree");
    ok(!findNode(before.body.tree, slug), `${shotPrefix}: nothing exists before the summary is confirmed`);
    if (!create) {
      await dialog.getByRole("button", { name: l.cancel, exact: true }).click();
      await page.locator(".dialog").waitFor({ state: "detached" });
      const after = await api("GET", "tree");
      ok(!findNode(after.body.tree, slug), `${shotPrefix}: cancelling creates nothing`);
      ok(page.errors.length === 0, `${shotPrefix}: no page error ${page.errors.slice(0, 2).join(" | ")}`);
      await context.close();
      return;
    }
    const watchHeader = !mobile && width > 720;
    if (watchHeader) await page.evaluate(() => {
      window.__nfHeaderSamples = [];
      const record = () => {
        const fix = document.querySelector(".chat-pane .chat-fix");
        if (!fix) return;
        const state = fix.closest(".chat-state");
        const chip = document.querySelector(".chat-pane .engine-chip");
        const hb = fix.closest(".hb");
        if (!state || !chip || !hb) return;
        const sr = state.getBoundingClientRect(), fr = fix.getBoundingClientRect(), cr = chip.getBoundingClientRect();
        window.__nfHeaderSamples.push({
          stateW: Math.round(sr.width),
          fixW: Math.round(fr.width),
          fixH: Math.round(fr.height),
          overlap: fr.left < cr.right && fr.right > cr.left && fr.top < cr.bottom && fr.bottom > cr.top,
          hbH: Math.round(hb.getBoundingClientRect().height),
        });
      };
      const mo = new MutationObserver(record);
      mo.observe(document.documentElement, { childList: true, subtree: true });
      const tick = () => { record(); if (window.__nfHeaderSampling) requestAnimationFrame(tick); };
      window.__nfHeaderSampling = true;
      requestAnimationFrame(tick);
      window.__nfStopHeaderWatch = () => { window.__nfHeaderSampling = false; mo.disconnect(); };
    });
    await dialog.getByRole("button", { name: l.create, exact: true }).click();
    await page.locator(".dialog").waitFor({ state: "detached", timeout: 8000 });
    await page.locator(".toast").waitFor();
    ok((await page.locator(".toast").innerText()).includes(l.created(name)), `${shotPrefix}: creation is confirmed by a sentence (${await page.locator(".toast").innerText()})`);
    await page.waitForFunction((id) => location.hash.includes(`/f/${id}`), slug);
    if (watchHeader) {
      await page.waitForTimeout(120);
      const samples = await page.evaluate(() => {
        window.__nfStopHeaderWatch?.();
        return window.__nfHeaderSamples || [];
      });
      ok(samples.length > 0, `${shotPrefix}: header layout sampled after creation`);
      const bad = samples.find((sample) => sample.overlap || sample.fixH > 44 || sample.stateW < sample.fixW);
      ok(!bad, `${shotPrefix}: the engine warning keeps one line beside the Demo chip from the first frame (${JSON.stringify(bad)})`);
    }
    const tree = await api("GET", "tree");
    const node = findNode(tree.body.tree, slug);
    ok(node && node.label === name && node.has_bot === true, `${shotPrefix}: the folder appears in the tree with its bot (${JSON.stringify(node)})`);
    ok(findParent(tree.body.tree, slug) === (parent || null), `${shotPrefix}: the folder sits under the chosen parent (${findParent(tree.body.tree, slug)})`);
    const laws = await api("GET", `spaces/${slug}/laws`);
    ok(laws.status === 200, `${shotPrefix}: the folder's laws are readable (${laws.status})`);
    ok(laws.body.prompt.mode === mode, `${shotPrefix}: the mode on the server is ${mode} (${laws.body.prompt.mode})`);
    ok(laws.body.prompt.roles.some((role) => role.name === "developer"), `${shotPrefix}: the chosen role is worn by the folder (${JSON.stringify(laws.body.prompt.roles)})`);
    const texts = (laws.body.effective?.laws || []).map((item) => item.text);
    ok(texts.includes(jobFinal.trim()), `${shotPrefix}: the edited job description is stored as a law of the folder`);
    ok(texts.includes(workflowFinal.trim()), `${shotPrefix}: the edited workflow is stored as a law of the folder`);
    const prompt = laws.body.text || "";
    ok(prompt.includes(jobFinal.trim()) && prompt.includes(workflowFinal.trim()), `${shotPrefix}: the folder's instructions reach the bot prompt`);
    if (mobile) {
      await page.goto(`${url}/#/`);
      await page.locator(".sidebar").waitFor({ state: "visible" });
    }
    const row = page.locator(`.sidebar .trow[data-id="${slug}"]`);
    await row.waitFor({ state: "visible" });
    ok((await row.innerText()).includes(name), `${shotPrefix}: the new folder is visible in the sidebar tree`);
    if (shotPrefix && shotTree) await shoot(page, `${shotPrefix}-tree`);
    ok(page.errors.length === 0, `${shotPrefix}: no page error ${page.errors.slice(0, 2).join(" | ")}`);
    await context.close();
  }

  // ---- French desktop, light: full flow, cancel, duplicate, create --------------------------------
  await section("desktop fr", async () => {
    const l = L.fr;
    const { context, page } = await newPage({ width: 1440, height: 900, scheme: "light", lang: "fr" });
    // Cancel at the summary creates nothing.
    const dialog = await openWizard(page, l);
    await goToSummary(page, dialog, l, {
      name: "Jardin annulé",
      parent: "house",
      parentLabel: "Household",
      template: "software",
      mode: "plan",
      editJob: " Annulé.",
      editWorkflow: "\nAnnulé.",
      shotPrefix: "",
    });
    await dialog.getByRole("button", { name: l.cancel, exact: true }).click();
    await page.locator(".dialog").waitFor({ state: "detached" });
    ok(!findNode((await api("GET", "tree")).body.tree, "jardin-annule"), "fr desktop: cancelling at the summary creates nothing");
    // Reopen: the wizard is fresh.
    const again = await openWizard(page, l);
    ok((await again.getByLabel(l.name, { exact: true }).inputValue()) === "", "fr desktop: reopening the wizard starts empty");
    await again.getByRole("button", { name: "Fermer", exact: true }).click();
    await page.locator(".dialog").waitFor({ state: "detached" });
    await context.close();

    // Full flow with screenshots of every step.
    await runFlow({
      lang: "fr", width: 1440, height: 900, scheme: "light",
      name: "Jardin partagé", parent: "house", parentLabel: "Household",
      template: "software", mode: "plan",
      editJob: " Vérifié à la main.", editWorkflow: "\nÉtape maison ajoutée.",
      shotPrefix: "desktop-fr-light", shotTree: true,
    });

    // Duplicate name is refused on step 1 with a sentence, and nothing is written.
    const dupPage = await newPage({ width: 1440, height: 900, scheme: "light", lang: "fr" });
    const dup = await openWizard(dupPage.page, l);
    await dup.getByLabel(l.name, { exact: true }).fill("Jardin partagé");
    await dup.getByRole("button", { name: l.next, exact: true }).click();
    const error = dup.locator(".nf-step .err");
    await error.waitFor({ state: "visible" });
    ok((await error.innerText()).trim() === l.errorDuplicate, "fr desktop: a duplicate name is refused with a sentence");
    ok((await dup.locator(".nf-progress").innerText()).trim() === l.step(1), "fr desktop: a duplicate name keeps the wizard on step 1");
    await dup.getByRole("button", { name: l.cancel, exact: true }).click();
    await dupPage.context.close();
  });

  // ---- English desktop, dark: another template and mode, root parent -----------------------------
  await section("desktop en", async () => {
    await runFlow({
      lang: "en", width: 1440, height: 900, scheme: "dark",
      name: "Weekend campaign", parent: "", parentLabel: "",
      template: "game", mode: "exec",
      editJob: " Keep it short.", editWorkflow: "\nSession zero.",
      shotPrefix: "desktop-en-dark", shotTree: true,
    });
  });

  // ---- French phone, light: bottom sheet and touch sizes -----------------------------------------
  await section("phone fr", async () => {
    await runFlow({
      lang: "fr", width: 390, height: 844, scheme: "light", mobile: true,
      name: "Boîte à outils", parent: "house", parentLabel: "Household",
      template: "object", mode: "hybrid",
      editJob: " Pour l'atelier.", editWorkflow: "\nContrôle final.",
      shotPrefix: "phone-fr-light", shotTree: true,
    });
    // All controls stay reachable at the touch size on the phone.
    const { context, page } = await newPage({ width: 390, height: 844, scheme: "light", lang: "fr", mobile: true });
    const dialog = await openWizard(page, L.fr);
    const small = await page.evaluate(() => [...document.querySelectorAll(".dialog button:not(.switch), .dialog select, .dialog input[type=text], .dialog textarea")].filter((el) => {
      const box = el.getBoundingClientRect();
      return box.width && getComputedStyle(el).visibility !== "hidden" && (box.height < 43 || (el.matches("button, select") && box.width < 43));
    }).map((el) => `${el.tagName.toLowerCase()}:${Math.round(el.getBoundingClientRect().width)}x${Math.round(el.getBoundingClientRect().height)}`));
    ok(small.length === 0, `phone fr: the wizard controls meet the touch size (${small.join(", ")})`);
    await dialog.getByRole("button", { name: "Annuler", exact: true }).click();
    await context.close();
  });

  // ---- English phone, dark: another flow ----------------------------------------------------------
  await section("phone en", async () => {
    await runFlow({
      lang: "en", width: 390, height: 844, scheme: "dark", mobile: true,
      name: "Garden lamp", parent: "house-garden", parentLabel: "Garden",
      template: "software", mode: "plan",
      editJob: " Weatherproof.", editWorkflow: "\nPrint a trial.",
      shotPrefix: "phone-en-dark", shotTree: false,
    });
  });

  // ---- Large text (24px): desktop and phone summary stay inside the screen ------------------------
  await section("large text", async () => {
    for (const [width, height, mobile] of [[1440, 900, false], [390, 844, true]]) {
      await runFlow({
        lang: "fr", width, height, scheme: "light", mobile, largeText: 24, create: false,
        name: "Grand texte", parent: "house", parentLabel: "Household",
        template: "object", mode: "hybrid",
        editJob: " Texte agrandi.", editWorkflow: "\nÉtape lisible.",
        shotPrefix: mobile ? "large-390" : "large-1440",
      });
    }
  });
} finally {
  await browser?.close();
  server.kill();
}

if (failures.length) {
  console.error(`${failures.length} failure(s) out of ${checks} checks:`);
  for (const failure of failures) console.error(`- ${failure}`);
  process.exit(1);
}
console.log(`new-folder: ${checks} checks passed`);
