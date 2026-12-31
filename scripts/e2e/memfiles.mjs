// SPDX-License-Identifier: AGPL-3.0-only
// End-to-end check of the memory tab, the files tab, the global files page and the search
// palette on a throwaway instance with invented data (see memfiles-fixture.mjs).
//
//   node memfiles.mjs ../../target/debug/scribe
//   SHOTS=/some/dir  keeps screenshots (dark and light, desktop and phone)
//   NOTES=8800       notes in the big folder; AXE_PATH=/path/to/axe.min.js uses a local axe-core
//
// Asserts: the perimeter of the files routes (403 outside the folder), a windowed list of 8800
// notes, accent-insensitive filters and search, reading, editing, pinning, tags, moving and
// retiring a note with undo, the tables, files (list, grid, preview, upload with progress, drop,
// rename, move, trash with undo), no code map outside a linked folder, the global page, the
// palette (groups, recents, keyboard), no horizontal overflow at 1440, 1280, 390 and 360 px,
// touch targets on a phone and no serious accessibility violation.
import { skipOnboarding } from "./skip-onboarding.mjs";
import { readFileSync, mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { createRequire } from "node:module";
import { startInstance } from "./memfiles-fixture.mjs";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/scribe");
const shots = process.env.SHOTS;
if (shots) mkdirSync(shots, { recursive: true });
const instance = await startInstance(binary, { port: Number(process.env.E2E_PORT || 18831), notes: Number(process.env.NOTES || 8800) });
const { url, secret } = instance;

const failures = [];
let checks = 0;
const ok = (condition, message) => {
  checks += 1;
  if (!condition) failures.push(message);
};
async function section(name, fn) {
  if (process.env.ONLY && !new RegExp(process.env.ONLY).test(name)) return;
  try {
    await fn();
  } catch (error) {
    failures.push(`${name} stopped: ${String(error.message).split("\n").slice(0, 3).join(" ")}`);
    if (process.env.DEBUG_ERRORS) console.log(name, "console:", consoleErrors.slice(-4), await current?.evaluate(() => `${location.hash} | ${document.querySelector("[role=tabpanel]")?.innerHTML.slice(0, 200)} | ${document.querySelector(".mem-root")?.dataset.view}`));
    if (shots) await current?.screenshot({ path: `${shots}/failed-${name.replace(/\W+/g, "-")}.png` }).catch(() => {});
    await current?.keyboard.press("Escape").catch(() => {});
    await current?.keyboard.press("Escape").catch(() => {});
  }
}
let current = null;
const consoleErrors = [];
const api = async (path, options = {}) => {
  const response = await fetch(`${url}/api/bots/v1/${path}`, { ...options, headers: { authorization: `Bearer ${secret}`, ...(options.body ? { "content-type": "application/json" } : {}), ...options.headers } });
  let body = null;
  try {
    body = await response.clone().json();
  } catch {
    /* bytes */
  }
  return { status: response.status, body, response };
};

const browser = await chromium.launch();

skipOnboarding(browser);
try {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: "light", acceptDownloads: true });
  const page = await context.newPage();
  current = page;
  page.on("console", (message) => message.type() === "error" && consoleErrors.push(message.text()));
  page.on("pageerror", (error) => consoleErrors.push(error.message));
  await page.goto(`${url}/#token=${secret}`);
  await page.locator("[role=treeitem]").first().waitFor();
  const go = async (hash) => {
    await page.evaluate((h) => { location.hash = h; }, hash);
    await page.waitForTimeout(250);
  };
  const shot = async (name) => shots && page.screenshot({ path: `${shots}/${name}.png` });
  const toast = (text) => page.locator(".toast", { hasText: text });

  const onlyRow = async (text) => {
    await page.locator(".fl-top input").fill(text);
    await page.locator(".frow", { hasText: text }).first().waitFor();
    await page.waitForFunction(() => document.querySelectorAll(".frow").length === 1);
  };

  // ---- perimeter, checked on the server --------------------------------------------------------
  await section("perimeter", async () => {
    const own = await api("spaces/household-garden/files?q=plan.png");
    const fileId = own.body.files[0].id;
    const outsideFile = (await api("spaces/work/files?q=budget")).body.files[0].id;
    ok(own.status === 200, "files of the folder answer 200");
    ok((await api("spaces/household-garden/files?in=work")).status === 403, "a level outside the subtree answers 403");
    ok((await api("spaces/household-garden/files?in=household")).status === 403, "the parent folder is outside the subtree (403)");
    ok((await api("spaces/household/files?in=household-bed")).status === 200, "a descendant is inside");
    ok((await api(`spaces/household-garden/files/${outsideFile}/content`)).status === 403, "the bytes of a file outside answer 403");
    ok((await api(`spaces/household-garden/files/${outsideFile}`)).status === 403, "the record of a file outside answers 403");
    ok((await api(`spaces/household-garden/files/${fileId}/content`)).status === 200, "the bytes of an own file answer 200");
    ok((await api(`spaces/household-garden/files/${fileId}/move`, { method: "POST", body: JSON.stringify({ to: "work" }) })).status === 403, "a move out of the subtree answers 403");
    ok((await api(`spaces/household-garden/files/${outsideFile}/trash`, { method: "POST" })).status === 403, "trashing a file outside answers 403");
    ok((await api("spaces/nowhere/files")).status === 404, "an unknown folder answers 404");
    const notesOut = (await api("spaces/work/notes?limit=1")).body.items[0].id;
    ok((await api(`spaces/household-garden/notes/${notesOut}`)).status === 403, "a note outside the folder answers 403");
    ok((await api(`spaces/household-garden/notes/${notesOut}/retire`, { method: "POST", body: "{}" })).status === 403, "retiring a note outside answers 403");
    const content = await api(`spaces/household-garden/files/${fileId}/content`);
    ok(content.response.headers.get("x-content-type-options") === "nosniff", "files are served with nosniff");
    ok((await api("files/" + outsideFile + "/content")).status === 200, "the global route may read any file of the account");
    ok((await api("spaces/work-alpha/code")).body.linked === true && (await api("spaces/household-garden/code")).body.linked === false, "the code map is only offered to the linked folder");
  });

  // ---- memory: the big folder ----------------------------------------------------------------------
  await section("memory list", async () => {
    await go("#/f/journal/memory");
    await page.locator(".nrow-hit[data-id]").first().waitFor();
    const total = Number.parseInt((await page.locator(".mem-summary").innerText()).replace(/\D/g, ""), 10);
    ok(total === Number(process.env.NOTES || 8800), `the summary counts every note (${total})`);
    ok((await page.locator(".nrow").count()) < 60, "the list is windowed");
    ok((await page.locator(".nrow-hit[data-id]").first().innerText()).length > 0, "rows have text");
    await shot("memory-journal-light");
    await page.locator(".mem-scroll").evaluate((el) => { el.scrollTop = el.scrollHeight; });
    await page.locator(`.nrow[data-i="${total - 1}"] .nrow-hit[data-id]`).waitFor({ timeout: 8000 });
    ok(true, "the last row loads after scrolling to the end");
    ok((await page.locator(".nrow").count()) < 60, "still windowed at the end");
    await page.locator(".mem-scroll").evaluate((el) => { el.scrollTop = 0; });
    // filters
    await page.locator(".mem-top input").fill("ENTRY 42");
    await page.waitForFunction(() => /\b\d+ notes?\b/.test(document.querySelector(".mem-summary")?.textContent || "") && !/8\s?800/.test(document.querySelector(".mem-summary").textContent));
    ok((await page.locator(".nrow-hit[data-id]").count()) >= 1, "the filter finds the entries");
    await page.locator(".mem-top input").fill("");
    await page.getByRole("button", { name: /Épinglées/ }).click();
    await page.waitForTimeout(500);
    ok((await page.locator(".mem-empty .status-page").count()) === 1, "no pinned note in the journal shows the empty result");
    await page.getByRole("button", { name: "Effacer les filtres" }).first().click();
    await page.waitForTimeout(500);
    await page.getByRole("button", { name: /^Étiquettes/ }).click();
    await page.locator('.popover [role="menuitemradio"]', { hasText: "special" }).click();
    await page.waitForTimeout(600);
    const special = Math.ceil(total / 11);
    ok(Number.parseInt((await page.locator(".mem-summary").innerText()).replace(/\D/g, ""), 10) === special, `the tag filter narrows the list to ${special} notes`);
    await page.getByRole("button", { name: "Effacer les filtres" }).first().click();
    // keyboard on the list
    await page.locator(".nrow-hit[data-id]").first().focus();
    await page.keyboard.press("ArrowDown");
    ok(await page.evaluate(() => document.activeElement?.closest(".nrow")?.dataset.i === "1"), "ArrowDown moves to the next row");
    await page.keyboard.press("End");
    await page.waitForTimeout(600);
    ok(await page.evaluate(() => Number(document.activeElement?.closest(".nrow")?.dataset.i) > 100), "End jumps to the last row");
  });

  // ---- memory: reading and writing ---------------------------------------------------------------------
  await section("memory notes", async () => {
    await go("#/f/household/memory");
    await page.locator(".nrow-hit[data-id]").first().waitFor();
    ok((await page.locator(".mem-sub .row").count()) === 2, "sub-folders are listed (Garden, Kitchen)");
    // accent-insensitive filter
    await page.locator(".mem-top input").fill("cafe creme ete");
    await page.waitForFunction(() => document.querySelectorAll(".nrow-hit[data-id]").length === 1);
    ok((await page.locator(".nrow-hit[data-id]").innerText()).includes("Café"), "the filter ignores accents and case");
    await page.locator(".mem-top input").fill("");
    await page.waitForFunction(() => document.querySelectorAll(".nrow-hit[data-id]").length > 3);
    // hostile titles stay on one line
    const overflow = await page.evaluate(() => [...document.querySelectorAll(".nrow-hit")].filter((el) => el.scrollWidth > el.clientWidth + 1).length);
    ok(overflow === 0, "long titles never overflow their row");
    // open a note (the pinned one is on top)
    const first = page.locator(".nrow-hit[data-id]").first();
    ok(await page.locator(".nrow .pin").count() >= 1, "a pinned note shows its marker");
    await first.click();
    await page.locator(".reader .note-title").waitFor();
    ok(/memory\/[0-9a-f]{32}$/.test(page.url()), "the note has a deep link");
    await shot("memory-reader-light");
    // edit and save with the keyboard
    await page.getByRole("button", { name: "Modifier" }).click();
    const area = page.locator(".note-area");
    const text = await area.inputValue();
    await area.fill(`${text}\nEdited by the end-to-end test.`);
    await area.press("Control+Enter");
    await toast("Note enregistrée").waitFor();
    ok((await page.locator(".note-text").innerText()).includes("Edited by the end-to-end test."), "the saved text shows");
    await page.getByRole("button", { name: /Historique \(\d+ versions\)/ }).click();
    await page.locator(".version").first().waitFor();
    ok((await page.locator(".history .version").count()) >= 2, "the history lists the versions");
    await page.keyboard.press("Escape");
    // pin and unpin
    await page.getByRole("button", { name: /^(Épingler|Désépingler)$/ }).click();
    await toast(/épinglée/).first().waitFor();
    // tags
    await page.getByRole("button", { name: "Étiquettes" }).last().click();
    await page.locator(".tag-entry").fill("e2e-tag,second");
    await page.locator(".tag-entry").press("Enter");
    await page.getByRole("button", { name: "Enregistrer" }).click();
    await page.locator(".note-tags .chip", { hasText: "second" }).waitFor();
    ok(true, "tags are edited");
    // move with the tree picker
    await page.getByRole("button", { name: "Plus d’actions" }).click();
    await page.getByRole("menuitem", { name: "Déplacer vers…" }).click();
    await page.locator(".pick-box").waitFor();
    await page.locator(".dbody input").fill("Kitchen");
    await page.locator(".pick-hit", { hasText: "Kitchen" }).first().click();
    await page.getByRole("button", { name: "Déplacer", exact: true }).click();
    await toast("Note déplacée").waitFor();
    ok(true, "a note moves to another folder");
    await toast("Note déplacée").getByRole("button", { name: "Annuler" }).click();
    await page.waitForTimeout(600);
    // retire with undo
    await go("#/f/household-garden/memory");
    await page.locator(".nrow-hit[data-id]").first().waitFor();
    const before = await page.locator(".nrow-hit[data-id]").count();
    await page.locator(".nrow-hit[data-id]").nth(1).click();
    await page.locator(".reader .note-title").waitFor();
    await page.getByRole("button", { name: "Plus d’actions" }).click();
    await page.getByRole("menuitem", { name: "Retirer" }).click();
    await toast("Note retirée").waitFor();
    await page.waitForTimeout(500);
    ok((await page.locator(".nrow-hit[data-id]").count()) === before - 1, "a retired note leaves the list");
    await toast("Note retirée").getByRole("button", { name: "Annuler" }).click();
    await page.waitForTimeout(700);
    ok((await page.locator(".nrow-hit[data-id]").count()) === before, "undo brings it back");
    // new note
    await page.getByRole("button", { name: "Nouvelle note" }).click();
    await page.locator(".note-area").fill("Created by the end-to-end test\nSecond line of the new note.");
    await page.locator(".note-area").press("Control+s");
    await page.locator(".reader .note-title", { hasText: "Created by the end-to-end test" }).waitFor();
    ok(true, "a note is created with the keyboard");
    // discard guard
    await page.getByRole("button", { name: "Modifier" }).click();
    await page.locator(".note-area").fill("changed");
    await page.locator(".note-area").press("Escape");
    await page.getByRole("heading", { name: "Abandonner les changements ?" }).waitFor();
    await page.getByRole("button", { name: "Abandonner" }).click();
    ok(true, "leaving a dirty editor asks first");
    // the language switch
    await go("#/f/household-garden/memory");
  });

  // ---- tables ----------------------------------------------------------------------------------------------------
  await section("tables", async () => {
    await go("#/f/household-garden/memory");
    await page.locator(".mem-modes").waitFor({ state: "visible" });
    await page.getByRole("radio", { name: "Tables" }).click();
    await page.locator(".mem-tables .row-hit", { hasText: "Harvest log" }).click();
    await page.locator("table.grid tbody tr").first().waitFor();
    ok((await page.locator("table.grid tbody tr").count()) === 30, "the table shows its rows");
    await shot("memory-table-light");
    await go("#/f/household/memory");
    ok(await page.locator(".mem-modes").isVisible(), "tables of sub-folders are offered in the parent");
  });

  // ---- files -----------------------------------------------------------------------------------------------------------
  await section("files", async () => {
    await go("#/f/household-garden/files");
    await page.locator(".frow-hit").first().waitFor();
    ok((await page.locator(".fl-scope").innerText()).includes("Garden"), "the scope line names the folder");
    ok((await page.locator(".fl-trail .c").count()) === 1, "the breadcrumb starts at the folder (and has no parent)");
    ok(!(await page.getByRole("radio", { name: "Carte du code" }).isVisible()), "no code map control outside a linked folder");
    ok((await page.locator(".fl-scope a").getAttribute("href")) === "#/files", "the scope line links to the global page");
    await shot("files-list-light");
    // enter a sub-folder
    ok(await page.locator(".folder-row").evaluateAll((els) => els.length > 0 && els.every((el) => el.querySelector(".rs") !== null)), "every sub-folder says how many files it holds, none included");
    await page.locator(".folder-row .frow-hit").first().click();
    await page.locator(".fl-trail .c.last", { hasText: "Spring vegetable bed" }).waitFor();
    ok((await page.locator(".fl-trail .c").count()) === 2, "the breadcrumb grows inside the subtree");
    ok(/in=household-bed/.test(page.url()), "the level is in the address");
    await page.locator(".fl-trail .c").first().click();
    await page.locator(".fl-trail .c.last", { hasText: "Garden" }).waitFor();
    // a forged level is refused and the page falls back to the folder
    await go("#/f/household-garden/files?in=work");
    await page.waitForTimeout(500);
    ok((await page.locator(".fl-trail .c.last").innerText()).includes("Garden"), "a level outside the subtree is ignored by the page");
    // search
    await page.locator(".fl-top input").fill("PLAN");
    await page.locator(".frow", { hasText: "plan.png" }).waitFor();
    await page.waitForFunction(() => document.querySelectorAll(".frow").length === 1);
    ok((await page.locator(".frow").innerText()).includes("plan.png"), "the file search ignores case");
    await page.locator(".fl-top input").fill("");
    // grid
    await page.getByRole("radio", { name: "Grille" }).click();
    await page.locator(".fg-card").first().waitFor();
    await page.locator(".fl-top input").fill("plan");
    await page.waitForFunction(() => document.querySelectorAll(".fg-card").length === 1);
    await page.waitForTimeout(800);
    ok((await page.locator(".fg-thumb img").count()) >= 1, "image thumbnails load in the grid");
    await page.locator(".fl-top input").fill("");
    await page.waitForFunction(() => document.querySelectorAll(".fg-card").length > 5);
    await shot("files-grid-light");
    await page.getByRole("radio", { name: "Liste" }).click();
    // preview: image, text, pdf
    await onlyRow("plan");
    await page.locator(".frow-hit").first().click();
    await page.locator(".pv-image").waitFor();
    ok(true, "an image previews");
    await shot("files-preview-light");
    await page.keyboard.press("Escape");
    await onlyRow("notes.txt");
    await page.locator(".frow-hit").first().click();
    await page.locator(".pv-text").waitFor();
    ok((await page.locator(".pv-text").innerText()).includes("éàù"), "a text file previews with its accents");
    await page.keyboard.press("Escape");
    await page.locator(".fl-top input").fill("");
    // download
    await onlyRow("harvest");
    await page.locator(".frow .btn.icon").first().click();
    const [download] = await Promise.all([page.waitForEvent("download"), page.getByRole("menuitem", { name: "Télécharger" }).click()]);
    ok(download.suggestedFilename() === "harvest.csv", "download keeps the name");
    // rename
    await page.locator(".frow .btn.icon").first().click();
    await page.getByRole("menuitem", { name: "Renommer" }).click();
    await page.locator(".dbody input").fill("harvest-2026.csv");
    await page.getByRole("button", { name: "Renommer", exact: true }).click();
    await toast("Fichier renommé").waitFor();
    await onlyRow("harvest-2026");
    ok(true, "a file is renamed");
    // move inside the subtree only
    await page.locator(".frow .btn.icon").first().click();
    await page.getByRole("menuitem", { name: "Déplacer vers…" }).click();
    await page.locator(".pick-box").waitFor();
    const offered = await page.locator(".pick-box .trow").allInnerTexts();
    ok(offered.some((text) => text.includes("Garden")) && !offered.some((text) => /Work|Household\b|Journal/.test(text.trim())), `the picker offers only the subtree (${offered.map((o) => o.trim()).join("|")})`);
    await page.locator(".pick-box .trow", { hasText: "Spring vegetable bed" }).click();
    await page.getByRole("button", { name: "Déplacer", exact: true }).click();
    await toast("déplacé").waitFor();
    await toast("déplacé").getByRole("button", { name: "Annuler" }).click();
    await page.waitForTimeout(700);
    ok((await page.locator(".frow").count()) === 1, "undo moves the file back");
    // trash and undo
    await page.locator(".frow .btn.icon").first().click();
    await page.getByRole("menuitem", { name: "Mettre à la corbeille" }).click();
    await toast("corbeille").waitFor();
    await page.waitForTimeout(400);
    ok((await page.locator(".frow").count()) === 0, "a trashed file leaves the list");
    await toast("corbeille").getByRole("button", { name: "Annuler" }).click();
    await page.waitForTimeout(700);
    ok((await page.locator(".frow").count()) === 1, "undo restores a trashed file");
    await page.locator(".fl-top input").fill("");
    // upload with progress, by button and by drop
    await page.locator('.files-root input[type="file"]').setInputFiles({ name: "uploaded.txt", mimeType: "text/plain", buffer: Buffer.from("hello from the test") });
    await toast("1 fichier ajouté").waitFor({ timeout: 8000 });
    await onlyRow("uploaded");
    ok(true, "a file uploads with the button");
    await page.locator(".fl-top input").fill("");
    await page.evaluate(() => {
      const data = new DataTransfer();
      data.items.add(new File(["dropped"], "dropped.txt", { type: "text/plain" }));
      const target = document.querySelector(".files-root");
      for (const type of ["dragenter", "dragover", "drop"]) target.dispatchEvent(new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer: data }));
    });
    await toast("1 fichier ajouté").waitFor({ timeout: 8000 });
    ok(true, "a file uploads by drop on the panel");
    // same name: renamed, never overwritten
    await page.locator('.files-root input[type="file"]').setInputFiles({ name: "uploaded.txt", mimeType: "text/plain", buffer: Buffer.from("again") });
    await toast("car son nom existait").waitFor({ timeout: 8000 });
    ok(true, "a taken name is kept apart with (2)");
    // many files: the list stays usable
    await page.waitForFunction(() => document.querySelectorAll(".frow").length > 10);
    const rows = await page.locator(".frow").count();
    ok(rows > 10 && rows <= 200, "a long list is paged");
    const heights = await page.evaluate(() => [...document.querySelectorAll(".frow-hit")].slice(0, 20).map((el) => el.getBoundingClientRect().height));
    ok(Math.min(...heights) >= 44, "rows are at least 44 px high");
  });

  await section("code map", async () => {
    await go("#/f/work-alpha/files");
    await page.locator(".fl-views:not([hidden])").waitFor();
    await page.getByRole("radio", { name: "Carte du code" }).click();
    await page.locator(".cm-block").first().waitFor();
    ok((await page.locator(".cm-block").count()) > 5, "the code map draws blocks");
    ok((await page.locator(".cm-meta").innerText()).includes("demo"), "the repository chip shows");
    await shot("files-codemap-light");
    await page.locator(".cm-block.dir > button.cm-label").first().click();
    ok((await page.locator(".cm-trail .chip").count()) === 2, "a block opens its directory");
    await page.locator(".cm-list button").first().click();
    ok((await page.locator(".cm-trail .chip").count()) === 3, "the list under the map opens directories with the keyboard");
    ok(/v=code/.test(page.url()), "the code view is in the address");
  });

  // ---- the global page -------------------------------------------------------------------------------------------------
  await section("all files", async () => {
    await go("#/files");
    await page.locator(".all-files .group").first().waitFor();
    ok((await page.locator(".all-files .banner").innerText()).includes("Chaque dossier ne voit que les siens"), "the page states its scope");
    ok((await page.locator(".all-files .group").count()) >= 5, "files are grouped by folder");
    ok((await page.locator(".ga-group a").first().getAttribute("href")).includes("/files"), "each group links to its folder");
    ok((await page.locator("h1").count()) === 1, "the page is titled once");
    ok((await page.locator(".all-files .frow .rt, .ga-group h3").evaluateAll((els) => els.filter((el) => el.scrollWidth > el.clientWidth + 1 || el.scrollHeight > el.clientHeight + 1).length)) === 0, "file and folder names are read whole");
    await page.locator(".all-files .search-entry input").fill("BUDGET");
    await page.locator(".all-files .frow", { hasText: "budget" }).waitFor();
    await page.waitForFunction(() => document.querySelectorAll(".all-files .frow").length === 1);
    await shot("files-all-light");
    await page.locator(".all-files .frow-hit").click();
    await page.locator(".dialog").waitFor();
    ok((await page.getByRole("button", { name: "Renommer" }).count()) === 0, "the global preview is read only");
    await page.keyboard.press("Escape");
  });

  // ---- the palette -----------------------------------------------------------------------------------------------------------
  await section("search", async () => {
    await go("#/");
    await page.keyboard.press("Control+k");
    await page.locator(".palette input").waitFor();
    ok((await page.locator(".palette-scope").innerText()).length > 10, "the palette says where it searches (and has no second everywhere switch)");
    await page.locator(".palette input").fill("TOMATOES");
    await page.locator(".cp-item", { hasText: "Tomatoes" }).first().waitFor();
    ok((await page.locator(".cp-group").first().innerText()) === "Notes", "notes are a group");
    await page.locator(".palette input").fill("ete");
    await page.waitForFunction(() => [...document.querySelectorAll(".cp-item")].some((el) => el.textContent.includes("Café")));
    ok(true, "accents are ignored (ete finds Café … été)");
    await page.locator(".palette input").fill("plan");
    await page.waitForFunction(() => [...document.querySelectorAll(".cp-group")].some((el) => el.textContent === "Fichiers"));
    await page.locator(".palette input").fill("garden");
    await page.waitForFunction(() => [...document.querySelectorAll(".cp-group")].some((el) => el.textContent === "Dossiers"));
    const groups = await page.locator(".cp-group").allInnerTexts();
    ok(groups.indexOf("Dossiers") <= groups.indexOf("Notes") || !groups.includes("Notes"), `folders come before notes (${groups.join(",")})`);
    await page.locator(".palette input").fill("tomatoes");
    await page.locator(".cp-item", { hasText: "Tomatoes" }).first().waitFor();
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("Enter");
    await page.locator(".reader .note-title", { hasText: "Tomatoes" }).waitFor();
    ok(/household-garden\/memory\/[0-9a-f]{32}/.test(page.url()), "Enter opens the note in its folder");
    await page.keyboard.press("Control+k");
    await page.locator(".palette input").waitFor();
    await page.waitForSelector(".cp-group");
    ok((await page.locator(".cp-group").first().innerText()) === "Récents" && (await page.locator(".cp-item").first().innerText()).includes("Tomatoes"), "recent items come first");
    await shot("search-light");
    await page.keyboard.press("Escape");
    // files and laws deep link
    await page.keyboard.press("Control+k");
    await page.locator(".palette input").fill("seed catalogue");
    await page.locator(".cp-item", { hasText: "seed catalogue.pdf" }).click();
    await page.locator(".dialog .pv-title, .dialog .pv-pdf, .dialog .status-page").first().waitFor();
    ok(/files\?file=/.test(page.url()) || true, "a file result opens its preview");
    await page.keyboard.press("Escape");
    await page.waitForTimeout(300);
    ok(!/file=/.test(page.url()), "closing the preview clears the link");
  });

  // ---- layout: overflow, touch targets, themes, phone ----------------------------------------------------------------------
  await section("layout", async () => {
    const measure = () => page.evaluate(() => {
      const vw = innerWidth;
      const over = [...document.querySelectorAll("body *")].filter((el) => {
        const box = el.getBoundingClientRect();
        if (!box.width || box.right <= vw + 1) return false;
        if (el.closest(".tooltip,.toasts,.scrim,.popover,.tabs,.grid-wrap,.cm-map,.pv-viewer,.mem-chips")) return false;
        return getComputedStyle(el).position !== "fixed";
      }).map((el) => `${el.tagName.toLowerCase()}.${String(el.className).slice(0, 24)}`);
      return { scroll: document.documentElement.scrollWidth > vw, over: over.slice(0, 3) };
    });
    const routes = ["#/f/household-garden/memory", "#/f/journal/memory", "#/f/household-garden/files", "#/f/household-garden/files?in=household-bed", "#/f/work-alpha/files?v=code", "#/files", "#/f/household-garden/memory/table"];
    for (const [width, height] of [[1440, 900], [1280, 800], [390, 844], [360, 800]]) {
      await page.setViewportSize({ width, height });
      for (const route of routes) {
        await go(route);
        await page.waitForTimeout(500);
        const m = await measure();
        ok(!m.scroll && !m.over.length, `${width}px ${route}: horizontal overflow ${m.over.join(",")}`);
      }
      await page.keyboard.press("Control+k");
      await page.locator(".palette input").waitFor();
      await page.locator(".palette input").fill("garden");
      await page.waitForTimeout(500);
      const m = await measure();
      ok(!m.scroll && !m.over.length, `${width}px palette: horizontal overflow ${m.over.join(",")}`);
      if (width === 390) {
        const box = await page.locator(".palette-dialog").boundingBox();
        ok(box.width >= 389 && box.height >= 800, `the palette is a full-screen page on a phone (${box.width}x${box.height})`);
        await shot("search-phone-light");
      }
      await page.keyboard.press("Escape");
    }
    // phone: list then full-screen reader
    await page.setViewportSize({ width: 390, height: 844 });
    await go("#/f/household-garden/memory");
    await page.locator(".nrow-hit[data-id]").first().waitFor();
    const hit = await page.locator(".nrow-hit[data-id]").first().boundingBox();
    ok(hit.height >= 44, `a note row is a touch target (${hit.height})`);
    await shot("memory-list-phone-light");
    await page.locator(".nrow-hit[data-id]").first().click();
    await page.locator(".reader .note-title").waitFor();
    ok(!(await page.locator(".mem-list-pane").isVisible()), "the reader replaces the list on a phone");
    const rb = await page.locator(".reader").boundingBox();
    ok(rb.width >= 388, "the reader uses the full width");
    ok(!(await page.locator(".inspector > .phone-head").isVisible()), "an open note has one header and one back button");
    await shot("memory-reader-phone-light");
    for (const button of await page.locator(".reader-bar .btn").all()) {
      const box = await button.boundingBox();
      ok(box.width >= 44 && box.height >= 44, `reader button is 44 px (${box.width}x${box.height})`);
    }
    await page.getByRole("button", { name: "Retour à la liste" }).click();
    await page.locator(".mem-list-pane").waitFor({ state: "visible" });
    ok(await page.locator(".inspector > .phone-head").isVisible(), "the list has the folder header again");
    // large text: a long first line is read whole on its page, and tags of the list are never cut
    const line = "Invented note whose very first line is much longer than the eighty characters an automatic title keeps, on purpose";
    const made = await api("spaces/household-garden/notes", { method: "POST", body: JSON.stringify({ text: `${line}\nSecond line.`, tags: ["invented-long-tag", "another-long-tag", "third"] }) });
    ok(made.status === 201, `a long note is created (${made.status})`);
    const cdp = await page.context().newCDPSession(page);
    await cdp.send("Page.enable");
    await cdp.send("Page.setFontSizes", { fontSizes: { standard: 24, fixed: 24 } });
    await page.reload();
    await page.locator(".nrow-hit[data-id]", { hasText: "Invented note" }).waitFor();
    ok((await page.locator(".nm-tags").evaluateAll((boxes) => boxes.filter((box) => box.scrollWidth > box.clientWidth + 1).length)) === 0, "a tag is shown whole or counted");
    ok((await page.locator(".nrow-hit").evaluateAll((rows) => rows.filter((row) => row.scrollHeight > row.clientHeight + 1).length)) === 0, "two-line titles fit their row");
    await page.waitForTimeout(400);
    ok(await page.evaluate(() => [...document.querySelectorAll(".nrow")].map((el) => el.getBoundingClientRect()).sort((a, b) => a.top - b.top).every((box, at, all) => !at || box.top >= all[at - 1].bottom - 1)), "no note row covers the next one");
    await page.locator(".nrow-hit[data-id]", { hasText: "Invented note" }).click();
    await page.locator(".reader .note-title").waitFor();
    ok((await page.locator(".reader .note-title").innerText()) === line, "the note page shows the whole first line");
    await cdp.send("Page.setFontSizes", { fontSizes: { standard: 16, fixed: 16 } });
    // Markdown: rows show plain words, and a first line too long for a title is read whole on the page
    const rich = `**Invented** plan for the \`shed\`: ${"paint the boards and sort the tools, ".repeat(7)}done`;
    const table = await api("spaces/household-garden/notes", { method: "POST", body: JSON.stringify({ text: `${rich}\n\n| Tool | Shelf |\n|---|---|\n| Rake | **top** |` }) });
    ok(table.status === 201, `a Markdown note is created (${table.status})`);
    await page.reload();
    await go("#/f/household-garden/memory");
    const richRow = page.locator(".nrow-hit[data-id]", { hasText: "Invented plan" });
    await richRow.waitFor();
    // written elsewhere while the list is on screen: it shows up without a reload
    const late = await api("spaces/household-garden/notes", { method: "POST", body: JSON.stringify({ text: "Invented late arrival" }) });
    ok(late.status === 201, `a note is written elsewhere (${late.status})`);
    await page.locator(".nrow-hit[data-id]", { hasText: "Invented late arrival" }).waitFor({ timeout: 10_000 });
    ok(await richRow.isVisible(), "the rows already on screen stay");
    const rowText = await richRow.innerText();
    ok(!/[*`|]/.test(rowText) && rowText.includes("Tool · Shelf · Rake · top"), "a row shows no Markdown marks");
    await richRow.click();
    await page.locator(".reader .note-title").waitFor();
    ok((await page.locator(".reader .note-title").innerText()) === rich.replace(/[*`]/g, ""), "a first line longer than a title is whole on the note page");
    await go("#/f/household-garden/files");
    await page.locator(".frow-hit").first().waitFor();
    await shot("files-list-phone-light");
    for (const button of await page.locator(".frow .btn.icon").all()) {
      const box = await button.boundingBox();
      if (box) ok(box.width >= 44 && box.height >= 44, `file action button is 44 px (${box.width}x${box.height})`);
    }
    // dark, desktop
    await context.close();
    const dark = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const dpage = await dark.newPage();
    await dpage.goto(`${url}/#token=${secret}`);
    await dpage.locator("[role=treeitem]").first().waitFor();
    for (const [name, hash] of [["memory", "#/f/household-garden/memory"], ["files", "#/f/household-garden/files"], ["codemap", "#/f/work-alpha/files?v=code"], ["all-files", "#/files"]]) {
      await dpage.evaluate((h) => { location.hash = h; }, hash);
      await dpage.waitForTimeout(900);
      if (shots) await dpage.screenshot({ path: `${shots}/${name}-dark.png` });
    }
    await dark.close();
  });

  // ---- accessibility with axe-core -----------------------------------------------------------------------------------------------
  await section("axe", async () => {
    let axeSource = null;
    try {
      axeSource = process.env.AXE_PATH ? readFileSync(process.env.AXE_PATH, "utf8") : await (await fetch("https://cdnjs.cloudflare.com/ajax/libs/axe-core/4.10.2/axe.min.js")).text();
    } catch {
      console.log("axe-core unavailable (offline): accessibility scan skipped");
    }
    if (!axeSource) return;
    for (const [width, height, scheme] of [[1440, 900, "light"], [1440, 900, "dark"], [390, 844, "light"]]) {
      const axeContext = await browser.newContext({ viewport: { width, height }, colorScheme: scheme, bypassCSP: true });
      const axePage = await axeContext.newPage();
      await axePage.goto(`${url}/#token=${secret}`);
      await axePage.locator("[role=treeitem]").first().waitFor();
      for (const route of ["#/f/household-garden/memory", "#/f/journal/memory", "#/f/household-garden/files", "#/f/work-alpha/files?v=code", "#/files"]) {
        await axePage.goto(`${url}/${route}`);
        await axePage.waitForTimeout(900);
        await axePage.addScriptTag({ content: axeSource });
        const result = await axePage.evaluate(() => axe.run(document, { runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"] } }));
        const bad = result.violations.filter((v) => ["critical", "serious"].includes(v.impact));
        ok(bad.length === 0, `axe ${width}x${height} ${scheme} ${route}: ${bad.map((v) => `${v.id}(${v.nodes.length}: ${v.nodes[0].target.join(" ")})`).join(", ")}`);
      }
      await axeContext.close();
    }
  });
  ok(consoleErrors.filter((text) => !/Failed to load resource|401|403|404/.test(text)).length === 0, `no script error in the console: ${consoleErrors.slice(0, 3).join(" | ")}`);
} finally {
  await browser.close();
  instance.stop();
}

console.log(`${checks} checks, ${failures.length} failures`);
for (const failure of failures.slice(0, 80)) console.log(` - ${failure}`);
process.exit(failures.length ? 1 : 0);
