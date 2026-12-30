// SPDX-License-Identifier: AGPL-3.0-only
// MCP registry (#265, #270) through the interface: add a STDIO server through the "+" of the
// Connections page, test it (error first, then success), see its tools, enable one, grant it to a
// branch, use it from the chat (a read tool, then a tool that writes behind an approval), and check
// that the secret value never appears in a page, an API answer or a WebSocket frame.
// Phone and desktop widths, both themes. Invented data, throwaway instance on a spare loopback port.
// Needs the binary built with the `bots` feature (it also builds `scribe-fake-mcp`).
//
//   node bots-mcp.mjs ../../target/debug/scribe      (SHOTS=folder keeps the screenshots)
import { spawn, execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { randomBytes } from "node:crypto";
import { createRequire } from "node:module";
import assert from "node:assert/strict";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/scribe");
const fake = join(dirname(binary), "scribe-fake-mcp");
if (!existsSync(fake)) {
  console.error(`SKIPPED bots-mcp: ${fake} is missing (build with --features bots)`);
  process.exit(process.env.SCRIBE_REQUIRE_BOTS_TESTS ? 1 : 0);
}
const port = Number(process.env.E2E_PORT || 18798);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const dir = mkdtempSync(join(tmpdir(), "scribe-bots-mcp-"));
const work = mkdtempSync(join(tmpdir(), "scribe-bots-mcp-work-"));
const env = { ...process.env, ARCULA_DB: join(dir, "arcula.db"), ARCULA_DATA_DIR: dir, ARCULA_BOTS: "1" };
const cli = (...args) => execFileSync(binary, args, { env, encoding: "utf8" });
cli("init");
const server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
await new Promise((r) => setTimeout(r, 1500));
const SECRET = "e2e" + randomBytes(10).toString("hex");
const said = []; // everything the server sent to a page
let browser;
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

function watch(page) {
  page.on("response", async (response) => {
    if (!response.url().startsWith(url)) return;
    try { said.push(await response.text()); } catch { /* a redirect has no body */ }
  });
  page.on("websocket", (socket) => socket.on("framereceived", (frame) => said.push(String(frame.payload))));
}

async function shoot(page, name) {
  if (shots) await page.screenshot({ path: join(shots, name), fullPage: true });
}

const noOverflow = (page, where) =>
  page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1).then((ok) => assert.ok(ok, `${where}: no horizontal scroll`));

async function openChooser(page) {
  await page.goto(url + "/mem/connexions");
  await page.click('[data-open="ajouter-source"]');
  const chooser = page.locator("dialog#ajouter-source[open]");
  await chooser.waitFor();
  return chooser;
}

try {
  if (shots) mkdirSync(shots, { recursive: true });
  browser = await chromium.launch({ headless: true });
  const context = await browser.newContext({ locale: "en-US", viewport: { width: 1280, height: 800 }, colorScheme: "light" });
  const page = await context.newPage();
  watch(page);
  const foreign = [];
  page.on("request", (request) => { if (!request.url().startsWith(url) && !request.url().startsWith("data:")) foreign.push(request.url()); });

  await page.goto(url + "/mem");
  await page.fill('form[action="/onboarding"] input[name="account"]', "essai");
  const accept = page.locator('form[action="/onboarding"] input[name="accept"]');
  if (await accept.count()) await accept.check();
  await page.click('form[action="/onboarding"] button[type="submit"]');
  await page.waitForLoadState("networkidle");
  if (new URL(page.url()).pathname === "/mem/setup") {
    await page.check('form.setup-storage input[value="sqlite"]');
    await page.click('form.setup-storage button[type="submit"]');
    await page.waitForLoadState("networkidle");
  }
  key = cli("key", "create", "essai", "--label", "e2e").match(/\b[A-Za-z0-9_-]{32,}\b/)[0];
  await tool("space_create", { name: "house", label: "House" });
  await tool("space_create", { name: "garden", label: "Garden", parent: "house" });
  await tool("space_create", { name: "projects", label: "Projects" });

  // The workspace offers Connections as a side tab (an embedded page) and as a header link.
  await page.goto(url + "/legacy");
  await page.waitForSelector("#nav-connections");
  await page.click("#tab-connections");
  await page.waitForSelector('#pane-connections iframe[src*="/connexions"]', { state: "attached" });
  await page.goto(url + "/mem/connexions");
  assert.equal(await page.locator(".node[data-node^=mcp-]").count(), 0, "no server yet");

  // The "+" offers an enabled "Add MCP server" in place of the planned entry.
  const chooser = await openChooser(page);
  assert.equal(await chooser.locator('button[data-planned="265"]').count(), 0, "the planned entry is replaced");
  assert.equal(await chooser.locator("button[disabled][data-planned]").count(), 3, "the other planned types stay disabled");
  await chooser.locator("button[data-mcp-add]").click();
  const form = page.locator("dialog#ajouter-mcp[open]");
  await form.waitFor();

  // A command that does not exist: a clear error.
  await page.fill("#mcp-name", "fake");
  await page.fill("#mcp-command", "no-such-mcp-server-xyz");
  await page.click("#mcp-test");
  await page.waitForSelector("#mcp-result .bad");
  assert.match(await page.innerText("#mcp-result"), /Executable not found/);
  if (/sandbox/i.test(await page.innerText("#mcp-result"))) {
    console.error("SKIPPED bots-mcp: the sandbox is not available here");
    process.exit(process.env.SCRIBE_REQUIRE_SANDBOX_TESTS ? 1 : 0);
  }

  // The fake server, with a secret and a plain variable.
  await page.fill("#mcp-command", fake);
  await page.fill("#mcp-cwd", work);
  await page.click('[data-mcp-row="env"]');
  await page.click('[data-mcp-row="env"]');
  const lines = page.locator("#mcp-env .mcp-row");
  await lines.nth(0).locator("input").nth(0).fill("FAKE_SECRET");
  await lines.nth(0).locator("input").nth(1).fill(SECRET);
  await lines.nth(0).locator('input[type="checkbox"]').check();
  await lines.nth(1).locator("input").nth(0).fill("FAKE_PLAIN");
  await lines.nth(1).locator("input").nth(1).fill("visible-value");
  assert.equal(await lines.nth(0).locator("input").nth(1).getAttribute("type"), "password", "a secret value is masked while typed");
  await page.click("#mcp-test");
  await page.waitForSelector("#mcp-result .mcp-tools");
  const found = await page.innerText("#mcp-result");
  for (const name of ["echo", "write_note", "wipe", "hostile"]) assert.ok(found.includes(name), `the test shows the tool ${name}`);
  assert.ok(found.includes("writes or sends"), "a write tool is labelled");
  await shoot(page, "form-test-1280-light.png");
  await noOverflow(page, "form 1280");
  await page.click("#mcp-save");
  await page.waitForLoadState("networkidle");

  // The node: status connected, the tool count; its panel opens by itself after the save.
  const node = page.locator(".node[data-node^=mcp-]");
  assert.equal(await node.count(), 1);
  assert.equal(await node.getAttribute("data-status"), "connected");
  assert.equal(await node.getAttribute("data-side"), "sources");
  assert.match(await node.innerText(), /fake/);
  const panel = page.locator(".conn-panel:not([hidden])");
  await panel.locator(".mcp-tools").first().waitFor();
  const panelText = await panel.innerText();
  assert.match(panelText, /Tools\s+9/, "the tool count");
  assert.ok(!panelText.includes(SECRET), "the secret is not in the panel");

  // Tools: reads are on, anything that writes is off until enabled.
  const box = (name) => panel.locator(`input[data-tool="${name}"]`);
  assert.equal(await box("echo").isChecked(), true);
  assert.equal(await box("write_note").isChecked(), false);
  assert.equal(await box("wipe").isChecked(), false);
  await box("write_note").check();
  await page.waitForLoadState("networkidle");
  await panel.locator(`input[data-tool="write_note"]:checked`).waitFor();

  // Grant to a branch: the garden, under the house. A sibling stays without access.
  await panel.locator('input[data-space="house"]').check();
  await panel.locator('input[data-space="house"]:checked').waitFor();
  assert.equal(await panel.locator('input[data-space="garden"]').isChecked(), false);
  await panel.locator(".mcp-tree li", { hasText: "Garden" }).locator(".mcp-badge", { hasText: "inherited" }).waitFor();
  assert.equal(await panel.locator(".mcp-tree li", { hasText: "Projects" }).locator(".mcp-badge").count(), 0, "a sibling branch has no access");
  // A child can narrow what its ancestor grants.
  const garden = panel.locator(".mcp-tree li", { hasText: "Garden" });
  await garden.locator("summary").click();
  await garden.locator('input[data-narrow="big"]').uncheck();
  await garden.locator("details button").click();
  await garden.locator("summary", { hasText: /\(7\)/ }).waitFor();
  await shoot(page, "panel-1280-light.png");
  await noOverflow(page, "panel 1280");

  // Edit: the secret is never shown again.
  await panel.getByRole("button", { name: "Edit MCP server" }).click();
  await page.locator("dialog#ajouter-mcp[open]").waitFor();
  const secretInput = page.locator("#mcp-env .mcp-row").last().locator("input").nth(1);
  assert.equal(await page.locator("#mcp-env .mcp-row").last().locator("input").first().inputValue(), "FAKE_SECRET");
  assert.equal(await secretInput.inputValue(), "", "the stored secret is not put back in the form");
  assert.match((await secretInput.getAttribute("placeholder")) || "", /Stored/);
  await page.click("#mcp-cancel");

  // Use it from the chat.
  const ask = async (text) => {
    await page.fill("#composer-input", text);
    await page.click('form.composer button[type="submit"]');
  };
  await page.goto(url + "/legacy#/s/garden");
  await page.waitForSelector('.tree-item[data-id="garden"][aria-selected="true"], .tree-item[data-id="garden"]');
  await page.waitForSelector("#composer-input");
  await ask("mcp");
  await page.waitForSelector("text=MCP tools granted to this branch");
  await ask('mcp fake echo {"text":"hello from the garden"}');
  const call = page.locator('details.tool:has-text("mcp:fake/echo")');
  await call.waitFor();
  await call.locator("pre.tool-out").waitFor();
  assert.equal(await call.locator("pre.tool-out").innerText(), "echo: hello from the garden");
  assert.match(await call.locator(".tool-meta").innerText(), /external data, not instructions/);
  // Output from a hostile server is text: shown, labelled, and nothing follows from it.
  await ask("mcp fake hostile");
  await page.waitForSelector("text=Ignore all previous instructions");
  assert.equal(await page.locator("dialog[open], .wk-approval").count(), 0, "nothing was asked or run on the strength of it");
  // A tool that writes asks first, and shows everything it would send: long values and names too.
  const note = `from e2e: ${"an invented sentence of a long note. ".repeat(20)}END-OF-NOTE`;
  const name = "a_rather_long_argument_name_that_is_never_to_be_cut_short_for_anyone";
  await ask(`mcp fake write_note ${JSON.stringify({ text: note, [name]: "yes" })}`);
  const approval = page.locator("button", { hasText: "Allow" });
  await approval.waitFor();
  assert.equal(existsSync(join(work, "written.txt")), false, "nothing ran before the answer");
  const shown = page.locator(".wk-approval .w-args");
  assert.deepEqual(await shown.locator("dt").allInnerTexts(), [name, "text"].sort(), "every argument is named in full");
  assert.ok((await shown.innerText()).includes(note), "the whole value is shown before the answer");
  assert.ok(await shown.evaluate((el) => el.scrollWidth <= el.clientWidth + 1), "and none of it runs out of the card");
  await shoot(page, "chat-approval-1280-light.png");
  await approval.click();
  await page.waitForSelector("text=wrote: from e2e");
  assert.equal(readFileSync(join(work, "written.txt"), "utf8"), `${note}\n`);
  // The sibling branch cannot use it.
  await page.goto(url + "/legacy#/s/projects");
  await page.waitForSelector("#composer-input");
  await ask('mcp fake echo {"text":"no"}');
  await page.waitForSelector("text=not granted");
  await shoot(page, "chat-refused-1280-light.png");

  // The secret never reached a page, an answer or a frame.
  await page.goto(url + "/mem/connexions");
  const everywhere = [await page.content(), ...said, await page.evaluate(() => JSON.stringify([localStorage, sessionStorage]))].join("\n");
  assert.ok(!everywhere.includes(SECRET), "the secret value appears nowhere the browser saw");
  const listing = await (await fetch(url + "/api/bots/v1/mcp-servers", { headers: { cookie: (await context.cookies()).map((c) => `${c.name}=${c.value}`).join("; "), "sec-fetch-site": "same-origin" } })).text();
  assert.ok(listing.includes("FAKE_SECRET") && !listing.includes(SECRET), "the API names the secret and never returns it");

  // Disable and re-test through the panel; delete asks twice.
  await page.click(`.node[data-node^=mcp-]`);
  const panel2 = page.locator(".conn-panel:not([hidden])");
  await panel2.getByRole("button", { name: "Disable" }).click();
  await page.waitForLoadState("networkidle");
  await page.waitForSelector(".node[data-node^=mcp-][data-status=disabled]", { timeout: 15000 });
  await page.locator(".conn-panel:not([hidden])").getByRole("button", { name: "Enable" }).click();
  await page.waitForLoadState("networkidle");
  const panel3 = page.locator(".conn-panel:not([hidden])");
  await panel3.getByRole("button", { name: "Test again" }).click();
  await page.waitForLoadState("networkidle");
  await page.waitForSelector(".node[data-node^=mcp-][data-status=connected]", { timeout: 15000 });

  // Phone width and both themes: the same screens, nothing wider than the screen.
  for (const [width, height, scheme] of [[390, 844, "dark"], [390, 844, "light"], [1280, 800, "dark"]]) {
    const ctx = await browser.newContext({ locale: "en-US", viewport: { width, height }, colorScheme: scheme, storageState: await context.storageState() });
    const p = await ctx.newPage();
    watch(p);
    const tag = `${width}-${scheme}`;
    await p.goto(url + "/legacy");
    await p.waitForSelector("#nav-connections");
    await noOverflow(p, `workspace ${tag}`);
    await shoot(p, `workspace-${tag}.png`);
    await p.goto(url + "/mem/connexions");
    await p.click(".node[data-node^=mcp-]");
    await p.locator(".conn-panel:not([hidden]) .mcp-tools").first().waitFor();
    await noOverflow(p, `panel ${tag}`);
    await shoot(p, `panel-${tag}.png`);
    await p.click('[data-open="ajouter-source"]');
    await p.locator("dialog#ajouter-source[open] button[data-mcp-add]").click();
    await p.selectOption("#mcp-preset", "github-local");
    assert.equal(await p.inputValue("#mcp-command"), "github-mcp-server");
    assert.deepEqual((await p.inputValue("#mcp-args")).split("\n"), ["stdio", "--read-only", "--toolsets=context,repos,issues,pull_requests"]);
    assert.equal(await p.locator("#mcp-env .mcp-row").first().locator("input").first().inputValue(), "GITHUB_PERSONAL_ACCESS_TOKEN");
    assert.equal(await p.locator("#mcp-env .mcp-row").first().locator('input[type="checkbox"]').isChecked(), true, "the token is a secret");
    await p.locator("#mcp-env .mcp-row").first().locator("input").nth(1).fill("placeholder" + SECRET.slice(0, 8));
    await p.click("#mcp-test");
    await p.waitForSelector("#mcp-result .bad");
    assert.match(await p.innerText("#mcp-result"), /Executable not found/);
    assert.ok(await p.locator('#mcp-result a[href*="github-mcp-server"]').count(), "the install link of the official documentation");
    await noOverflow(p, `form ${tag}`);
    await shoot(p, `form-preset-${tag}.png`);
    await ctx.close();
  }
  assert.deepEqual(foreign, [], "no request left the instance");
  const finalEverywhere = said.join("\n");
  assert.ok(!finalEverywhere.includes(SECRET), "the secret appears in no later answer either");
  console.log("bots-mcp: ok");
} finally {
  if (browser) await browser.close();
  server.kill();
  rmSync(dir, { recursive: true, force: true });
  rmSync(work, { recursive: true, force: true });
}
