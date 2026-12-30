// SPDX-License-Identifier: AGPL-3.0-only
// End-to-end check of the configuration screens of the Scribe 2 interface on a throwaway instance
// (local single-user mode, invented data): first-run screens, the Config tab with inheritance, MCP
// grants, task source and danger zone, the Connections page and its add flows, Settings, the
// harness screen (install plan with fingerprints, import of a previous tool's keys), no overflow at
// four widths, and axe-core when it can be loaded.
//
//   node config.mjs ../../target/debug/scribe      (SHOTS=<dir> keeps screenshots; AXE_PATH=<axe.min.js>)
import { spawn, execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync, readdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { createRequire } from "node:module";
import { createHash, randomBytes } from "node:crypto";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/scribe");
const fake = join(dirname(binary), "scribe-fake-mcp");
const port = Number(process.env.E2E_PORT || 18841);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const SECRET = randomBytes(18).toString("hex");
const dir = mkdtempSync(join(tmpdir(), "scribe-ui-config-"));
const vault = join(dir, "legacy-store");
const providers = join(dir, "providers");
mkdirSync(vault);
mkdirSync(providers);
mkdirSync(join(dir, "harnesses"));
const FAKE_KEY = "e2e-fake-key-" + randomBytes(6).toString("hex");
writeFileSync(join(vault, "keys.env"), `OPENCODE_API_KEY=${FAKE_KEY}\nMISTRAL_API_KEY=mistral-${FAKE_KEY}\nCLOUDFLARE_API_TOKEN=cf-${FAKE_KEY}\n`);
const env = {
  ...process.env,
  ARCULA_DB: join(dir, "arcula.db"),
  ARCULA_DATA_DIR: dir,
  ARCULA_BOTS: "1",
  ARCULA_BOTS_AUTH: "local",
  ARCULA_BOTS_LOCAL_TOKEN: SECRET,
  ARCULA_BOTS_LOCAL_ACCOUNT: "essai",
  ARCULA_BOTS_GENERAL_SPACE: "assistants",
  ARCULA_BOTS_PROVIDERS_HOME: providers,
  ARCULA_BOTS_HARNESS_HOME: join(dir, "harnesses"),
  ARCULA_BOTS_LEGACY_VAULT: vault,
};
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
  const response = await fetch(`${url}/mcp`, { method: "POST", headers: { authorization: `Bearer ${key}`, "content-type": "application/json" }, body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } }) });
  const { result } = await response.json();
  if (result.isError) throw new Error(`${name}: ${result.content[0].text}`);
}
async function api(method, path, body) {
  const response = await fetch(`${url}/api/bots/v1/${path}`, { method, headers: { authorization: `Bearer ${SECRET}`, "content-type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await response.text();
  return { status: response.status, json: text ? JSON.parse(text) : null };
}
async function section(name, fn) {
  try {
    await fn();
  } catch (error) {
    failures.push(`${name} section stopped: ${String(error.message).split("\n").slice(0, 3).join(" ")}`);
  }
}

const LONG = "A folder whose name is deliberately very very long to check the truncation in the chip, the rows and the breadcrumb of the Config tab, and then some more words to be sure";
const FOLDERS = [["assistants", "Assistants"], ["roles", "Rôles", "assistants"], ["developer", "Développeur", "roles"], ["reviewer", "Relecteur", "roles"],
  ["dev", "Development"], ["dev-app", "Application", "dev"], ["dev-lib", "Library", "dev-app"], ["house", "Household"], ["long", LONG],
  ...Array.from({ length: 55 }, (_, at) => [`bulk-${at}`, `Bulk ${at}`, "house"])];
for (const [name, label, parent] of FOLDERS) await tool("space_create", { name, label, ...(parent ? { parent } : {}) });

const SIZES = [[1440, 900], [1280, 800], [390, 844], [360, 800]];
const ROUTES = ["#/f/dev-lib/config", `#/f/long/config`, "#/connections", "#/roles", "#/settings", "#/settings/harnesses", "#/onboarding/1", "#/onboarding/2", "#/onboarding/3", "#/onboarding/4"];
async function measure(page) {
  return page.evaluate(() => {
    const vw = innerWidth;
    const overflowing = [...document.querySelectorAll("body *")].filter((el) => {
      const box = el.getBoundingClientRect();
      if (!box.width || box.right <= vw + 1) return false;
      if (el.closest(".tooltip,.toasts,.scrim,.popover,.tabs,.conn-edges")) return false;
      return getComputedStyle(el).position !== "fixed" && getComputedStyle(el).visibility !== "hidden";
    }).map((el) => `${el.tagName.toLowerCase()}.${String(el.className).slice(0, 24)}`);
    // A switch draws 26 px and reaches 44 px with its hit area (components.css), so it is not measured here.
    const small = [...document.querySelectorAll("button:not(.switch), a.btn, select, input:not([type=hidden]), [role=radio]")].filter((el) => {
      const box = el.getBoundingClientRect();
      return box.width && getComputedStyle(el).visibility !== "hidden" && matchMedia("(pointer: coarse)").matches && (box.height < 43 || box.width < 43);
    }).map((el) => `${el.tagName.toLowerCase()}.${String(el.className).slice(0, 20)}:${Math.round(el.getBoundingClientRect().width)}x${Math.round(el.getBoundingClientRect().height)}`);
    return { scrollOverflow: document.documentElement.scrollWidth > vw, overflowing: overflowing.slice(0, 3), small };
  });
}

let browser;
try {
  if (shots) mkdirSync(shots, { recursive: true });
  browser = await chromium.launch({ headless: true });
  const newPage = async (width = 1440, height = 900, scheme = "light", extra = {}) => {
    const context = await browser.newContext({ viewport: { width, height }, colorScheme: scheme, locale: "fr-FR", ...extra });
    const page = await context.newPage();
    page.errors = [];
    page.on("pageerror", (error) => page.errors.push(error.message));
    page.on("console", (message) => message.type() === "error" && !/Failed to load resource/.test(message.text()) && page.errors.push(message.text()));
    await page.goto(`${url}/#token=${SECRET}`);
    return page;
  };
  const shoot = async (page, name) => shots && page.screenshot({ path: join(shots, `${name}.png`) });

  // ---- first run: no harness configured -> the onboarding screens, no sidebar ----------------------
  await section("onboarding", async () => {
    const page = await newPage();
    await page.waitForURL(/#\/onboarding\/1/);
    ok(await page.locator(".sidebar").isHidden(), "no sidebar during onboarding");
    ok((await page.locator("h1").innerText()).includes("Bienvenue"), "welcome screen");
    ok(await page.getByRole("button", { name: "Passer" }).isVisible(), "Skip on step 1");
    await shoot(page, "onboarding-1-light");
    await page.getByRole("button", { name: "Continuer" }).click();
    await page.waitForURL(/#\/onboarding\/2/);
    await page.locator("h1:has-text('Choisir un assistant')").waitFor();
    ok((await page.locator("h1").innerText()).includes("Choisir un assistant"), "choose an assistant screen");
    ok(!(await page.locator("body").innerText()).match(/clé d'API\s*\n.*OPENCODE/), "no key detail on the first screen");
    ok(await page.locator("details.onb-advanced").count() === 1 && !(await page.locator("details.onb-advanced").evaluate((d) => d.open)), "engine and key details sit behind an advanced section");
    ok(await page.getByRole("button", { name: "Passer" }).isVisible(), "Skip on step 2");
    ok(await page.locator(".onb-advanced > summary").evaluate((el) => getComputedStyle(el, "::before").borderRightStyle === "solid"), "the advanced section shows that it opens");
    await shoot(page, "onboarding-2-light");
    await page.getByRole("radio", { name: /Claude Code/ }).click();
    ok(await page.getByRole("button", { name: "Continuer" }).isDisabled(), "Continue waits until the chosen assistant is prepared");
    await page.getByRole("radio", { name: /Assistant de démonstration/ }).click();
    await page.getByRole("button", { name: "Continuer" }).click();
    await page.waitForURL(/#\/onboarding\/3/);
    ok(await page.getByRole("button", { name: "Passer" }).isVisible(), "Skip on step 3");
    await page.locator(".onb-body select").waitFor();
    ok((await page.locator(".onb-body select").inputValue()) === "", "step 3 chooses no folder for the person");
    ok((await page.locator(".onb-body input, .onb-body [role=radio]").count()) === 0, "step 3 asks for no folder name or icon: nothing here creates one");
    ok((await page.locator(".onb-create").innerText()).includes("ne crée pas encore de dossier"), "step 3 says it cannot create a folder");
    await shoot(page, "onboarding-3-light");
    await page.getByRole("button", { name: "Passer" }).click();
    await page.waitForURL(/#\/onboarding\/4/);
    await page.getByRole("button", { name: "Passer" }).click();
    await page.waitForFunction(() => !location.hash.startsWith("#/onboarding"));
    await page.locator(".sidebar").waitFor({ state: "visible" });
    ok(true, "the sidebar is back after onboarding");
    await page.reload();
    await page.waitForTimeout(400);
    ok(!page.url().includes("onboarding"), "the first-run screens do not come back once seen");
    ok(page.errors.length === 0, `onboarding errors ${page.errors.slice(0, 2).join(" | ")}`);
    await page.context().close();
    const other = await newPage();
    await other.goto(`${url}/#/onboarding/3`);
    await other.getByRole("button", { name: "Quitter et connecter un assistant" }).click();
    await other.locator(".dialog", { hasText: "Ajouter un client" }).waitFor();
    ok(other.url().includes("#/connections"), "step 3 leads to the way that can create a folder");
    await other.context().close();
  });

  // ---- data: an account, a setup bound to the root of the development branch ----------------------------
  const scope = createHash("sha256").update("essai").digest().subarray(0, 6).toString("hex");
  await api("POST", "harness/accounts/api-key", { id: "perso", label: "Key account", kind: "pi", provider: "opencode-go", key: "fake-key-123456789" });
  await api("POST", "providers", { id: "pi-go", kind: "pi", label: "pi and key", credential_ref: `accounts/${scope}/perso`, default_model: "opencode-go/glm-5", effort: "high" });
  await api("PUT", "harness/folders/dev", { provider: "pi-go", model: "opencode-go/glm-5", effort: "high" });

  // ---- the Config tab ----------------------------------------------------------------------------------------
  await section("config", async () => {
    const page = await newPage();
    await page.goto(`${url}/#/f/dev-lib/config`);
    await page.locator(".cfg-root .group").first().waitFor();
    const text = await page.locator(".cfg-root").innerText();
    for (const word of ["Moteur", "Serveurs MCP", "Navigateur", "Tâches", "Budget", "Zone de danger", "Icône du dossier"]) ok(text.includes(word), `Config shows ${word}`);
    ok(!text.includes("Dépôt de code"), "code options are hidden for a folder with no repository");
    const inherited = page.locator('.cfg-row[data-state="inherited"]');
    ok((await inherited.count()) >= 3, "harness, model and effort show as inherited");
    ok((await inherited.first().innerText()).includes("hérité de Development"), "the source folder is named");
    // mode: by tree position, replaceable, not inherited as a value
    const roleRow = page.locator('.cfg-row:has-text("Mode")');
    ok((await roleRow.innerText()).includes("par défaut : dossier feuille"), "a leaf folder is hybrid by default");
    await roleRow.getByRole("button", { name: /Remplacer ici/ }).click();
    await page.waitForTimeout(400);
    const modeOf = async (space) => (await api("GET", "autonomy/modes")).json.modes.find((m) => m.space === space);
    ok((await modeOf("dev-lib")).explicit === "hybrid", "Override here writes the mode on the server (the store of the engine)");
    await page.locator('.cfg-row:has-text("Mode")').locator("select").selectOption("plan");
    await page.waitForTimeout(400);
    ok((await modeOf("dev-lib")).explicit === "plan", "changing the mode is written, not kept in the browser");
    ok((await api("GET", "spaces/dev-lib/laws")).json.prompt.mode === "plan", "the prompt states the mode the engine enforces");
    await page.reload();
    await page.locator('.cfg-row:has-text("Mode")').waitFor();
    ok((await page.locator('.cfg-row:has-text("Mode") select').inputValue()) === "plan", "the mode is still there after a reload");
    await page.locator('.cfg-row:has-text("Mode")').getByRole("button", { name: "Revenir au défaut" }).click();
    await page.waitForTimeout(400);
    ok((await modeOf("dev-lib")).explicit === null, "back to the default clears it on the server");
    // override, then back to inherited
    await page.locator('.cfg-row:has-text("Modèle")').getByRole("button", { name: /Remplacer ici/ }).click();
    await page.waitForFunction(() => document.querySelector('.cfg-row:has(.rt)')?.textContent !== null);
    await page.waitForTimeout(500);
    let folders = (await api("GET", "harness/folders")).json.folders;
    ok(folders.find((f) => f.id === "dev-lib").own.model === "opencode-go/glm-5", "Override here writes the model on this folder");
    await page.locator('.cfg-row:has-text("Modèle")').getByRole("button", { name: /Revenir à l'héritage/ }).click();
    await page.waitForTimeout(500);
    folders = (await api("GET", "harness/folders")).json.folders;
    ok(folders.find((f) => f.id === "dev-lib").own.model === null, "Back to inherited clears it");
    ok((await page.locator('.cfg-row[data-state="inherited"]').count()) >= 3, "the rows show the inheritance again");
    // the reach of a value is shown where it is set
    await page.goto(`${url}/#/f/dev/config`);
    await page.locator(".cfg-reach").first().waitFor();
    ok((await page.locator(".cfg-reach").first().innerText()).match(/Suivi par \d+ dossier/), "a value says how many folders below follow it");
    ok((await page.locator('.cfg-row:has-text("Mode")').innerText()).includes("planificateur") || (await page.locator('.cfg-row:has-text("Mode")').innerText()).includes("Planificateur"), "a root folder plans by default");

    // MCP: a real server through the registry, granted to the root of the branch, narrowed below
    const created = await api("POST", "mcp-servers", { name: "fake", type: "stdio", command: fake, args: [] });
    ok(created.status === 201, `fake MCP server created (${created.status})`);
    const id = created.json.id;
    await api("POST", `mcp-servers/${id}/test`, {});
    await api("PUT", `mcp-servers/${id}/grants/dev`, { tools: null });
    await page.goto(`${url}/#/f/dev-lib/config`);
    const mcpRow = page.locator(`[data-server="${id}"]`);
    await mcpRow.waitFor();
    ok((await mcpRow.innerText()).includes("accordé par Development"), "MCP access shows where it comes from");
    ok((await mcpRow.getByRole("switch").getAttribute("aria-checked")) === "true", "the switch is on when access is inherited");
    await mcpRow.getByRole("switch").click();
    await page.waitForTimeout(600);
    let grants = (await api("GET", `mcp-servers/${id}/grants`)).json;
    ok(!(grants.effective["dev-lib"] || []).length, "switching off narrows the access of this folder");
    ok((grants.effective["dev-app"] || []).length > 0, "a sibling branch keeps its access");
    await page.locator(`[data-server="${id}"]`).getByRole("switch").click();
    await page.waitForTimeout(600);
    grants = (await api("GET", `mcp-servers/${id}/grants`)).json;
    ok((grants.effective["dev-lib"] || []).length > 0, "switching on goes back to the inherited access");

    // tasks: link a repository, it is written on the server
    await page.getByRole("button", { name: /Lier un dépôt|^Lier un dépôt$/ }).first().click().catch(async () => page.locator('text=Lier un dépôt').first().click());
    await page.getByRole("textbox", { name: "Dépôt" }).fill("not a repo");
    await page.getByRole("button", { name: "Lier", exact: true }).click();
    ok(await page.locator(".dialog .err").isVisible(), "a wrong repository is refused with a sentence");
    await page.getByRole("textbox", { name: "Dépôt" }).fill("example-owner/example-repo");
    await page.getByRole("button", { name: "Lier", exact: true }).click();
    await page.waitForFunction(() => document.querySelector(".cfg-root")?.innerText.includes("example-owner/example-repo"));
    ok((await page.locator(".cfg-root").innerText()).includes("Dépôt de code"), "code options appear once a repository is linked");
    let todo = (await api("GET", "spaces/dev-lib/todo-source")).json;
    ok(todo.repo === "example-owner/example-repo" && todo.source === "git", `the repository and the git source are on the server (${JSON.stringify(todo)})`);
    await page.reload();
    await page.waitForFunction(() => document.querySelector(".cfg-root")?.innerText.includes("example-owner/example-repo"));
    ok(!(await page.locator('option[value="git"]').isDisabled()), "git tickets are a possible task source, after a reload too");
    ok((await page.locator('.cfg-row:has-text("Source des tâches") select').inputValue()) === "git", "the task source read back is git");
    await page.locator('.cfg-row:has-text("Source des tâches") select').selectOption("none");
    await page.waitForTimeout(500);
    todo = (await api("GET", "spaces/dev-lib/todo-source")).json;
    ok(todo.source === "none" && todo.repo === "example-owner/example-repo", "changing the source is written and keeps the repository");
    const soonOn = async (title) => (await page.locator(".group", { has: page.locator(`h3:text-is("${title}")`) }).first().locator("header").innerText()).includes("Pas encore appliqué");
    ok(!(await soonOn("Tâches")) && !(await soonOn("Mode du bot")) && !(await soonOn("Rôles")), "task source, mode and roles are not Soon");
    ok((await soonOn("Budget")) && (await soonOn("Dépôt de code")), "budget and the branch/write options are still kept in this browser");
    ok(await page.evaluate(() => [...document.querySelectorAll(".cfg-root .row .rs")].every((el) => el.scrollHeight <= el.clientHeight + 1)), "no explanation of the config tab is cut");
    await page.getByRole("button", { name: /Délier|Retirer le lien|Dissocier/ }).first().click().catch(() => {});
    await page.waitForTimeout(500);
    todo = (await api("GET", "spaces/dev-lib/todo-source")).json;
    ok(todo.repo === null, `unlinking clears the repository on the server (${JSON.stringify(todo)})`);
    await shoot(page, "config-1440-light");

    // icon picker
    await page.getByRole("button", { name: /Icône du dossier/ }).click();
    ok((await page.locator(".dialog .cfg-icon").count()) === 28, "28 icons in the picker");
    ok((await page.locator(".dialog .cfg-color").count()) === 6, "six colours in the picker");
    await page.getByRole("radio", { name: "Clé" }).click();
    await page.getByRole("button", { name: "Choisir" }).click();
    await page.waitForTimeout(300);

    // danger zone: nothing here retires a folder, so nothing is asked and the existing way is linked
    ok((await page.getByRole("button", { name: /Retirer/ }).count()) === 0, "no retire form is offered");
    ok((await page.getByRole("link", { name: "Ouvrir l'explorateur" }).getAttribute("href")) === "/app/explorer/dev-lib/fichiers", "a folder inside another one points to the file explorer");
    await page.goto(`${url}/#/f/house/config`);
    const assistant = page.getByRole("link", { name: "Connecter un assistant" });
    await assistant.waitFor();
    ok((await assistant.getAttribute("href")) === "#/connections?add=client", "a top folder points to a connected assistant");
    ok(page.errors.length === 0, `config errors ${page.errors.slice(0, 2).join(" | ")}`);
    await page.context().close();
  });

  // ---- Connections ---------------------------------------------------------------------------------------------
  await section("connections", async () => {
    const page = await newPage();
    await page.goto(`${url}/#/connections`);
    await page.locator(".conn-node").first().waitFor();
    ok((await page.locator("section.conn-col ul").count()) === 2, "the map is two real lists");
    ok((await page.locator(".conn-col.sources .conn-node").count()) >= 3, "storage, the account and the browser are on the left");
    ok((await page.locator(".conn-col.clients .conn-node").count()) >= 1, "the key is on the right");
    ok((await page.locator(".conn-node .status .dot").count()) === (await page.locator(".conn-node").count()), "every node has a status dot and a word");
    await shoot(page, "connections-1440-light");
    // A status word says what was checked: nothing is only "connected".
    const words = (await page.locator(".conn-node .status").allInnerTexts()).map((w) => w.trim());
    ok(words.includes("Disponible") && !words.includes("Connecté"), `each status says what was checked: ${words.join(", ")}`);
    const linked = await page.locator('.conn-node[data-status="connected"], .conn-node[data-status="idle"], .conn-node[data-status="error"]').count();
    ok((await page.locator(".conn-edges .conn-edge").count()) === linked, "only what is in use has a line to Scribe");
    ok((await page.getByRole("button", { name: "Ajouter une source" }).count()) === 1 && (await page.getByRole("button", { name: "Ajouter un client" }).count()) === 1, "each add flow has one button");
    await page.getByRole("button", { name: "Navigateur, Navigateur, Bientôt" }).click();
    ok(/bientôt/i.test(await page.locator("#conn-detail").innerText()), "the browser node is a Soon state");

    // add a source: MCP with the fake server
    await page.getByRole("button", { name: "Ajouter une source" }).first().click();
    ok(await page.getByRole("radio", { name: /Navigateur/ }).isDisabled(), "the browser source is a disabled Soon choice");
    await page.getByRole("radio", { name: /^Serveur MCP/ }).click();
    await page.getByRole("button", { name: "Continuer" }).click();
    await page.getByLabel("Nom", { exact: true }).fill("second-fake");
    await page.getByLabel("Commande", { exact: true }).fill(fake);
    await page.getByRole("button", { name: "Tester la connexion" }).click();
    await page.locator(".conn-probe .banner").waitFor();
    ok((await page.locator(".conn-probe").innerText()).includes("outils trouvés"), "the Test step lists the tools");
    await page.getByRole("button", { name: "Continuer" }).click();
    const switches = page.locator(".dialog [role=switch]");
    ok((await switches.first().getAttribute("aria-checked")) === "true", "tools are all enabled by default");
    ok((await page.locator(".dialog").innerText()).includes("Demande d'abord"), "write tools are marked as asking first");
    const rootSwitches = await page.locator(".conn-roots [role=switch][aria-checked=true]").count();
    ok(rootSwitches === 0, "no folder is ticked by default");
    await shoot(page, "connections-add-source-light");
    await page.getByRole("button", { name: "Ajouter la source" }).click();
    await page.locator(".conn-node:has-text('second-fake')").waitFor();
    await page.locator(".conn-node:has-text('second-fake')").click();
    await page.locator(".conn-tools [role=switch]").first().waitFor();
    const list = (await api("GET", "mcp-servers")).json.servers.find((s) => s.name === "second-fake");
    const toolsNow = (await api("GET", `mcp-servers/${list.id}/tools`)).json.tools;
    ok(toolsNow.length > 0 && toolsNow.every((t) => t.enabled), "after adding, every tool is enabled");
    await page.locator(".conn-tools [role=switch]").first().click();
    await page.waitForTimeout(400);
    const after = (await api("GET", `mcp-servers/${list.id}/tools`)).json.tools;
    ok(after.filter((t) => !t.enabled).length === 1, "a per-tool switch writes through");
    await page.locator("#conn-detail").getByRole("button", { name: "Tester" }).click();
    await page.locator(".toast", { hasText: "outils trouvés" }).first().waitFor();
    ok(await page.locator(".toast", { hasText: "outils trouvés" }).first().isVisible(), "testing a server reports its tools");

    // add a client
    await page.getByRole("button", { name: "Ajouter un client" }).first().click();
    await page.getByRole("button", { name: "Continuer" }).click();
    ok((await page.locator(".conn-code").first().innerText()).startsWith("claude mcp add --transport http scribe "), "the Claude Code command is shown to copy");
    ok(await page.getByRole("button", { name: "Copier" }).first().isVisible(), "a Copy button");
    await page.getByRole("button", { name: "Plus tard" }).click();

    // revoke a key
    cli("key", "create", "essai", "--label", "to-revoke");
    await page.reload();
    await page.locator(".conn-node:has-text('to-revoke')").click();
    await page.getByRole("button", { name: "Révoquer l'accès" }).click();
    await page.locator(".dialog").getByRole("button", { name: "Révoquer l'accès" }).click();
    await page.waitForTimeout(600);
    ok((await page.locator(".conn-node:has-text('to-revoke')").innerText()).includes("Révoqué"), "a revoked key shows as revoked");
    ok(page.errors.length === 0, `connections errors ${page.errors.slice(0, 2).join(" | ")}`);
    await page.context().close();
  });

  // ---- Opening the Config tab is quiet: no request fails and nothing is logged as an error ------------------------------
  await section("console", async () => {
    for (const hash of ["#/f/dev-lib/config", "#/f/dev/config", "#/roles"]) {
      const page = await newPage();
      const bad = [];
      page.on("response", (response) => response.status() >= 400 && bad.push(`${response.status()} ${new URL(response.url()).pathname}`));
      page.on("console", (message) => message.type() === "error" && bad.push(`console: ${message.text().slice(0, 120)}`));
      await page.goto(`${url}/${hash}`);
      await page.locator(hash.includes("config") ? ".cfg-root .group" : ".roles-page .boxed, .roles-page").first().waitFor();
      await page.waitForTimeout(1500);
      ok(bad.length === 0, `${hash} opens with no 4xx/5xx and no console error (${bad.join(" | ")})`);
      await page.context().close();
    }
  });

  // ---- Roles: the library and the row of the Config tab ------------------------------------------------------------------
  await section("roles", async () => {
    const page = await newPage();
    await page.goto(`${url}/#/roles`);
    await page.locator(".roles-page .boxed").waitFor();
    const library = await page.locator(".roles-page").innerText();
    ok(library.includes("Développeur") && library.includes("Relecteur"), "the library lists the roles of the server");
    ok(!library.includes("Bientôt") && library.includes("ne pouvez pas encore"), "what the server cannot do is said plainly");
    ok((await page.getByRole("link", { name: "Nouveau rôle" }).count()) === 0, "no creation button for a route that does not exist");
    await api("POST", "roles/developer/skills", { name: "release", description: "Cut a release", procedure: "Tag, build, publish." });
    await page.reload();
    await page.locator(".roles-page .boxed").waitFor();
    await page.locator(".roles-page .boxed").getByText("Développeur", { exact: true }).click();
    await page.locator(".roles-card").first().waitFor();
    await page.locator("select").first().selectOption("exec");
    await page.getByRole("switch", { name: "Plafond : read" }).click();
    await page.getByRole("button", { name: "Enregistrer", exact: true }).click();
    await page.waitForTimeout(800);
    const library2 = (await api("GET", "roles")).json.roles.find((r) => r.name === "developer");
    ok(library2.mode === "exec" && JSON.stringify(library2.tool_ceiling) === '["read"]', `mode and ceiling of a role are written (${library2.mode} ${JSON.stringify(library2.tool_ceiling)})`);
    await page.goto(`${url}/#/roles/developer`);
    await page.locator(".roles-card").first().waitFor();
    ok((await page.locator("body").innerText()).includes("release"), "a skill added through the server is listed");
    await shoot(page, "roles-1440-light");
    // worn by a folder: written on the server, inherited by the folders below
    await page.goto(`${url}/#/f/dev/config`);
    const row = page.locator('.cfg-row:has-text("Rôles du bot")');
    await row.waitFor();
    await row.getByRole("button", { name: /Remplacer ici|Définir ici/ }).click();
    await page.locator('.cfg-row:has-text("Rôles du bot")').getByRole("switch", { name: "Porter le rôle Développeur" }).click();
    await page.locator(".roles-preview").first().waitFor();
    ok((await page.locator(".roles-preview").first().innerText()).includes("Ajoute : lois 0"), "a role shows what it adds");
    ok((await api("GET", "spaces/dev/roles")).json.own?.includes("developer"), "the role worn is written on the server");
    await page.goto(`${url}/#/f/dev-lib/config`);
    await page.locator('.cfg-row:has-text("Rôles du bot")').waitFor();
    ok((await page.locator('.cfg-row:has-text("Rôles du bot")').innerText()).includes("Développeur"), "a folder below inherits the role, after a reload");
    ok(page.errors.length === 0, `roles errors ${page.errors.slice(0, 2).join(" | ")}`);
    await page.context().close();
  });

  // ---- Settings and the harness screen -------------------------------------------------------------------------
  await section("settings", async () => {
    const page = await newPage();
    await page.goto(`${url}/#/settings`);
    await page.locator(".page .group").first().waitFor();
    const text = await page.locator(".page").innerText();
    for (const word of ["Apparence", "Langue", "Densité", "Programmes de bot et comptes", "Raccourcis clavier", "Compte et sessions", "Données", "À propos"]) ok(text.includes(word), `Settings shows ${word}`);
    ok(!text.includes("Exporter"), "no export row that leads to a page without an export");
    await page.getByRole("radio", { name: "Compacte" }).click();
    ok((await page.evaluate(() => document.documentElement.dataset.density)) === "compact", "density applies at once");
    await page.getByRole("radio", { name: "Confortable" }).click();
    await page.getByRole("radio", { name: "English" }).click();
    await page.waitForTimeout(300);
    ok((await page.locator(".page").innerText()).includes("Keyboard shortcuts"), "the language switch translates the page");
    await page.getByRole("radio", { name: "Français" }).click();
    await shoot(page, "settings-1440-light");
    await page.setViewportSize({ width: 390, height: 844 });
    await page.locator(".set-shortcuts").waitFor({ state: "hidden" });
    ok(true, "a phone lists no keyboard shortcuts");
    await page.setViewportSize({ width: 1440, height: 900 });

    await page.goto(`${url}/#/settings/harnesses`);
    await page.locator(".set-subhead").waitFor();
    ok((await page.locator(".page").innerText()).match(/Claude Code/), "the harness screen lists the harnesses");
    ok(!/harnais/i.test(await page.locator(".page").innerText()), "the harness screen uses plain words");
    ok((await page.locator(".set-subhead > .btn").innerText()).trim() === "", "the way back does not repeat the page title");
    await page.setViewportSize({ width: 390, height: 844 });
    await page.locator(".set-subhead").waitFor();
    ok(await page.locator(".set-subhead > .btn").isHidden(), "one way back on a phone");
    await page.locator(".back-btn").first().click();
    await page.locator(".set-shortcuts").waitFor({ state: "attached" });
    ok(page.url().endsWith("#/settings"), "the phone header goes back to Settings");
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${url}/#/settings/harnesses`);
    await page.locator(".set-subhead").waitFor();
    // install plan: fingerprints before the confirmation, nothing downloaded
    await page.getByRole("button", { name: /Installer Claude Code/ }).click();
    await page.locator(".set-hash").first().waitFor();
    ok((await page.locator(".dialog").innerText()).includes("sha512-"), "the plan shows fingerprints");
    ok(await page.locator(".dialog .btn.suggested").isDisabled(), "installing needs the confirmation");
    await shoot(page, "harness-install-light");
    await page.keyboard.press("Escape");

    // import from the previous tool
    await page.getByRole("button", { name: "Voir ce qui peut être importé" }).click();
    await page.locator(".set-legacy .boxed").waitFor();
    const legacy = await page.locator(".set-legacy").innerText();
    ok(!/harnais/i.test(legacy), "the import group uses plain words");
    ok(legacy.includes("OPENCODE_API_KEY") && legacy.includes("MISTRAL_API_KEY"), "key names are listed");
    ok(!legacy.includes("CLOUDFLARE") && !legacy.includes(FAKE_KEY), "other entries and values are never listed");
    await page.getByRole("button", { name: "Lancer l'import" }).click();
    await page.waitForFunction(() => document.querySelector(".set-legacy")?.textContent.includes("importée"));
    const auth = join(providers, "accounts", scope, "legacy-import", "auth.json");
    ok(existsSync(auth) && (statSync(auth).mode & 0o777) === 0o600, "keys are written write-only, mode 0600");
    ok(!(await page.content()).includes(FAKE_KEY), "no key value reaches the page");
    ok(!existsSync(join(providers, "accounts", scope, "legacy-import", "CLOUDFLARE")), "nothing else is imported");
    ok(JSON.parse(readFileSync(auth, "utf8"))["opencode-go"]?.key === FAKE_KEY, "the pi auth file has the provider entry");
    await shoot(page, "harness-legacy-light");
    ok(page.errors.length === 0, `settings errors ${page.errors.slice(0, 2).join(" | ")}`);
    await page.context().close();
  });

  // ---- the explanations in Config keep a readable column, whatever the text size ------------------------------
  await section("config text columns", async () => {
    for (const [width, height, px] of [[1440, 900, 16], [1440, 900, 24], [390, 844, 16], [390, 844, 24]]) {
      const page = await newPage(width, height);
      const cdp = await page.context().newCDPSession(page);
      await cdp.send("Page.setFontSizes", { fontSizes: { standard: px, fixed: px } });
      for (const [folder, href] of [["dev-lib", "/app/explorer/dev-lib/fichiers"], ["house", "#/connections?add=client"]]) {
        const tag = `${folder} at ${width} wide, ${px}px text`;
        await page.goto(`${url}/#/f/${folder}/config`);
        const link = page.locator(`.cfg-root li.row a.btn[href="${href}"]`);
        await link.waitFor();
        const layout = await link.evaluate((anchor) => {
          const row = anchor.closest("li.row");
          const box = (selector) => row.querySelector(selector).getBoundingClientRect();
          const narrow = [...document.querySelectorAll(".cfg-root .boxed > li.row")].filter((el) => {
            const body = el.querySelector(":scope > .body");
            return body && body.getBoundingClientRect().width < el.getBoundingClientRect().width * 0.4;
          }).map((el) => el.querySelector(".rt")?.textContent);
          return { text: box(".body").width, right: row.getBoundingClientRect().right - innerWidth, under: box(".suffix").top >= box(".body").bottom - 1, narrow };
        });
        ok(layout.text >= 200 && layout.right <= 1, `the retire explanation keeps a readable column, ${tag} (${Math.round(layout.text)}px)`);
        ok(layout.narrow.length === 0, `no row is squeezed beside its control, ${tag} ${JSON.stringify(layout.narrow)}`);
        if (width < 720 && px === 24) ok(layout.under, `the retire link goes under the explanation, ${tag}`);
        if (shots) await page.locator(".cfg-root li.row").filter({ has: page.locator(`a.btn[href="${href}"]`) }).screenshot({ path: join(shots, `danger-${folder}-${width}-${px}.png`) });
      }
      await page.context().close();
    }
  });

  // ---- the chat header names the engine the folder really runs on, as the Config tab does ---------------
  await section("header engine", async () => {
    // What `bots bootstrap` leaves on every folder: a `demo` row, which means "not set".
    const written = await api("POST", "spaces/dev-lib/binding", { provider: "demo" });
    ok(written.status === 200, `a demo row is written on the folder: ${written.status}`);
    // A broken engine keeps its warning on a phone too.
    for (const [width, height] of [[1440, 900], [390, 844]]) {
      const page = await newPage(width, height);
      await page.route("**/api/bots/v1/harness/overview", async (route) => {
        const response = await route.fetch();
        const json = await response.json();
        for (const row of json.providers) if (row.id === "pi-go") Object.assign(row, { executable_present: true, credentials_present: false });
        await route.fulfill({ response, json });
      });
      await page.goto(`${url}/#/f/dev-lib`);
      const chip = page.locator(".chat-pane .chip.engine-chip");
      await chip.waitFor();
      await page.locator(".chat-state .chat-fix").waitFor({ timeout: 5000 }).catch(() => {});
      ok((await chip.innerText()).trim().startsWith("pi-go · "), `the header names the inherited engine: ${await chip.innerText()}`);
      ok((await page.locator(".chat-state .chat-fix").count()) === 1, "the header state is that of the inherited engine, here without credentials");
      ok(!(await page.locator(".chat-pane > header").innerText()).includes("demo"), "no part of the header still says demo");
      ok(await page.locator(".chat-state .chat-fix").isVisible(), `the missing credentials are visible, ${width} wide`);
      ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `the header with a long engine name stays inside the screen, ${width} wide`);
      await shoot(page, `header-nocred-${width}`);
      await page.unrouteAll({ behavior: "ignoreErrors" });
      await page.context().close();
    }
  });

  // ---- a folder with no engine at all: the header says it, as the Config tab does, until one is linked --------
  await section("header without engine", async () => {
    for (const [lang, demo, unlinked] of [["fr", "Démo", "Aucun moteur relié · Corriger"], ["en", "Demo", "No engine linked · Fix"]]) {
      const page = await newPage();
      await page.evaluate((code) => localStorage.setItem("scribe.ui.lang", code), lang);
      await page.goto(`${url}/#/f/house`);
      await page.reload();
      const chip = page.locator(".chat-pane .chip.engine-chip");
      const state = page.locator(".chat-pane .chat-state");
      await state.locator(".chat-fix").waitFor({ timeout: 5000 }).catch(() => {});
      ok((await state.innerText()).trim() === unlinked, `${lang}: no engine, the state says so: ${await state.innerText()}`);
      ok((await state.locator(".dot.warn").count()) === 1, `${lang}: no engine, the dot is not green`);
      ok((await state.locator('a[href="#/settings/harnesses"]').count()) === 1, `${lang}: no engine, the state leads to the fix`);
      ok((await chip.innerText()).trim() === demo, `${lang}: no engine, the chip names the demo assistant: ${await chip.innerText()}`);
      // The server answers with its demo assistant, so the composer stays open.
      ok(await page.locator("#chat-input").isEnabled(), `${lang}: the demo assistant can be written to`);
      await page.context().close();
    }
    // Where the header is narrow (phone, laptop with the panel open), the warning and its fix stay on screen.
    for (const [width, height, px] of [[390, 844, 16], [390, 844, 24], [360, 800, 24], [1280, 800, 16], [1280, 800, 24]]) {
      const page = await newPage(width, height, "light", width < 500 ? { hasTouch: true, isMobile: true } : {});
      const cdp = await page.context().newCDPSession(page);
      await cdp.send("Page.setFontSizes", { fontSizes: { standard: px, fixed: px } });
      await page.goto(`${url}/#/f/house`);
      await page.reload();
      const tag = `${width} wide, ${px}px text`;
      const fix = page.locator(".chat-pane .chat-state .chat-fix");
      await fix.waitFor({ state: "attached", timeout: 5000 }).catch(() => {});
      ok(await fix.isVisible(), `no engine, the warning and its fix are visible, ${tag}`);
      ok(await page.locator(".chat-pane .chip.engine-chip").isVisible(), `no engine, the demo chip is visible, ${tag}`);
      const layout = await page.evaluate(() => {
        const head = document.querySelector(".chat-pane > header");
        const inside = (el) => { const b = el.getBoundingClientRect(); const h = head.getBoundingClientRect(); return b.width > 0 && b.left >= h.left - 1 && b.right <= h.right + 1; };
        const state = head.querySelector(".chat-state");
        return {
          all: [...head.querySelectorAll(".chat-state, .chat-fix, .engine-chip, .chip.rules, .crumbs")].every(inside),
          clipped: state.scrollWidth > state.clientWidth + 1,
          fix: head.querySelector(".chat-fix").getBoundingClientRect().height,
          folder: head.querySelector(".crumbs .c.last").getBoundingClientRect().width,
          gap: head.querySelector(".engine-chip").getBoundingClientRect().top - head.querySelector(".chip.rules").getBoundingClientRect().bottom,
        };
      });
      ok(layout.all && !layout.clipped, `no engine, nothing in the header is cut, ${tag} ${JSON.stringify(layout)}`);
      ok(layout.folder >= 60, `no engine, the folder keeps its name, ${tag} (${Math.round(layout.folder)}px)`);
      ok(layout.gap >= 3, `no engine, the two chips do not touch, ${tag} (${layout.gap}px)`);
      if (width < 500) ok(layout.fix >= 43, `no engine, the fix is a touch target, ${tag} (${Math.round(layout.fix)}px)`);
      await shoot(page, `header-noengine-${width}-${px}`);
      if (width === 390 && px === 24) {
        await fix.click();
        await page.waitForURL(/#\/settings\/harnesses/, { timeout: 5000 }).catch(() => {});
        ok(/#\/settings\/harnesses/.test(page.url()), "the fix opens the harness screen on a phone");
      }
      await page.context().close();
    }
    const page = await newPage();
    await page.goto(`${url}/#/f/house/config`);
    await page.locator(".chat-pane .chat-state .chat-fix").waitFor({ timeout: 5000 }).catch(() => {});
    await page.getByRole("button", { name: /^Définir ici : / }).first().click();
    const chip = page.locator(".chat-pane .chip.engine-chip");
    await page.waitForFunction(() => !document.querySelector(".chat-pane .chat-state")?.textContent.includes("Aucun moteur"), null, { timeout: 5000 }).catch(() => {});
    ok(!/^(demo|démo)$/i.test((await chip.innerText()).trim()), `the header follows an engine linked in Config: ${await chip.innerText()}`);
    ok(!(await page.locator(".chat-pane .chat-state").innerText()).includes("Aucun moteur"), "the header no longer says no engine is linked");
    await page.context().close();
    await api("POST", "spaces/house/binding/clear", {});
  });

  // ---- geometry on every route, size and theme ------------------------------------------------------------------
  for (const [width, height] of SIZES) {
    for (const scheme of ["light", "dark"]) {
      const touch = width < 500;
      const page = await newPage(width, height, scheme, touch ? { hasTouch: true, isMobile: true } : {});
      for (const route of ROUTES) {
        await page.goto(`${url}/${route}`);
        await page.waitForTimeout(250);
        const tag = `${width}x${height} ${scheme} ${route}`;
        const m = await measure(page);
        ok(!m.scrollOverflow && !m.overflowing.length, `horizontal overflow ${tag} ${JSON.stringify(m.overflowing)}`);
        if (touch) ok(m.small.length === 0, `touch target under 44 px ${tag} ${JSON.stringify(m.small.slice(0, 4))}`);
        if (shots && (width === 390 || scheme === "dark") && ["#/f/dev-lib/config", "#/connections", "#/settings"].includes(route)) await shoot(page, `${width}-${scheme}-${route.replace(/[^a-z0-9]+/gi, "_")}`);
      }
      ok(page.errors.length === 0, `errors at ${width}x${height} ${scheme}: ${page.errors.slice(0, 2).join(" | ")}`);
      await page.context().close();
    }
  }

  // ---- accessibility with axe-core ---------------------------------------------------------------------------------
  {
    let axeSource = null;
    try {
      axeSource = process.env.AXE_PATH ? readFileSync(process.env.AXE_PATH, "utf8") : await (await fetch("https://cdnjs.cloudflare.com/ajax/libs/axe-core/4.10.2/axe.min.js")).text();
    } catch {
      console.log("axe-core unavailable (offline): accessibility scan skipped");
    }
    if (axeSource) {
      for (const [width, height, scheme] of [[1440, 900, "light"], [1440, 900, "dark"], [390, 844, "light"]]) {
        const page = await newPage(width, height, scheme, { bypassCSP: true });
        for (const route of ["#/f/dev-lib/config", "#/connections", "#/settings", "#/settings/harnesses", "#/onboarding/2"]) {
          await page.goto(`${url}/${route}`);
          await page.waitForTimeout(300);
          await page.addScriptTag({ content: axeSource });
          const result = await page.evaluate(() => axe.run(document, { runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"] } }));
          const bad = result.violations.filter((v) => ["critical", "serious"].includes(v.impact));
          ok(bad.length === 0, `axe ${width}x${height} ${scheme} ${route}: ${bad.map((v) => `${v.id}(${v.nodes.length}: ${v.nodes[0]?.target})`).join(", ")}`);
        }
        await page.context().close();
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
void readdirSync;
