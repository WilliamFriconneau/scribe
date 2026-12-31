// SPDX-License-Identifier: AGPL-3.0-only
// End to end for the bots migration (#226, #227, #228) and for laws
// (docs/laws-and-truths.md), in a real browser, on a throwaway instance seeded with a
// SYNTHETIC memory: nested folders, legacy pinned notes, cards in several states.
//
// Phase 1 seeds the memory through the memory API (no bots yet). Then the bootstrap command runs
// (dry run first, then twice for real). Phase 2 starts the server in local single-user mode and
// drives the workspace: tree, laws tab, legacy notes, tickets, chat, delegation,
// perimeter, reload, two widths, two themes.
//
//   node bots-migration.mjs ../../target/debug/scribe     (binary built with --features bots)
//   SHOTS=folder keeps screenshots
import { spawn, execFileSync } from "node:child_process";
import { rmSync, mkdtempSync, mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import { randomBytes } from "node:crypto";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/scribe");
const port = Number(process.env.E2E_PORT || 18941);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const TOKEN = randomBytes(24).toString("hex");
const ACCOUNT = "essai";
const dir = mkdtempSync(join(tmpdir(), "scribe-bots-migration-"));
const baseEnv = { ...process.env, ARCULA_DB: join(dir, "arcula.db"), ARCULA_DATA_DIR: dir };
const botsEnv = { ...baseEnv, ARCULA_BOTS: "1", ARCULA_BOTS_AUTH: "local", ARCULA_BOTS_LOCAL_TOKEN: TOKEN, ARCULA_BOTS_LOCAL_ACCOUNT: ACCOUNT };
const cli = (env, ...args) => execFileSync(binary, args, { env, encoding: "utf8" });

const failures = [];
let passed = 0;
const check = (name, ok, detail = "") => {
  if (ok) passed++;
  else failures.push(`${name} ${detail}`);
  console.log(`${ok ? "PASS" : "FAIL"}  ${name}${ok ? "" : " " + detail}`);
};
const same = (name, got, want) => check(name, JSON.stringify(got) === JSON.stringify(want), `got ${JSON.stringify(got)} want ${JSON.stringify(want)}`);

let server;
async function start(env) {
  server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
  for (let i = 0; i < 80; i++) {
    try {
      if ((await fetch(url + "/healthz")).ok) return;
    } catch { /* not up yet */ }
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

const SPACES = [
  ["assistants", "Assistants", null],
  ["harness", "Harness", "assistants"],
  ["dev", "Dev", null],
  ["app", "App", "dev"],
  ["deep", "Deep", "app"],
  ["side", "Side", "dev"],
  ["house", "House", null],
  ["solo", "Solo", null],
];

function walk(nodes, fn) {
  for (const node of nodes) { fn(node); walk(node.children || [], fn); }
}

try {
  if (shots) mkdirSync(shots, { recursive: true });
  const browser = await chromium.launch({ headless: true });

  // ---- phase 1: a synthetic memory, before any bot exists -----------------------------------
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
    await context.close();
  }
  key = cli(baseEnv, "key", "create", ACCOUNT, "--label", "e2e").match(/\b[A-Za-z0-9_-]{32,}\b/)[0];
  for (const [name, label, parent] of SPACES) await tool("space_create", parent ? { name, label, parent } : { name, label });

  const legacy = {};
  const note = async (space, key2, args) => { legacy[key2] = (await tool("memory_write", { space, ...args })).note.id; };
  await note("assistants", "general", { title: "Shared habits", body: "Be polite.\nAnswer in the language of the question.", tags: ["instructions"], pinned: true });
  await note("dev", "devInstructions", { title: "Dev instructions", body: "Always run the tests before a release.\nNever commit secrets to the repository.", tags: ["instructions"], pinned: true });
  await note("dev", "devTodo", { title: "Dev todo", body: "- ship the first release", tags: ["todo"], pinned: true });
  await note("app", "appRules", { title: "App rules", body: "Keep the interface accessible.\nWrite the labels in plain words.", tags: ["regles"], pinned: true });
  await note("app", "journal", { title: "App journal", body: "Not an instruction.", tags: ["journal"], pinned: true });
  await note("harness", "harnessRules", { title: "Harness rules", body: "Harness only text.", tags: ["instructions"], pinned: true });

  const card = async (space, title) => (await tool("card_add", { space, title })).ids[0];
  const cards = {
    open: await card("dev", "Draft the plan"),
    progress: await card("dev", "Build the first page"),
    done: await card("dev", "Choose a name"),
    blocked: await card("app", "Wait for the review"),
    review: await card("app", "Check the colors"),
    elsewhere: await card("house", "Water the plants"),
  };
  await tool("card_move", { id: cards.progress, to: "en_cours" });
  await tool("card_move", { id: cards.done, to: "fait", result: "done in the fixture" });
  await tool("card_block", { id: cards.blocked, reason: "waiting for someone" });
  await tool("card_move", { id: cards.review, to: "a_controler" });
  await stop();

  // ---- the bootstrap command: dry run, real run, rerun --------------------------------------
  const run = (...args) => JSON.parse(cli(botsEnv, "bots", "bootstrap", "--account", ACCOUNT, ...args));
  const dry = run("--dry-run");
  same("bootstrap dry run: every folder would get a bot", dry.spaces.created.length, SPACES.length);
  same("bootstrap dry run: nothing written", dry.spaces.bots_before, 0);
  const first = run();
  same("bootstrap: bots created", first.spaces.created.length, SPACES.length);
  same("bootstrap: default provider", first.provider, "demo");
  same("bootstrap: cards seen as tickets", [first.cards.total, first.cards.visible_as_tickets, first.cards.with_metadata], [6, 6, 0]);
  same("bootstrap: ticket states mapped", first.cards.by_state, { done: 1, in_progress: 1, needs_review: 1, open: 2, waiting: 1 });
  same("bootstrap: legacy notes seen, unclassified pinned note counted", [first.laws.legacy_instructions, first.laws.legacy_rules, first.laws.legacy_todo, first.laws.pinned_unclassified], [3, 1, 1, 1]);
  const second = run();
  same("bootstrap again: nothing to create", [second.spaces.created.length, second.spaces.settings_created], [0, 0]);
  same("bootstrap: journal untouched", [first.events === dry.events, second.events === first.events], [true, true]);

  // ---- phase 2: the workspace in local single-user mode -------------------------------------
  await start(botsEnv);
  const open = async (viewport, scheme, hash = "") => {
    const context = await browser.newContext({ viewport, colorScheme: scheme });
    const page = await context.newPage();
    page.on("pageerror", (e) => failures.push(`page error: ${e}`));
    page.on("request", (r) => {
      if (!r.url().startsWith(url) && !r.url().startsWith("data:")) failures.push(`external request ${r.url()}`);
    });
    await page.goto(`${url}/legacy#token=${TOKEN}`);
    await page.waitForSelector(".tree-item", { state: "attached" });
    if (hash) await page.evaluate((h) => { location.hash = h; }, hash);
    return { context, page };
  };
  const shot = async (page, name) => { if (shots) await page.screenshot({ path: join(shots, `${name}.png`) }); };
  const goSpace = async (page, space) => {
    await page.evaluate((s) => { location.hash = `#/s/${s}`; }, space);
    await page.waitForFunction((s) => document.title.toLowerCase().startsWith(s), SPACES.find(([n]) => n === space)[1].toLowerCase());
  };
  const tab = async (page, name) => {
    await page.click(`#tab-${name}`);
    await page.waitForSelector(`#pane-${name}:not([hidden]) .panel-status:empty`, { state: "attached" });
    await page.waitForFunction((n) => !document.querySelector(`#pane-${n} .panel-status`)?.textContent.includes("Loading"), name);
  };
  const noSideways = (page) => page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1);
  const sources = (page, pane) => page.$$eval(`#pane-${pane} .law-group[data-source]`, (els) => els.map((e) => e.dataset.source));
  const texts = (page, pane) => page.$$eval(`#pane-${pane} .law-item .law-text`, (els) => els.map((e) => e.textContent));

  const wide = await open({ width: 1280, height: 800 }, "light");
  const page = wide.page;

  // The tree lists every folder with its bot; the general folder is tagged.
  const tree = (await api("GET", "tree")).data;
  let nodes = 0, bots = 0;
  walk(tree.tree, (n) => { nodes++; if (n.has_bot && n.provider === "demo") bots++; });
  same("API tree: every folder has its bot", [nodes, bots], [SPACES.length, SPACES.length]);
  same("API tree: general folder named", tree.general, "assistants");
  same("tree in the browser lists every folder", await page.$$eval('[role="treeitem"]', (e) => e.length), SPACES.length);
  same("the general folder is tagged in the tree", await page.$$eval('[data-role="general"]', (e) => e.length), 1);

  // Laws are created through the API: a general law, a law per level, a truth, a law to link.
  const make = async (space, kind, text, title) => (await api("POST", `spaces/${space}/laws/items`, { kind, text, title })).data.item.id;
  const generalLaw = await make("assistants", "law", "Never invent a source.");
  await make("harness", "law", "Harness local law.");
  await make("dev", "law", "Dev law: keep changes small.");
  await make("app", "law", "App law: label every field.");
  const devTruth = await make("dev", "truth", "Dev truth: releases are monthly.");
  const sideLaw = await make("side", "law", "Shared law, first wording.", "Shared");

  await goSpace(page, "deep");
  await tab(page, "laws");
  same("deep, Laws: general first, then each folder root to leaf", await sources(page, "laws"), ["assistants", "dev", "app"]);
  same("deep, Laws: the texts in that order", await texts(page, "laws"), ["Never invent a source.", "Dev law: keep changes small.", "Dev truth: releases are monthly.", "App law: label every field."]);
  same("deep, Laws: the general group says it applies everywhere", await page.$$eval('#pane-laws [data-source="assistants"] h3 .tag', (e) => e.map((x) => x.textContent)), ["inherited", "applies everywhere"]);
  same("deep, Laws: inherited items are read-only", await page.$$eval('#pane-laws .law-item[data-via="inherited"] [data-action="edit"], #pane-laws .law-item[data-via="inherited"] [data-action="retire"]', (e) => e.length), 0);
  check("deep, Laws: a link leads to the folder of an inherited item", (await page.$$eval("#pane-laws .folder-link", (e) => e.length)) === 3);
  check("deep, Laws: the follows line explains the inheritance", (await page.textContent('#pane-laws [data-role="follows"]')).includes("App"));
  check("deep, Laws: size report shown", (await page.textContent('#pane-laws [data-role="size"]')).includes("tokens"));
  same("a sibling branch and the general subfolders do not leak", (await texts(page, "laws")).some((t) => t.includes("Harness")), false);
  await shot(page, "deep-laws");

  // A child cannot remove or weaken a parent law, through the API either.
  same("retire a general law from a child: refused", (await api("POST", `spaces/deep/laws/items/${generalLaw}/retire`, {})).status, 404);
  same("edit a general law from a child: refused", (await api("POST", `spaces/deep/laws/items/${generalLaw}`, { text: "weaker" })).status, 404);
  same("except an own law: refused", (await api("POST", "spaces/assistants/laws/exceptions", { target_space: "assistants", target_item: generalLaw, reason: "not here" })).status, 404);
  same("a general law can be excepted in a child with a reason", (await api("POST", "spaces/deep/laws/exceptions", { target_space: "assistants", target_item: generalLaw, reason: "not in this branch" })).status, 201);
  same("a general law reaches another root", (await api("GET", "spaces/house/laws")).data.effective.laws.map((e) => e.text), ["Never invent a source."]);
  same("harness keeps its own law local", (await api("GET", "spaces/harness/laws")).data.effective.laws.map((e) => e.text), ["Never invent a source.", "Harness local law."]);

  // Add an own law through the form.
  await page.fill('#pane-laws [data-role="add"] textarea', "Deep law: say what you did.");
  await page.click('#pane-laws [data-role="add"] button[type="submit"]');
  await page.waitForSelector('#pane-laws .law-item[data-via="own"]');
  same("a law added in the form is own and editable", await page.$$eval('#pane-laws .law-item[data-via="own"] [data-action="edit"]', (e) => e.length), 1);

  // Inherited law: exception with a reason, scoped to the child, restore.
  await page.click(`#pane-laws .law-item[data-id="${devTruth}"] [data-action="except"]`);
  await page.fill(`#pane-laws .law-item[data-id="${devTruth}"] form input`, "This level works differently.");
  await page.click(`#pane-laws .law-item[data-id="${devTruth}"] form button[type="submit"]`);
  await page.waitForSelector(`#pane-laws [data-role="excepted-item"][data-id="${devTruth}"]`);
  same("an excepted inherited law leaves the list and shows its reason", [await page.$$eval(`#pane-laws .law-item[data-via="inherited"][data-id="${devTruth}"]`, (e) => e.length), (await page.textContent(`#pane-laws [data-role="excepted-item"][data-id="${devTruth}"]`)).includes("This level works differently.")], [0, true]);
  same("the exception is scoped: dev still holds the law", (await api("GET", "spaces/dev/laws")).data.effective.laws.some((e) => e.id === devTruth), true);
  same("the exception is scoped: the sibling still holds it", (await api("GET", "spaces/side/laws")).data.effective.laws.some((e) => e.id === devTruth), true);
  await page.click(`#pane-laws [data-role="excepted-item"][data-id="${devTruth}"] [data-action="restore"]`);
  await page.waitForSelector(`#pane-laws .law-item[data-via="inherited"][data-id="${devTruth}"]`);
  same("restored: the law applies again", await page.$$eval(`#pane-laws .law-item[data-via="inherited"][data-id="${devTruth}"]`, (e) => e.length), 1);
  await shot(page, "deep-laws-exception");

  // Linked item: edited in one place, updated in the other.
  await tab(page, "laws");
  await page.click('#pane-laws [data-role="link"] summary');
  await page.waitForFunction(() => [...document.querySelectorAll('#pane-laws [data-role="link"] option')].some((o) => o.textContent.includes("Side: Shared")));
  await page.selectOption('#pane-laws [data-role="link"] select', { label: "Side: Shared" });
  await page.click('#pane-laws [data-role="link"] button');
  await page.waitForSelector('#pane-laws .law-item[data-via="linked"]');
  check("a linked item is shown as linked", (await page.textContent('#pane-laws .law-item[data-via="linked"]')).includes("Linked from Side"));
  await goSpace(page, "side");
  await tab(page, "laws");
  await page.click('#pane-laws .law-item[data-via="own"] [data-action="edit"]');
  await page.fill("#pane-laws .law-edit textarea", "Shared law, second wording.");
  await page.click('#pane-laws .law-edit button[type="submit"]');
  await page.waitForFunction(() => [...document.querySelectorAll("#pane-laws .law-text")].some((e) => e.textContent.includes("second")));
  await goSpace(page, "deep");
  await tab(page, "laws");
  check("the linked item is updated in the other folder", (await texts(page, "laws")).includes("Shared law, second wording."));

  // Legacy notes: visible in the chain, collapsed, with their ids; the todo shows.
  const legacyIds = await page.$$eval("#pane-laws .legacy-note", (e) => e.map((x) => x.dataset.note).sort());
  same("deep, legacy notes: instructions, rules and todo of the chain, nothing from a sibling", legacyIds, [legacy.devInstructions, legacy.appRules, legacy.devTodo].sort());
  same("the legacy notes of the general folder do not cross roots", legacyIds.includes(legacy.general), false);
  same("inside the general folder they follow the normal chain", (await api("GET", "spaces/harness/laws")).data.effective.legacy.map((n) => n.note_id).sort(), [legacy.general, legacy.harnessRules].sort());
  same("legacy notes are collapsed", await page.$$eval("#pane-laws .legacy-note[open]", (e) => e.length), 0);
  same("the todo is listed as a todo", await page.$$eval('#pane-laws .legacy-note[data-kind="todo"]', (e) => e.length), 1);
  same("a pinned note with no known tag is not in the chain", legacyIds.includes(legacy.journal), false);
  same("the notes of a sibling branch are not in the chain", legacyIds.includes(legacy.harnessRules), false);

  // Promote a passage of a legacy note: select text, choose the kind.
  const before = await texts(page, "laws");
  await page.click(`#pane-laws .legacy-note[data-note="${legacy.devInstructions}"] summary`);
  const promoted = "Never commit secrets to the repository.";
  await page.evaluate((passage) => {
    const pre = document.querySelector(".legacy-note[open] pre");
    const node = pre.firstChild;
    const start = node.textContent.indexOf(passage);
    const range = document.createRange();
    range.setStart(node, start);
    range.setEnd(node, start + passage.length);
    const selection = window.getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
  }, promoted);
  await page.click('#pane-laws .legacy-note[open] [data-action="promote"]');
  await page.waitForFunction((n) => document.querySelectorAll("#pane-laws .law-item").length > n, before.length);
  const after = await texts(page, "laws");
  check("a promoted passage became an own law", after.includes(promoted));
  check("the promoted law links back to its note", (await page.$$eval("#pane-laws .law-item .source", (e) => e.map((x) => x.textContent))).some((t) => t.startsWith("From note")));
  same("the legacy note is still there, unchanged", [await page.$$eval(`#pane-laws .legacy-note[data-note="${legacy.devInstructions}"]`, (e) => e.length), JSON.stringify(await tool("memory_read", { space: "dev", note_id: legacy.devInstructions })).includes(promoted)], [1, true]);
  same("promoting a passage that is not in the note is refused", (await api("POST", "spaces/deep/laws/promote", { note_id: legacy.devInstructions, kind: "law", passage: "Something that is not in the note." })).status, 400);

  // Import: with a source reference, idempotent.
  const imported = await api("POST", "spaces/app/laws/import", { items: [{ kind: "truth", text: "Imported fact from a triage.", source_note: legacy.appRules }] });
  same("import creates the item with its source and maps truth to law", [imported.status, imported.data.created.length, imported.data.created[0].kind, imported.data.created[0].source.startsWith("note:")], [201, 1, "law", true]);
  same("import is idempotent", (await api("POST", "spaces/app/laws/import", { items: [{ kind: "truth", text: "Imported fact from a triage." }] })).data.skipped, 1);

  // A folder with no own law sees only the general law inherited from Assistants.
  await goSpace(page, "solo");
  await tab(page, "laws");
  check("a folder with no own law lists the general law as inherited", (await page.$$eval('#pane-laws .law-item[data-via="own"]', (e) => e.length)) === 0 && (await texts(page, "laws")).includes("Never invent a source."));

  // Tickets: the migrated cards, with their states (the pane is the memory board in a frame; the API is the same list).
  await goSpace(page, "dev");
  await page.click("#tab-tickets");
  await page.waitForSelector("#pane-tickets:not([hidden]) iframe");
  const listed = (await api("GET", "spaces/dev/tickets?include_done=1")).data.tickets;
  const tickets = Object.fromEntries(listed.map((t) => [t.title, t.state]).sort());
  same("dev tickets: every card of the subtree, with its state mapped", tickets, {
    "Build the first page": "in_progress", "Check the colors": "needs_review", "Choose a name": "done",
    "Draft the plan": "open", "Wait for the review": "waiting",
  });
  check("the tickets tab shows the open count of the subtree", (await page.textContent("#tab-tickets .count")) === "4");
  check("a card of another folder is not in the dev subtree", !("Water the plants" in tickets));
  const apiTickets = (await api("GET", "spaces/house/tickets?include_done=1")).data.tickets;
  same("home tickets: the card of that folder", apiTickets.map((t) => [t.title, t.state, t.version]), [["Water the plants", "open", 0]]);
  same("listing created no metadata row: every migrated card is still at version 0", (await api("GET", "spaces/dev/tickets?include_done=1")).data.tickets.map((t) => t.version), [0, 0, 0, 0, 0]);

  // Chat with the demo provider, and delegation to a child.
  await goSpace(page, "dev");
  await page.waitForFunction(() => document.querySelector(".link-status")?.textContent === "Connected");
  await page.fill("#composer-input", "hello there");
  await page.press("#composer-input", "Enter");
  await page.waitForSelector(".msg.assistant .txt, .msg.assistant p", { timeout: 20000 });
  check("chat: the demo provider answers", (await page.$$eval(".msg.assistant", (e) => e.length)) >= 1);
  await page.waitForFunction(() => !document.querySelector(".messages[aria-busy]"));
  await page.fill("#composer-input", "delegate to app");
  await page.press("#composer-input", "Enter");
  await page.waitForSelector(".agent .agent-meta", { timeout: 20000 });
  check("delegation: the child bot answers inside the turn", (await page.$$eval(".agent .agent-meta", (e) => e.map((x) => x.textContent).join(" "))).includes("app"));
  await page.waitForFunction(() => !document.querySelector(".messages[aria-busy]"));

  // The perimeter: a bot reads its subtree, never a sibling or what is above it.
  same("perimeter: own folder", (await api("GET", "spaces/deep/laws?as=deep")).status, 200);
  same("perimeter: a descendant", (await api("GET", "spaces/deep/laws?as=dev")).status, 200);
  same("perimeter: a sibling is refused", (await api("GET", "spaces/side/laws?as=deep")).status, 403);
  same("perimeter: a parent is refused", (await api("GET", "spaces/app/laws?as=deep")).status, 403);
  same("perimeter: another root is refused", (await api("GET", "spaces/house/laws?as=deep")).status, 403);

  // Reload keeps state: the route and the data.
  await goSpace(page, "deep");
  await page.reload();
  await page.waitForSelector(".tree-item", { state: "attached" });
  await page.waitForFunction(() => document.title.startsWith("Deep"));
  await tab(page, "laws");
  check("reload: same folder and the same laws", (await texts(page, "laws")).includes("Deep law: say what you did."));
  same("reload: a folder created later gets its bot lazily", await (async () => {
    await tool("space_create", { name: "late", label: "Late", parent: "house" });
    const fresh = (await api("GET", "tree")).data.tree;
    let found = null;
    walk(fresh, (n) => { if (n.id === "late") found = n; });
    return [found && found.has_bot, found && found.provider];
  })(), [true, "demo"]);
  await wide.context.close();

  // ---- the same screens at two widths and in two themes -------------------------------------
  for (const [label, viewport, scheme] of [
    ["1280-light", { width: 1280, height: 800 }, "light"],
    ["1280-dark", { width: 1280, height: 800 }, "dark"],
    ["390-light", { width: 390, height: 844 }, "light"],
    ["390-dark", { width: 390, height: 844 }, "dark"],
  ]) {
    const { context, page: p } = await open(viewport, scheme, "#/s/deep");
    await p.waitForFunction(() => document.title.startsWith("Deep"));
    await tab(p, "laws");
    check(`${label}: laws tab lists the chain`, (await sources(p, "laws")).join() === "assistants,dev,app,deep" || (await sources(p, "laws")).length >= 3);
    check(`${label}: no sideways scroll (laws)`, await noSideways(p));
    await p.click("#pane-laws .legacy-note summary");
    check(`${label}: no sideways scroll (legacy note open)`, await noSideways(p));
    await shot(p, `${label}-laws`);
    await p.click("#tab-tickets");
    check(`${label}: no sideways scroll (tickets)`, await noSideways(p));
    const tooWide = await p.evaluate(() => [...document.querySelectorAll("#pane-laws .law-item, .legacy-note")].filter((e) => e.scrollWidth > e.clientWidth + 1).length);
    check(`${label}: nothing clipped`, tooWide === 0);
    const brightness = await p.evaluate(() => getComputedStyle(document.body).backgroundColor.match(/\d+/g).slice(0, 3).reduce((a, b) => a + Number(b), 0) / 3);
    check(`${label}: theme applied`, scheme === "dark" ? brightness < 100 : brightness > 180, `brightness ${brightness}`);
    await context.close();
  }
  await browser.close();
} finally {
  await stop();
  rmSync(dir, { recursive: true, force: true });
}

if (failures.length) {
  console.error(`\n${failures.length} failure(s):\n- ${failures.join("\n- ")}`);
  process.exit(1);
}
console.log(`\nbots migration e2e: ${passed} checks passed`);
