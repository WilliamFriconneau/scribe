// SPDX-License-Identifier: AGPL-3.0-only
// Loading figures of the interface on a phone-sized window and a slow link, with invented data:
// requests, bytes on the wire and time until the network is quiet, for a first visit, a reload and
// a change of folder. It prints figures and asserts nothing.
//
//   node perf-load.mjs ../../target/release/scribe
//   E2E_PORT, PLAYWRIGHT_PATH as in the other scripts; RTT_MS (150) and DOWN_KBPS (4000) set the link
import { skipOnboarding } from "./skip-onboarding.mjs";
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import { randomBytes } from "node:crypto";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/scribe");
const port = Number(process.env.E2E_PORT || 18871);
const url = `http://127.0.0.1:${port}`;
const rtt = Number(process.env.RTT_MS || 150);
const down = Number(process.env.DOWN_KBPS || 4000);
const SECRET = randomBytes(18).toString("hex");
const dir = mkdtempSync(join(tmpdir(), "scribe-perf-"));
const env = { ...process.env, ARCULA_DB: join(dir, "arcula.db"), ARCULA_DATA_DIR: dir, ARCULA_BOTS: "1", ARCULA_BOTS_AUTH: "local", ARCULA_BOTS_LOCAL_TOKEN: SECRET, ARCULA_BOTS_LOCAL_ACCOUNT: "essai", ARCULA_BOTS_GENERAL_SPACE: "assistants" };
const cli = (...args) => execFileSync(binary, args, { env, encoding: "utf8" });
cli("init");
cli("account", "create", "essai");
const key = cli("key", "create", "essai", "--label", "perf").match(/\b[A-Za-z0-9_-]{32,}\b/)[0];
const server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "ignore"] });
await new Promise((r) => setTimeout(r, 2000));

async function tool(name, args) {
  for (;;) {
    const response = await fetch(`${url}/mcp`, { method: "POST", headers: { authorization: `Bearer ${key}`, "content-type": "application/json" }, body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } }) });
    if (response.status === 429) { await new Promise((r) => setTimeout(r, 1000)); continue; }
    const { result } = await response.json();
    if (result.isError) throw new Error(`${name}: ${result.content[0].text}`);
    return result;
  }
}

// 3 roots, 15 projects each, 8 folders in each project: 408 folders, and notes in the first one.
await tool("space_create", { name: "assistants", label: "Assistants" });
const roots = ["home", "work", "club"];
let folders = 1;
for (const root of roots) {
  await tool("space_create", { name: root, label: `Invented ${root}` });
  folders += 1;
  for (let p = 0; p < Number(process.env.PROJECTS || 8); p += 1) {
    await tool("space_create", { name: `${root}-p${p}`, label: `Project ${p}`, parent: root });
    folders += 1;
    for (let s = 0; s < 5; s += 1) {
      await tool("space_create", { name: `${root}-p${p}-s${s}`, label: `Part ${s}`, parent: `${root}-p${p}` });
      folders += 1;
    }
  }
}
for (let n = 0; n < Number(process.env.NOTES || 150); n += 1) {
  await tool("remember", { space: n % 3 === 0 ? "home" : `home-p${n % 8}`, text: `Invented note ${n}: ${randomBytes(24).toString("hex")} about the garden shed.` });
}

const browser = skipOnboarding(await chromium.launch());
try {
  // A first visit: a fresh window, empty cache, on the slow link from the start.
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, locale: "fr-FR", reducedMotion: "reduce", isMobile: true, hasTouch: true });
  const page = await context.newPage();
  const cdp = await context.newCDPSession(page);
  await cdp.send("Network.enable");
  await cdp.send("Network.emulateNetworkConditions", { offline: false, latency: rtt, downloadThroughput: (down * 1000) / 8, uploadThroughput: 125000 });
  const seen = new Map();
  cdp.on("Network.requestWillBeSent", (e) => seen.set(e.requestId, { url: e.request.url.replace(url, ""), start: e.timestamp, bytes: 0, cached: false }));
  cdp.on("Network.requestServedFromCache", (e) => { const r = seen.get(e.requestId); if (r) r.cached = true; });
  cdp.on("Network.loadingFinished", (e) => { const r = seen.get(e.requestId); if (r) { r.bytes = e.encodedDataLength; r.ms = Math.round((e.timestamp - r.start) * 1000); } });
  const measure = async (name, action) => {
    seen.clear();
    const start = Date.now();
    await action();
    await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
    await page.waitForLoadState("networkidle");
    await page.waitForTimeout(800);
    const quiet = Date.now() - start - 800;
    const done = [...seen.values()];
    const sent = done.filter((r) => !r.cached);
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    console.log(`${name}: ${sent.length} requests sent (${done.length - sent.length} from cache), ${Math.round(sent.reduce((a, r) => a + r.bytes, 0) / 1024)} KiB, quiet after ${quiet} ms, side overflow ${overflow} px`);
    for (const r of done.filter((r) => r.url.startsWith("/api/")).sort((a, b) => (b.ms || 0) - (a.ms || 0)).slice(0, 5)) console.log(`    ${r.url.slice(0, 80)}  ${Math.round(r.bytes / 1024)} KiB  ${r.ms} ms`);
  };
  console.log(`${folders} folders, link ${down} kbit/s, round trip ${rtt} ms`);
  await measure("first visit", () => page.goto(`${url}/#token=${SECRET}`, { waitUntil: "load" }));
  await measure("reload", () => page.reload({ waitUntil: "load" }));
  await measure("change of folder", () => page.evaluate((hash) => { location.hash = hash; }, process.env.FOLDER_HASH || "#/f/home-p1/memory"));
  console.log("    address", await page.evaluate(() => location.hash), "|", (await page.locator("main").first().innerText().catch(() => "")).replace(/\s+/g, " ").slice(0, 160));
} finally {
  await browser.close();
  server.kill();
  rmSync(dir, { recursive: true, force: true });
}
