// SPDX-License-Identifier: AGPL-3.0-only
// End-to-end check of the tree view and the Veilleur screen on a throwaway instance (local
// single-user mode), with invented folders.
//
//   node ui-tree.mjs ../../target/debug/scribe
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

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/scribe");
const port = Number(process.env.E2E_PORT || 18833);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const SECRET = randomBytes(18).toString("hex");
const dir = mkdtempSync(join(tmpdir(), "scribe-ui-tree-"));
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

const only = process.env.ONLY ? process.env.ONLY.split(",") : null;
const failures = [];
let checks = 0;
const ok = (condition, message) => {
  checks += 1;
  if (!condition) failures.push(message);
};

// Invented data: the general folder with the Veilleur, three roots, six levels, a very long name,
// and 60 siblings.
const FOLDERS = [
  ["assistants", "Assistants"],
  ["house", "Household"], ["house-garden", "Garden", "house"], ["house-bed", "Spring vegetable bed", "house-garden"],
  ["house-kitchen", "Kitchen", "house"], ["work", "Work"], ["work-projects", "Projects", "work"],
  ["work-alpha", "Alpha", "work-projects"], ["work-alpha-doc", "Documentation", "work-alpha"],
  ["work-alpha-doc-api", "Programming interface", "work-alpha-doc"], ["work-alpha-doc-api-v2", "Version two", "work-alpha-doc-api"],
  ["long", `A folder whose name is deliberately very very long to check the ellipsis in the diagram, the outline and the dialog ${"x".repeat(180)}`],
  ...Array.from({ length: 60 }, (_, at) => [`folder-${at}`, `Folder ${String(at).padStart(2, "0")}`, "long"]),
];
for (const [name, label, parent] of FOLDERS) await tool("space_create", { name, label, ...(parent ? { parent } : {}) });
for (const [id, label, kind] of [["claude-main", "Claude Code", "claude"], ["pi-go", "Pi with a coding plan", "pi"]]) {
  const made = await api("providers", "POST", { id, kind, label, default_model: kind === "pi" ? "glm-5" : "claude-opus" });
  ok(made.status === 201, `provider ${id} created: ${made.status}`);
}

const SIZES = [[1440, 900], [1280, 800], [390, 844], [360, 800]];
async function measure(page) {
  return page.evaluate(() => {
    const vw = innerWidth;
    const overflowing = [...document.querySelectorAll("body *")].filter((el) => {
      const box = el.getBoundingClientRect();
      if (!box.width || box.right <= vw + 1) return false;
      if (el.closest(".tooltip,.toasts,.scrim,.popover,.tabs,.tv-canvas,.tv-pal,.tv-wrap")) return false;
      return getComputedStyle(el).position !== "fixed" && getComputedStyle(el).visibility !== "hidden";
    }).map((el) => `${el.tagName.toLowerCase()}.${String(el.className).slice(0, 24)}`);
    const bigRadius = [...document.querySelectorAll("body *")].filter((el) => {
      const radius = parseFloat(getComputedStyle(el).borderTopLeftRadius) || 0;
      if (radius <= 12 || el.matches(".switch,.btn.circular,.dot,.badge")) return false;
      const box = el.getBoundingClientRect();
      return box.width > 0 && el.textContent.trim() && box.height > (parseFloat(getComputedStyle(el).lineHeight) || 20) * 1.8;
    }).length;
    return { scrollOverflow: document.documentElement.scrollWidth > vw, overflowing: overflowing.slice(0, 3), bigRadius };
  });
}
async function section(name, fn) {
  if (only && !only.includes(name)) return;
  try {
    await fn();
  } catch (error) {
    failures.push(`${name} section stopped: ${String(error.message).split("\n").slice(0, 3).join(" ")}`);
  }
}
const shot = async (page, name) => shots && page.screenshot({ path: join(shots, `${name}.png`) });
async function open(browser, width, height, scheme, hash) {
  const context = await browser.newContext({ viewport: { width, height }, colorScheme: scheme, locale: "fr-FR", reducedMotion: "reduce" });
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

  // ---- the server routes ---------------------------------------------------------------------
  await section("routes", async () => {
    const before = await api("overview");
    ok(before.status === 200 && before.body.spaces.house && before.body.spaces.house.own === null && before.body.spaces.house.effective === null, "overview: nothing bound at first");
    const unknown = await api("spaces/nope/binding", "POST", { provider: "pi-go" });
    ok(unknown.status === 404, `binding an unknown folder is refused: ${unknown.status}`);
    const wrong = await api("spaces/house/binding", "POST", { provider: "does-not-exist" });
    ok(wrong.status === 422, `binding an unknown provider is refused: ${wrong.status}`);
    const bad = await api("spaces/house/binding", "POST", { provider: "pi-go", effort: "nonsense" });
    ok(bad.status === 422, `an effort of another kind is refused: ${bad.status}`);
    const done = await api("spaces/house/binding", "POST", { provider: "pi-go", model: "glm-5", effort: "high" });
    ok(done.status === 200, `bind: ${done.status}`);
    const after = await api("overview");
    ok(after.body.spaces.house.own.provider === "pi-go" && after.body.spaces["house-bed"].effective.from === "house", "a descendant resolves to the nearest ancestor");
    const cleared = await api("spaces/house/binding/clear", "POST", {});
    ok(cleared.status === 200 && (await api("overview")).body.spaces["house-bed"].effective === null, "clear returns to inheriting");
  });

  // ---- geometry on both screens, every size and theme ----------------------------------------------
  for (const [width, height] of only ? [] : SIZES) {
    for (const scheme of ["light", "dark"]) {
      for (const [route, ready] of [["#/tree", ".tv-wrap"], ["#/tree?fixture=400", ".tv-wrap"], ["#/veilleur", ".vl-layout"], ["#/veilleur/pace", ".vl-layout"]]) {
        const { context, page, errors } = await open(browser, width, height, scheme, route);
        await page.locator(ready).waitFor();
        await page.waitForTimeout(250);
        const tag = `${width}x${height} ${scheme} ${route}`;
        const m = await measure(page);
        ok(!m.scrollOverflow && !m.overflowing.length, `horizontal overflow ${tag} ${JSON.stringify(m.overflowing)}`);
        ok(m.bigRadius === 0, `large radius around several lines ${tag}`);
        ok(errors.length === 0, `errors ${tag}: ${errors.slice(0, 2).join(" | ")}`);
        const name = `${width}-${scheme}-${route.replace(/[^a-z0-9]+/gi, "_")}`;
        if (scheme === "light" || width === 1440) await shot(page, name);
        await context.close();
      }
    }
  }

  // ---- tree behaviour (desktop) ---------------------------------------------------------------------
  await section("tree", async () => {
    const { context, page } = await open(browser, 1440, 900, "light", "#/");
    await page.locator(".tnode").first().waitFor();
    await page.waitForTimeout(300);
    const framing = await page.evaluate(() => {
      const view = document.querySelector(".tv-canvas").parentElement.getBoundingClientRect();
      const cards = [...document.querySelectorAll(".tnode")].map((el) => el.getBoundingClientRect());
      const sel = document.querySelector(".tnode.sel").getBoundingClientRect();
      const selected = sel.left >= view.left && sel.right <= view.right && sel.top >= view.top && sel.bottom <= view.bottom;
      return { selected, left: Math.min(...cards.map((c) => c.left)) - view.left, right: view.right - Math.max(...cards.map((c) => c.right)), top: Math.min(...cards.map((c) => c.top)) - view.top, edges: document.querySelector(".tv-edges path.in").getAttribute("d") || "" };
    });
    // A diagram narrower than the window is centred; a wider one starts at the left edge.
    const centred = Math.abs(framing.left - framing.right) <= 8;
    ok(framing.selected && (centred || framing.left <= 48) && framing.top <= 48, `the tree opens with the selected folder in view, centred or from the edge: ${JSON.stringify([framing.selected, framing.left, framing.right, framing.top])}`);
    ok(!framing.edges.includes("-"), "no edge leads to a parent that is not drawn");
    const counts = await page.locator(".tnode.sel .tn3").textContent();
    ok(/tâches?/.test(counts) && /lois?/.test(counts) && !counts.includes("–"), `the counts of a card say what they count: ${counts}`);
    await page.locator('input[type=search]').fill("household");
    await page.locator('.tnode[data-id="house"]').waitFor();
    await page.locator('input[type=search]').fill("");
    // One branch alone: its cards are as tall as what they hold, not a fixed height.
    await page.locator('.tnode[data-id="house"]').focus();
    await page.keyboard.press("f");
    await page.locator('.tnode[data-id="house-kitchen"]').waitFor();
    await page.waitForTimeout(400);
    const branch = await page.evaluate(() => {
      const card = (id) => document.querySelector(`.tnode[data-id="${id}"]`);
      const blank = [...document.querySelectorAll(".tnode")].map((el) => el.offsetHeight - (el.lastElementChild.getBoundingClientRect().bottom - el.firstElementChild.getBoundingClientRect().top));
      return { row: card("house-kitchen").getBoundingClientRect().top - card("house-garden").getBoundingClientRect().top, height: document.querySelector(".tv").clientHeight, blank: Math.max(...blank) };
    });
    ok(branch.row * 5 + 24 <= branch.height, `a folder and five sub-folders fit the height of the window: ${branch.row}px a row in ${branch.height}px`);
    ok(branch.blank <= 24, `a card is no taller than what it holds: ${branch.blank}px blank`);
    await page.keyboard.press("f");
    await page.locator('.tnode[data-id="house"]').waitFor();
    await page.waitForTimeout(400);
    ok(page.url().endsWith("#/") && (await page.locator("#app .nav-item[aria-current=page]").getAttribute("data-page")) === "tree", "the start page is the tree");
    ok(await page.locator('.tnode[data-id="house"]').count() === 1, "roots are drawn");
    ok(await page.locator('.tnode[data-id="house-garden"]').count() === 1, "the first level is open by default");
    ok(await page.locator('.tnode[data-id="house-bed"]').count() === 0, "the second level is folded by default");
    await page.locator('.tnode[data-id="house-garden"] .tog').click();
    await page.locator('.tnode[data-id="house-bed"]').waitFor();
    ok(await page.locator('.tnode[data-id="house-garden"]').getAttribute("aria-expanded") === "true", "unfolding sets aria-expanded");
    await page.locator('.tnode[data-id="house-garden"]').focus();
    await page.keyboard.press("ArrowDown");
    ok((await page.evaluate(() => document.activeElement?.dataset?.id)) === "house-bed", "arrow down moves to the next folder");
    await page.keyboard.press("ArrowLeft");
    ok((await page.evaluate(() => document.activeElement?.dataset?.id)) === "house-garden", "arrow left goes to the parent");
    await page.keyboard.press("ArrowLeft");
    ok(await page.locator('.tnode[data-id="house-garden"]').getAttribute("aria-expanded") === "false", "arrow left folds an open node");
    await page.keyboard.press("ArrowRight");
    ok(await page.locator('.tnode[data-id="house-garden"]').getAttribute("aria-expanded") === "true", "arrow right unfolds");
    // the assign menu with A, the preview, apply, undo
    await page.locator('.tnode[data-id="house"]').focus();
    await page.keyboard.press("a");
    const dialog = page.locator(".dialog");
    await dialog.waitFor();
    ok((await dialog.locator("h2").textContent()).includes("Household"), "A opens the assign dialog of the focused node");
    ok((await dialog.locator(".tv-preview").textContent()).includes("Ce qui va changer"), "the dialog shows what will change");
    await dialog.locator("select").first().selectOption("pi-go");
    await shot(page, "1440-light-assign-dialog");
    await dialog.getByRole("button", { name: "Appliquer" }).click();
    await page.locator(".toast").waitFor();
    ok((await api("overview")).body.spaces.house.own.provider === "pi-go", "apply writes the binding on the server");
    ok(await page.locator('.tnode[data-id="house"] .eng.solid').count() === 1, "the node shows a solid badge");
    ok(await page.locator('.tnode[data-id="house-garden"] .eng.faded').count() === 1, "its child shows a faded, inherited badge");
    ok((await page.locator('.tnode[data-id="house-garden"] .eng').getAttribute("data-tip")).includes("Household"), "the faded badge names its source");
    await shot(page, "1440-light-tree-assigned");
    await page.locator(".toast button", { hasText: "Annuler" }).click();
    await page.waitForTimeout(300);
    ok((await api("overview")).body.spaces.house.own === null, "undo removes the binding again");
    // drag from the palette onto a node (a descendant overrides)
    await api("spaces/house/binding", "POST", { provider: "pi-go", model: "glm-5" });
    await page.reload();
    await page.locator('input[type=search]').fill("household");
    await page.locator('.tnode[data-id="house"]').waitFor();
    await page.locator('.pal[data-as="claude-main"]').dragTo(page.locator('.tnode[data-id="house-kitchen"]'));
    await page.locator(".dialog").waitFor();
    ok(await page.locator(".dialog select").first().inputValue() === "claude-main", "dropping a palette item preselects it");
    await page.locator(".dialog").getByRole("button", { name: "Appliquer" }).click();
    await page.locator(".toast").waitFor();
    const lines = await page.locator(".tv-edges path.ov").getAttribute("d");
    ok(lines && lines.length > 0, "an override draws a thick accent line");
    // preview with an override below
    await page.locator('.tnode[data-id="house"]').focus();
    await page.keyboard.press("a");
    ok((await page.locator(".dialog .tv-preview").textContent()).includes("garde son propre choix"), "the dialog lists the descendants that keep their own choice");
    await page.keyboard.press("Escape");
    // search centres a node and opens its ancestors
    await page.locator('input[type=search]').fill("version two");
    await page.locator('.tnode[data-id="work-alpha-doc-api-v2"]').waitFor();
    let box = null;
    for (let at = 0; at < 20; at += 1) {
      box = await page.locator('.tnode[data-id="work-alpha-doc-api-v2"]').boundingBox();
      if (box && box.x > 0 && box.x + box.width < 1440 && box.y > 0 && box.y + box.height < 900) break;
      await page.waitForTimeout(100);
    }
    ok(box && box.x > 0 && box.x + box.width < 1440 && box.y > 0 && box.y + box.height < 900, `search centres the node on screen: ${JSON.stringify(box)}`);
    // zoom and fit
    await page.getByRole("button", { name: "Zoom arrière" }).click();
    await page.getByRole("button", { name: "Tout voir" }).click();
    ok(await page.locator(".tv-mini").isHidden(), "the mini map covers no card until it is asked for");
    await page.locator(".tv-minibtn").click();
    ok(await page.locator(".tv-mini").isVisible(), "the mini map opens on desktop");
    const marks = await page.locator(".tv-mini path.mr").evaluate((path) => path.getBBox().width);
    ok(marks >= 40, `the mini map stays readable with many rows: ${marks}px wide`);
    // outline: same data and actions
    await page.getByRole("radio", { name: "Plan" }).click();
    await page.locator('.prow[data-id="house"]').waitFor();
    ok((await page.locator(".tv-plan").getAttribute("role")) === "tree", "the plan is a tree");
    await page.locator('.prow[data-id="house"]').focus();
    await page.keyboard.press("a");
    ok(await page.locator(".dialog").count() === 1, "A works in the plan too");
    await shot(page, "1440-light-plan-dialog");
    await page.keyboard.press("Escape");
    await page.locator('.prow[data-id="house"] button[aria-haspopup=menu]').click();
    ok(await page.getByRole("menuitem", { name: "Assigner un assistant" }).count() === 1, "the node menu offers Assign an assistant");
    await page.keyboard.press("Escape");
    // picker for keyboard and phone
    await page.locator('.pal[data-as="pi-go"]').click();
    await page.locator(".tv-pick").waitFor();
    await page.locator(".tv-pickbody input").fill("kitchen");
    await page.locator(".tv-pick button:visible").first().click();
    ok((await page.locator(".dialog h2").textContent()).includes("Kitchen"), "picking an assistant then a branch opens the dialog");
    await page.keyboard.press("Escape");
    await context.close();
  });

  // ---- the diagram on a phone -----------------------------------------------------------------------
  await section("phone diagram", async () => {
    const { context, page } = await open(browser, 390, 844, "light", "#/tree");
    await page.getByRole("radio", { name: "Arbre" }).click();
    await page.locator(".tnode").first().waitFor();
    await page.waitForTimeout(600);
    const cards = await page.evaluate(() => [...document.querySelectorAll(".tnode")].map((el) => {
      const box = el.getBoundingClientRect();
      const name = el.querySelector(".tname");
      return { inside: box.left >= 0 && box.right <= innerWidth, named: Boolean(el.classList.contains("worker")) || name.scrollWidth <= name.clientWidth + 1 };
    }));
    ok(cards.length > 0 && cards.every((card) => card.inside), `no card is cut at the side: ${cards.filter((card) => !card.inside).length}`);
    ok(cards.every((card) => card.named), "folder names are whole on the cards");
    const small = await page.locator(".tnode .tname").first().evaluate((el) => parseFloat(getComputedStyle(el).fontSize));
    // Text at 150 %: the cards are drawn at full size and grow with it, a row per folder.
    const cdp = await context.newCDPSession(page);
    await cdp.send("Page.setFontSizes", { fontSizes: { standard: 24, fixed: 24 } });
    await page.reload();
    await page.getByRole("radio", { name: "Arbre" }).click();
    await page.locator(".tnode").first().waitFor();
    await page.waitForTimeout(600);
    const large = await page.evaluate(() => [...document.querySelectorAll(".tnode")].map((el) => {
      const box = el.getBoundingClientRect();
      return { scale: box.width / el.offsetWidth, font: parseFloat(getComputedStyle(el.querySelector(".tname")).fontSize), inside: box.left >= 0 && box.right <= innerWidth, whole: el.scrollHeight <= el.clientHeight + 1, top: box.top };
    }));
    ok(large.length > 0 && large.every((card) => Math.abs(card.scale - 1) < 0.01 && card.font > small * 1.3), `large text is large on the cards of a phone: ${JSON.stringify(large[0])}`);
    ok(large.every((card) => card.inside && card.whole), `no card is cut with large text: ${large.filter((card) => !card.inside || !card.whole).length}`);
    ok(new Set(large.map((card) => Math.round(card.top))).size === large.length, "the phone diagram stacks one folder per row");
    await shot(page, "390-large-tree-diagram");
    // The Plan reaches every folder of the deepest branch, unfolded, with large text.
    await page.evaluate(() => localStorage.setItem("scribe.tree.collapsed", "[]"));
    await page.reload();
    await page.locator(".prow").first().waitFor();
    const rows = await page.evaluate(() => [...document.querySelectorAll(".prow")].map((row) => {
      const menu = row.querySelector(".suffix button").getBoundingClientRect();
      return { id: row.dataset.id, level: Number(row.getAttribute("aria-level")), usable: menu.right <= innerWidth && menu.width >= 43 && row.querySelector(".body").getBoundingClientRect().width >= 60 };
    }));
    ok(rows.length === FOLDERS.length && rows.some((row) => row.level === 6), `every folder has its row: ${rows.length} of ${FOLDERS.length}`);
    ok(rows.every((row) => row.usable), `every row keeps its name and menu on screen: ${rows.filter((row) => !row.usable).map((row) => row.id).slice(0, 4)}`);
    const last = page.locator(".prow").last();
    await last.scrollIntoViewIfNeeded();
    ok(await last.locator(".suffix button").isVisible(), "the last folder can be scrolled to");
    await context.close();
  });

  // ---- mode, roles, disposable bots and budgets (fixture: the server does not serve them yet) ------------------
  await section("fixture features", async () => {
    const { context, page } = await open(browser, 1440, 900, "light", "#/tree?fixture=55");
    await page.locator(".tnode").first().waitFor();
    await page.locator('.tnode:not(.worker)').first().focus();
    ok(!(await page.locator(".tv-root").textContent()).match(/\b(null|undefined|NaN)\b/), "no stray null, undefined or NaN is drawn");
    ok(await page.locator(".tnode .mode.solid").count() > 0 && await page.locator(".tnode .mode.faded").count() > 0, "an explicit mode is solid and a default one is faded");
    ok((await page.locator(".tnode .mode").first().textContent()).trim().length > 0, "the mode badge has text");
    ok(await page.locator(".tnode .rolebadge.solid").count() > 0, "roles show as badges with text");
    await page.locator("select[aria-label=Rôles]").selectOption("developer");
    ok(await page.locator(".tnode.hit").count() > 0, "the roles filter marks the matching folders");
    ok((await page.locator(".tv-found").textContent()).includes("Developer"), "the filter says how many folders match");
    await page.locator("select[aria-label=Rôles]").selectOption("");
    ok(await page.locator(".tnode.worker").count() > 0, "disposable bots are dotted children of their creator");
    ok(await page.locator(".tv-edges path.wk").getAttribute("d") !== "", "a dotted line joins them");
    ok((await page.locator(".tnode.worker").first().textContent()).includes("Voir l’échange"), "a worker node links to its transcript");
    const before = await page.locator(".tnode.worker").count();
    await page.locator(".tnode.worker .tnm:not([disabled])").first().click();
    await page.locator(".toast", { hasText: "Arrêt demandé" }).waitFor();
    await page.waitForFunction((n) => document.querySelectorAll(".tnode.worker").length < n, before);
    ok(true, "stopping a worker removes it from the tree");
    ok(await page.locator(".tn-budget .bar").count() > 0 && (await page.locator(".tn-budget .bt").first().textContent()).includes("€"), "nodes show a budget bar with its text");
    await page.getByRole("switch", { name: "Colorer selon le budget" }).click();
    ok(await page.locator(".tnode[class*=use-]").count() > 0, "the budget overlay tints the nodes");
    await shot(page, "1440-light-tree-fixture-overlay");
    // the dialog: mode, roles, and what changes for the branch
    const root = await page.locator(".tnode:not(.worker)").first().getAttribute("data-id");
    await page.locator(`.tnode[data-id="${root}"]`).focus();
    await page.keyboard.press("a");
    const dialog = page.locator(".dialog");
    await dialog.waitFor();
    ok(await dialog.locator("select").nth(2).locator("option").count() === 4, "the dialog offers the default and the three modes");
    ok((await dialog.textContent()).includes("n’exécute pas") && (await dialog.textContent()).includes("fait le travail"), "each mode is explained in one line");
    await dialog.getByLabel("Reviewer").check();
    ok((await dialog.locator(".tv-preview").textContent()).includes("rôles"), "choosing a role updates what will change");
    await shot(page, "1440-light-assign-roles");
    await dialog.getByRole("button", { name: "Appliquer" }).click();
    await page.locator(".toast", { hasText: "utilise maintenant" }).waitFor();
    // the budget dialog of a manager node with its preview
    await page.locator(".tv-tools button").nth(2).click();
    await page.locator(`.tnode[data-id="${root}"] button[aria-haspopup=menu]`).click();
    await page.getByRole("menuitem", { name: /Budget des sous-dossiers/ }).click();
    const bd = page.locator(".dialog");
    await bd.waitFor();
    const inputs = bd.locator("input[type=number]");
    const n = await inputs.count();
    ok(n >= 2, "the budget dialog lists the children with a share each");
    const first = Number(await inputs.nth(0).inputValue());
    await inputs.nth(0).fill(String(first + 20));
    await inputs.nth(1).fill(String(Math.max(0, Number(await inputs.nth(1).inputValue()) - 20)));
    ok((await bd.locator(".tv-bpreview").textContent()).includes("+20 %"), "the preview names the move");
    await shot(page, "1440-light-budget-dialog");
    await page.keyboard.press("Escape");
    await page.getByRole("radio", { name: "Plan" }).click();
    ok(await page.locator(".prow.worker").count() > 0 && await page.locator(".prow .pbudget").count() > 0 && await page.locator(".prow .rolebadge").count() > 0, "the plan shows workers, budgets and role badges too");
    await shot(page, "1440-light-plan-fixture");
    await context.close();
  });

  // ---- big data: virtualisation and speed -------------------------------------------------------------------
  await section("virtual", async () => {
    const { context, page } = await open(browser, 1440, 900, "light", "#/tree?fixture=400");
    await page.locator(".tnode").first().waitFor();
    const count = await page.locator(".tnode").count();
    ok(count > 0 && count < 120, `only the visible nodes are in the DOM: ${count}`);
    const t0 = Date.now();
    for (let at = 0; at < 20; at += 1) {
      await page.mouse.move(700, 450);
      await page.mouse.wheel(0, at % 2 ? 120 : -120);
    }
    await page.waitForTimeout(100);
    ok(Date.now() - t0 < 4000, "wheel zoom stays fast with 400 folders");
    await page.getByRole("button", { name: "Tout voir" }).click();
    await shot(page, "1440-light-tree-400");
    await context.close();
  });

  // ---- phone: the Plan is the default -------------------------------------------------------------------------
  await section("phone", async () => {
    const { context, page } = await open(browser, 390, 844, "light", "#/tree");
    await page.locator(".prow").first().waitFor();
    ok(await page.locator(".tv").isHidden(), "the plan is the phone default");
    const target = await page.locator(".prow .btn").first().boundingBox();
    ok(target.width >= 43 && target.height >= 43, `touch targets are 44 px: ${target.width}x${target.height}`);
    await shot(page, "390-light-tree-plan");
    ok(await page.locator(".tv-pal").isHidden(), "the assistants are folded on a phone");
    const bar = await page.locator(".tv-bar").boundingBox();
    ok(bar.height <= 140, `the folded toolbar is compact: ${bar.height}px`);
    await page.locator(".tv-optbtn").click();
    await page.locator('.pal[data-as="claude-main"]').click();
    await page.locator(".tv-pick").waitFor();
    await shot(page, "390-light-pick");
    await context.close();
  });

  // ---- Veilleur ------------------------------------------------------------------------------------------------
  await section("veilleur", async () => {
    // The autonomy routes are served: the screen shows live data, so the goals are made here.
    for (const text of ["Keep the garden watered", "Prepare the winter work", "Review the household budget"]) {
      ok((await api("autonomy/goals", "POST", { text })).status < 300, `goal created: ${text}`);
    }
    const { context, page } = await open(browser, 1440, 900, "light", "#/veilleur");
    await page.locator(".vl-heart").waitFor();
    ok((await page.locator(".vl-heart").textContent()).includes("en file"), "the status strip shows the queue");
    // The autonomy loop is off on the test server: the screen must not claim to be active.
    ok((await page.locator(".vl-heart").textContent()).includes("Pas démarré"), "an engine that never ran is not shown as active");
    ok(await page.locator(".vl-banners .banner", { hasText: "jamais tourné" }).count() === 1, "and the screen says why nothing starts");
    ok(await page.locator('.vl-banners .banner a[href$="bots-autonomy.md"]').count() === 1, "with a link to the guide that switches it on");
    ok(await page.locator(".vl-goal").count() >= 3, "goals are listed");
    // Live goals have no tasks yet: the row says so instead of a progress bar (the fixture had one).
    ok((await page.locator(".vl-goal", { hasText: "Pas encore de tâches" }).count()) >= 3, "goals without a plan say so");
    await page.getByRole("switch", { name: "Tout mettre en pause" }).click();
    await page.locator(".banner", { hasText: "Tout est en pause" }).waitFor();
    ok(true, "pausing shows the banner");
    await page.getByRole("button", { name: "Reprendre" }).click();
    await page.waitForFunction(() => !document.querySelector(".vl-banners").textContent.includes("Tout est en pause"));
    // hostile data: a very long sentence must wrap, never overflow
    await page.locator(".vl-add input").fill(`Hostile text: ${"and keep every promise made to the family ".repeat(10)}`.slice(0, 450));
    await page.getByRole("button", { name: "Ajouter" }).click();
    await page.locator(".vl-goal", { hasText: "keep every promise" }).waitFor();
    ok(!(await measure(page)).scrollOverflow && (await page.evaluate(() => document.querySelector(".vl-panel-body").scrollWidth <= document.querySelector(".vl-panel-body").clientWidth)), "a 450-character goal wraps inside the panel");
    await page.locator(".vl-add input").fill("Plan the winter work");
    await page.getByRole("button", { name: "Ajouter" }).click();
    await page.locator(".vl-goal", { hasText: "Plan the winter work" }).waitFor();
    await shot(page, "1440-light-veilleur");
    await page.getByRole("tab", { name: "Rythme" }).click();
    await page.locator(".vl-limit").first().waitFor();
    ok(await page.locator(".vl-limit").count() === 2, "the pace tab shows the daily cap and the weekly quota");
    ok((await page.locator(".vl-limit", { hasText: "€" }).count()) === 2 && (await page.locator(".vl-limit", { hasText: "Aucun plafond n’est fixé." }).count()) === 2, "both caps show their unit and that none is set");
    ok((await page.locator(".vl-limit input").evaluateAll((inputs) => inputs.filter((i) => i.value === "" && !i.placeholder).length)) === 2, "an unset cap says so once, in a sentence, not again inside its empty field");
    await shot(page, "1440-light-veilleur-pace");
    // the chat of the Veilleur talks to the general folder over the socket
    await page.getByRole("tab", { name: "Objectifs" }).click();
    await page.locator(".vl-chat textarea").fill("table");
    await page.keyboard.press("Enter");
    await page.locator(".vl-msg.bot").first().waitFor({ timeout: 8000 });
    ok(true, "the chat answers");
    await context.close();
    const phone = await open(browser, 390, 844, "light", "#/veilleur");
    await phone.page.locator(".vl-layout").waitFor();
    ok(await phone.page.getByRole("tab", { name: "Discussion" }).isVisible(), "narrow screens get a Chat tab");
    await phone.page.getByRole("tab", { name: "Discussion" }).click();
    await phone.page.locator(".vl-chat textarea").waitFor();
    ok(await phone.page.locator(".vl-chat textarea").evaluate((el) => el.scrollHeight <= el.clientHeight + 1), "the input hint is whole on a phone");
    await shot(phone.page, "390-light-veilleur-chat");
    await phone.context.close();
  });

  // ---- accessibility with axe-core ----------------------------------------------------------------------------------
  {
    let axeSource = null;
    try {
      axeSource = process.env.AXE_PATH ? readFileSync(process.env.AXE_PATH, "utf8") : await (await fetch("https://cdnjs.cloudflare.com/ajax/libs/axe-core/4.10.2/axe.min.js")).text();
    } catch {
      console.log("axe-core unavailable (offline): accessibility scan skipped");
    }
    if (axeSource && !only) {
      for (const [width, height, scheme] of [[1440, 900, "light"], [1440, 900, "dark"], [390, 844, "light"]]) {
        const context = await browser.newContext({ viewport: { width, height }, colorScheme: scheme, bypassCSP: true });
        const page = await context.newPage();
        await page.goto(`${url}/#token=${SECRET}`);
        await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
        for (const route of ["#/tree", "#/tree?fixture=55", "#/veilleur", "#/veilleur/pace"]) {
          await page.goto(`${url}/${route}`);
          await page.waitForTimeout(400);
          await page.addScriptTag({ content: axeSource });
          // The nodes of the diagram are scaled by the zoom: their small targets have an equivalent in the Plan
          // (44 px targets), so the target size rule is checked everywhere except inside the zoomed canvas.
          const result = await page.evaluate(async () => {
            const tags = { runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"] } };
            const all = await axe.run(document, { ...tags, rules: { "target-size": { enabled: false } } });
            const sizes = await axe.run({ exclude: [[".tv-canvas"]] }, { runOnly: { type: "rule", values: ["target-size"] } });
            return { violations: [...all.violations, ...sizes.violations] };
          });
          const bad = result.violations.filter((v) => ["critical", "serious"].includes(v.impact));
          ok(bad.length === 0, `axe ${width}x${height} ${scheme} ${route}: ${bad.map((v) => `${v.id}(${v.nodes.length}: ${v.nodes[0]?.target})`).join(", ")}`);
        }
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
