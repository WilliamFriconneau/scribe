// SPDX-License-Identifier: AGPL-3.0-only
// Connections: the assistant list, their dialogs, the "Connecté" state and removing
// an access, on desktop and phone. Invented data, throwaway instance.
//
//   node assistants.mjs ../../target/debug/arcula      (SHOTS=folder keeps the screenshots,
//   E2E_BROWSER=webkit picks the engine, E2E_BROWSER_WS a browser already running,
//   E2E_PUBLIC_URL=http://127.0.0.1:PORT exercises the non-public address warning)
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import assert from "node:assert/strict";
import { isIP } from "node:net";

const require = createRequire(import.meta.url);
const playwright = require(process.env.PLAYWRIGHT_PATH || "playwright");
const engine = playwright[process.env.E2E_BROWSER || "chromium"];
const binary = resolve(process.argv[2] || "../../target/debug/arcula");
const port = Number(process.env.E2E_PORT || 18796);
const url = `http://127.0.0.1:${port}`;
const address = process.env.E2E_PUBLIC_URL || "https://memoire.example.org";
// Mirror of the Rust check: only public HTTPS addresses on port 443 are accepted.
function reachableFromOutside(address) {
  if (address.length > 2000 || address.includes("#") || address.includes("\\") || /\s/.test(address)) return false;
  try {
    const parsed = new URL(address);
    if (parsed.protocol !== "https:" || parsed.username || parsed.password || (parsed.port && parsed.port !== "443")) return false;
    const host = parsed.hostname.replace(/\.$/, "").toLowerCase();
    if (!host || host.startsWith("[") || isIP(host)) return false;
    if (["localhost", ".local", ".lan", ".home", ".internal", ".localhost"].some((end) => host === end.replace(/^\./, "") || host.endsWith(end))) return false;
    return host.includes(".") && host.split(".").every((label) => label && !label.startsWith("-") && !label.endsWith("-") && /^[a-z0-9-]+$/.test(label));
  } catch {
    return false;
  }
}
const warnExpected = !reachableFromOutside(address);
const shots = process.env.SHOTS;
const dir = mkdtempSync(join(tmpdir(), "arcula-assistants-"));
const env = { ...process.env, ARCULA_DB: join(dir, "arcula.db"), ARCULA_DATA_DIR: dir, ARCULA_PUBLIC_URL: address };
execFileSync(binary, ["init"], { env });
const server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
await new Promise((r) => setTimeout(r, 1500));
const connect = (name, redirect, scopes = "read write") =>
  execFileSync("python3", ["-I", "-c",
    `import sqlite3,sys,time,uuid
c=sqlite3.connect(sys.argv[1],timeout=10); n=int(time.time()); i="arcula_"+uuid.uuid4().hex
c.execute("insert into oauth_clients(client_id,name,redirect_uris,created_at) values(?,?,?,?)",(i,sys.argv[2],sys.argv[3],n))
c.execute("insert into oauth_tokens(token_hash,kind,client_id,account,scopes,created_at,expires_at,last_used_at) values(?,?,?,?,?,?,?,?)",(uuid.uuid4().hex,"access",i,"essai",sys.argv[4],n-5*86400,n+86400,n))
c.commit()`, join(dir, "arcula.db"), name, redirect, scopes]);
const ids = ["claude", "chatgpt", "claude-code", "codex", "mistral", "gemini", "vscode", "autre"];
let browser;

try {
  if (shots) mkdirSync(shots, { recursive: true });
  const remote = process.env.E2E_BROWSER_WS; // browser in a container, for example WebKit
  browser = remote ? await engine.connect(remote) : await engine.launch({ headless: true });
  const context = await browser.newContext({ locale: "fr-FR", viewport: { width: 1280, height: 800 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  page.on("console", (message) => message.type() === "error" && errors.push(message.text()));
  await page.goto(url + "/");
  await page.fill('form[action="/onboarding"] input[name="account"]', "essai");
  const accept = page.locator('form[action="/onboarding"] input[name="accept"]');
  if (await accept.count()) await accept.check();
  await page.click('form[action="/onboarding"] button[type="submit"]');
  await page.waitForLoadState("networkidle");

  const views = [
    ["desktop", 1280, 800, "light"], ["desktop", 1280, 800, "dark"],
    ["phone", 390, 844, "light"], ["phone", 390, 844, "dark"], ["narrow", 320, 640, "light"],
  ];
  const tour = async (state) => {
    for (const [device, width, height, colorScheme] of views) {
      const name = `${state}-${device}-${colorScheme}`;
      await page.setViewportSize({ width, height });
      await page.emulateMedia({ colorScheme });
      await page.goto(url + "/mem/connexions");
      const shot = (what) => shots && page.screenshot({ path: join(shots, `${name}-${what}.png`) });
      await shot("list");
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth), false, `overflow ${name}`);
      for (const id of [...ids, "nouvelle-cle"]) {
        const target = id === "nouvelle-cle" ? id : `connecter-${id}`;
        const button = page.locator(`:not(dialog *, .conn-graph *)[data-open="${target}"]`).first();
        await button.click();
        const dialog = page.locator(`#${target}`);
        assert.ok(await dialog.isVisible(), `${name}: dialog ${id}`);
        await dialog.locator("details").evaluateAll((all) => all.forEach((d) => (d.open = true)));
        const box = await dialog.boundingBox();
        assert.ok(box.x >= 0 && box.x + box.width <= width && box.y >= 0 && box.y + box.height <= height, `${name}: ${id} on screen`);
        assert.equal(await dialog.evaluate((d) => d.scrollWidth > d.clientWidth), false, `${name}: ${id} overflows`);
        const small = await dialog.locator("button, a.btn").evaluateAll((all) => all.filter((b) => b.getBoundingClientRect().height < 44).map((b) => b.textContent));
        assert.deepEqual(small, [], `${name}: ${id}, buttons too small`);
        await shot(id);
        await page.keyboard.press("Escape");
        assert.equal(await dialog.isVisible(), false, `${name}: ${id} closes`);
        assert.ok(await button.evaluate((b) => b === document.activeElement), `${name}: ${id} returns focus`);
      }
    }
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(url + "/mem/connexions");
  };

  await tour("empty");
  for (const [id, name] of [["mistral", "Mistral"], ["gemini", "Gemini"]]) {
    assert.equal(await page.locator(`[data-assistant="${id}"] svg.logo-ai`).count(), 1, `${id}: logo`);
    assert.equal(await page.locator(`[data-assistant="${id}"] button`).getAttribute("aria-label"), `Connecter ${name}`, `${id}: Connect button`);
  }
  assert.equal(await page.locator('#connecter-mistral a[href="https://docs.mistral.ai/vibe/code/cli/mcp-servers"]').count(), 1, "Vibe CLI documentation");
  assert.ok((await page.locator("#connecter-mistral").textContent()).includes("vibe mcp add scribe --transport streamable-http --url"), "Vibe command");
  assert.ok((await page.locator("#connecter-gemini").textContent()).includes("gemini mcp add --transport http scribe"), "Gemini CLI command");
  assert.ok((await page.locator("#connecter-gemini").textContent()).includes("/mcp auth scribe"), "Gemini CLI authentication");
  assert.equal(await page.locator('#connecter-gemini a[href="https://github.com/google-gemini/gemini-cli/blob/main/docs/tools/mcp-server.md"]').count(), 1, "Gemini CLI documentation");
  assert.ok((await page.locator("#connecter-gemini").textContent()).includes("hypothèse non vérifiée"), "Gemini callback hypothesis documented");
  assert.ok((await page.locator("#connecter-gemini").textContent()).includes("premier branchement réel"), "empirical check of the Gemini callback documented");
  // With a non-public address, cards whose web page calls from the internet show the warning.
  if (warnExpected) {
    for (const id of ["mistral", "gemini"]) {
      assert.ok((await page.locator(`#connecter-${id}`).textContent()).includes("ne peut pas joindre"), `${id}: non-public address warning`);
    }
  }
  if (!warnExpected) {
    const link = new URL(await page.locator("#connecter-claude a.btn").getAttribute("href"));
    assert.equal(link.origin + link.pathname, "https://claude.ai/customize/connectors");
    assert.equal(link.searchParams.get("modal"), "add-custom-connector");
    assert.equal(link.searchParams.get("connectorUrl"), `${address}/mcp`);
  }

  // The cross and the backdrop close; "New key" from "Other" replaces the dialog.
  await page.click('#applications [data-open="connecter-claude"]');
  await page.click("#connecter-claude [data-close]");
  assert.equal(await page.locator("dialog[open]").count(), 0, "cross closes");
  await page.click('#applications [data-open="connecter-claude"]');
  await page.mouse.click(5, 5);
  assert.equal(await page.locator("dialog[open]").count(), 0, "backdrop closes");
  await page.click('#applications [data-open="connecter-claude"]');
  const frame = await page.locator("#connecter-claude").boundingBox();
  await page.mouse.click(frame.x + frame.width - 3, frame.y + frame.height / 2);
  assert.equal(await page.locator("dialog[open]").count(), 1, "dialog edge does not close");
  await page.keyboard.press("Escape");
  await page.click('#applications [data-open="connecter-autre"]');
  await page.click('#connecter-autre [data-open="nouvelle-cle"]');
  assert.deepEqual(await page.locator("dialog[open]").evaluateAll((all) => all.map((d) => d.id)), ["nouvelle-cle"]);
  await page.keyboard.press("Escape");

  // On returning to the tab, the row switches to "Connecté" by itself.
  await page.click('#applications [data-open="connecter-claude"]');
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await page.waitForTimeout(500);
  assert.ok(await page.locator("#connecter-claude").isVisible(), "nothing new: dialog stays open");
  connect("Claude", "https://claude.ai/api/mcp/auth_callback");
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await page.locator('[data-assistant="claude"] .badge.on').waitFor({ timeout: 5000 });

  connect("ChatGPT", "https://chatgpt.com/connector/oauth/exemple");
  connect("ChatGPT", "https://chatgpt.com/connector/oauth/exemple2", "read");
  connect("Mistral Vibe", "https://chat.mistral.ai/connectors/oauth/exemple");
  connect("Gemini CLI MCP Client", "http://localhost:47823/oauth/callback");
  await page.goto(url + "/mem/connexions");
  assert.equal(await page.locator('[data-assistant="mistral"] .badge').innerText(), "Connecté", "Mistral web only");
  assert.equal(await page.locator('[data-assistant="gemini"] .badge').innerText(), "Connecté", "Gemini CLI only");
  assert.equal(await page.locator('[data-assistant="autre"] .badge').count(), 0, "none of these clients in Other");
  connect("Gemini", "https://gemini.google.com/apps/oauth/exemple");
  await page.goto(url + "/mem/connexions");
  assert.equal(await page.locator('[data-assistant="gemini"] .badge').innerText(), "2 connexions", "Gemini web added to Gemini CLI");
  assert.equal(await page.locator('[data-assistant="autre"] .badge').count(), 0, "Gemini web recognised on the card");
  connect("Carnet de terrain", "http://127.0.0.1:4100/callback");
  connect("Un outil au nom vraiment très long pour vérifier le retour à la ligne", "http://127.0.0.1:4200/callback", "read write deposit");
  await tour("connected");
  assert.equal(await page.locator('[data-assistant="chatgpt"] .badge').innerText(), "2 connexions");
  assert.equal(await page.locator('[data-assistant="autre"] .badge').innerText(), "2 connectées");
  assert.equal(await page.locator('[data-assistant="mistral"] .badge').innerText(), "Connecté");
  assert.equal(await page.locator('[data-assistant="gemini"] .badge').innerText(), "2 connexions");
  assert.equal(await page.locator('[data-assistant="codex"] .badge').count(), 0);

  await page.click('#applications [data-open="connecter-claude"]');
  await page.click('#connecter-claude form[action="/account/oauth/revoke"] button');
  await page.waitForLoadState("networkidle");
  assert.ok((await page.locator('[role="status"]').innerText()).includes("Accès retiré"));
  assert.equal(await page.locator('[data-assistant="claude"] .badge').count(), 0, "Claude is no longer connected");
  if (shots) await page.screenshot({ path: join(shots, "removed.png") });
  assert.deepEqual(errors, [], "browser errors");
  console.log("assistants: list, dialogs, connection and removal OK");
} finally {
  await browser?.close();
  server.kill();
  rmSync(dir, { recursive: true, force: true });
}
