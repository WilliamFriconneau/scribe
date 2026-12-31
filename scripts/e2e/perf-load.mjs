// SPDX-License-Identifier: AGPL-3.0-only
// Loading and API figures of the Scribe 2 interface at phone size on a slow link, with invented
// data at scale (hundreds of folders, thousands of notes, a long chat, many todo cards).
//
//   PLAYWRIGHT_PATH=/path/to/playwright node perf-load.mjs ../../target/debug/scribe
//   E2E_PORT, RTT_MS (150), DOWN_KBPS (4000), SCRIBE_UI_DIR, PROJECTS, NOTES, CHAT_MESSAGES,
//   TODO_ITEMS, LAWS, FILES, APPROVALS.
// Prints figures and asserts nothing. Every API call of each scenario is listed with its decoded
// size, server time (direct replay), client time and offset; calls above 300 ms or 100 KiB and
// sequential calls (a request that starts after another one finished) are flagged.
import { skipOnboarding } from "./skip-onboarding.mjs";
import { startLargeInstance } from "./perf-fixture.mjs";
import { createRequire } from "node:module";
import { resolve } from "node:path";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/scribe");
const rtt = Number(process.env.RTT_MS || 150);
const down = Number(process.env.DOWN_KBPS || 4000);

const instance = await startLargeInstance(binary, { port: Number(process.env.E2E_PORT || 18871) });
const { url, token } = instance;
// The fixture fills this folder; code that runs in the page receives it as an argument.
const H = "home";
console.log(
  `seeded in ${instance.seedMs} ms: ${instance.folders} folders, ${instance.notes} notes, ${instance.chat} messages, ${instance.todos} tasks, ${instance.laws} laws, ${instance.files} files, ${instance.approvals} approvals`,
);
console.log(`link ${down} kbit/s, round trip ${rtt} ms, window 390x844 touch`);

// Direct replay of a GET call, without the slow link: server time and decoded body size.
const replayCache = new Map();
async function replay(path) {
  if (replayCache.has(path)) return replayCache.get(path);
  const started = performance.now();
  let response;
  try {
    response = await fetch(`${url}${path}`, { headers: { authorization: `Bearer ${instance.secret}` } });
  } catch (error) {
    const result = { status: 0, ms: 0, bytes: 0, error: String(error) };
    replayCache.set(path, result);
    return result;
  }
  const body = await response.arrayBuffer();
  const result = { status: response.status, ms: Math.round((performance.now() - started) * 10) / 10, bytes: body.byteLength };
  replayCache.set(path, result);
  return result;
}

const browser = skipOnboarding(await chromium.launch());
let totalFlags = 0;
let totalWaterfalls = 0;
try {
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    locale: "fr-FR",
    reducedMotion: "reduce",
    isMobile: true,
    hasTouch: true,
    colorScheme: "light",
  });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const cdp = await context.newCDPSession(page);
  await cdp.send("Network.enable");
  await cdp.send("Network.emulateNetworkConditions", {
    offline: false,
    latency: rtt,
    downloadThroughput: (down * 1000) / 8,
    uploadThroughput: 125000,
  });

  // All requests (for the visit/reload figures) and API calls of the current scenario.
  let current = null;
  const allSeen = new Map();
  cdp.on("Network.requestWillBeSent", (event) => {
    const urlText = event.request.url.replace(url, "");
    const row = { url: urlText, start: performance.now(), bytes: 0, cached: false, method: event.request.method, api: urlText.startsWith("/api/bots/v1/") };
    allSeen.set(event.requestId, row);
    if (row.api && current) current.calls.set(event.requestId, row);
  });
  cdp.on("Network.requestServedFromCache", (event) => {
    const row = allSeen.get(event.requestId);
    if (row) row.cached = true;
  });
  cdp.on("Network.responseReceived", (event) => {
    const row = allSeen.get(event.requestId);
    if (row) {
      row.status = event.response.status;
      row.mime = event.response.mimeType;
    }
  });
  cdp.on("Network.loadingFinished", (event) => {
    const row = allSeen.get(event.requestId);
    if (row) {
      row.bytes = event.encodedDataLength;
      row.end = performance.now();
    }
  });
  cdp.on("Network.loadingFailed", (event) => {
    const row = allSeen.get(event.requestId);
    if (row) {
      row.failed = event.errorText;
      row.end = performance.now();
    }
  });

  const settle = async (ms = 450) => {
    await page.waitForLoadState("networkidle").catch(() => {});
    await page.waitForTimeout(ms);
  };

  async function scenario(name, action, { waitFor = null, settleMs = 450 } = {}) {
    allSeen.clear();
    const started = performance.now();
    current = { name, started, calls: new Map() };
    await action();
    if (waitFor) await page.locator(waitFor).first().waitFor({ state: "visible", timeout: 8000 }).catch(() => {});
    await settle(settleMs);
    const quiet = Math.round(performance.now() - started - settleMs);
    const all = [...allSeen.values()];
    const sent = all.filter((r) => !r.cached && !r.url.startsWith("data:"));
    const calls = [...current.calls.values()].filter((r) => r.start >= started - 5).sort((a, b) => a.start - b.start);
    current = null;
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    console.log(
      `\n== ${name}: ${sent.length} requests sent (${all.length - sent.length} cached), ${Math.round(sent.reduce((a, r) => a + r.bytes, 0) / 1024)} KiB on the wire, quiet after ${quiet} ms, side overflow ${overflow} px, ${calls.length} API calls`,
    );
    const rows = [];
    for (const call of calls) {
      const path = call.url;
      const isGet = call.method === "GET";
      const direct = isGet ? await replay(path) : { status: call.status || 0, ms: null, bytes: null };
      const clientMs = call.end ? Math.round(call.end - call.start) : null;
      const offset = Math.round(call.start - started);
      const size = direct.bytes ?? call.bytes ?? 0;
      const flags = [];
      if (direct.ms !== null && direct.ms > 300) flags.push("SLOW");
      if (size > 100 * 1024) flags.push("BIG");
      if (flags.length) totalFlags += 1;
      rows.push({ path, method: call.method, status: direct.status || call.status, size, serverMs: direct.ms, clientMs, offset, flags });
    }
    // Print reads first by start order, every call.
    for (const row of rows) {
      const sizeText = row.size > 1024 * 1024 ? `${(row.size / 1024 / 1024).toFixed(1)} MiB` : `${(row.size / 1024).toFixed(1)} KiB`;
      const server = row.serverMs === null ? "   -" : String(Math.round(row.serverMs)).padStart(4);
      const client = row.clientMs === null ? "    -" : String(row.clientMs).padStart(5);
      console.log(`  +${String(row.offset).padStart(5)} ms  ${sizeText.padStart(8)}  server ${server} ms  client ${client} ms  ${row.status}  ${row.method} ${row.path}${row.flags.length ? `  [${row.flags.join(",")}]` : ""}`);
    }
    // Request waterfalls: an API request that starts right after another one finished.
    const water = [];
    for (let at = 1; at < calls.length; at += 1) {
      const prev = calls[at - 1];
      const next = calls[at];
      if (!prev.end || !next.start) continue;
      const gap = next.start - prev.end;
      if (gap >= -5 && gap <= 250) water.push({ from: prev.url, to: next.url, gap: Math.round(gap) });
    }
    if (water.length) {
      totalWaterfalls += water.length;
      console.log(`  waterfall (${water.length}):`);
      for (const item of water) console.log(`    ${item.from.slice(0, 90)}  ->  ${item.to.slice(0, 90)}  (+${item.gap} ms after previous end)`);
    }
    const flagged = rows.filter((row) => row.flags.length);
    if (flagged.length) {
      console.log(`  flagged above 300 ms or 100 KiB (${flagged.length}):`);
      for (const row of flagged) console.log(`    [${row.flags.join(",")}] ${row.method} ${row.path} (${(row.size / 1024).toFixed(1)} KiB, server ${row.serverMs} ms)`);
    }
    return rows;
  }

  await scenario("first visit", () => page.goto(token, { waitUntil: "load" }), { waitFor: "#app .sidebar" });
  await scenario("reload", () => page.reload({ waitUntil: "load" }), { waitFor: "#app .sidebar" });
  await scenario("folder change (home-p0 memory)", async () => {
    await page.evaluate(() => {
      location.hash = "#/f/home-p0/memory";
    });
  }, { waitFor: ".mem-root" });
  await scenario("chat (long thread)", async () => {
    await page.evaluate((h) => {
      location.hash = `#/f/${h}/chat`;
    }, H);
  }, { waitFor: ".msg-wrap" });
  await scenario("memory (home, thousands of notes)", async () => {
    await page.evaluate((h) => {
      location.hash = `#/f/${h}/memory`;
    }, H);
  }, { waitFor: ".mem-root" });
  await scenario("files (home, many files)", async () => {
    await page.evaluate((h) => {
      location.hash = `#/f/${h}/files`;
    }, H);
  }, { waitFor: ".files-root" });
  await scenario("todo (home, many cards)", async () => {
    await page.evaluate((h) => {
      location.hash = `#/f/${h}/todo`;
    }, H);
  }, { waitFor: ".todo-root" });
  await scenario("laws (home, many lines)", async () => {
    await page.evaluate((h) => {
      location.hash = `#/f/${h}/laws`;
    }, H);
  }, { waitFor: ".laws-root" });
  await scenario("config (home)", async () => {
    await page.evaluate((h) => {
      location.hash = `#/f/${h}/config`;
    }, H);
  }, { waitFor: ".cfg-root" });
  await scenario("status (home)", async () => {
    await page.evaluate((h) => {
      location.hash = `#/f/${h}/status`;
    }, H);
  }, { waitFor: ".module-root.live, .live-state" });
  await scenario("search (query 'invented')", async () => {
    await page.evaluate(() => {
      location.hash = "#/";
    });
    await page.locator(".side-search button, .tv-search input").first().click();
    await page.locator(".palette .entry").waitFor({ state: "visible" });
    current = { name: "search", started: performance.now(), calls: new Map() };
    await page.locator(".palette .entry").fill("invented");
    await page.waitForTimeout(700);
  }, { waitFor: ".palette-list .cp-item" });
  await scenario("approvals", async () => {
    await page.keyboard.press("Escape");
    await page.evaluate(() => {
      location.hash = "#/approvals";
    });
  }, { waitFor: ".approvals, .ap-card, .page" });
  await scenario("all files page", async () => {
    await page.evaluate(() => {
      location.hash = "#/files";
    });
  }, { waitFor: ".all-files, .page" });
  await scenario("settings", async () => {
    await page.evaluate(() => {
      location.hash = "#/settings";
    });
  }, { waitFor: ".set-page" });
  console.log(`\npage errors: ${errors.length}${errors.length ? ` (${errors.slice(0, 3).join(" | ")})` : ""}`);
  console.log(`flagged API calls above 300 ms or 100 KiB: ${totalFlags}; sequential API chains: ${totalWaterfalls}`);
} finally {
  await browser.close();
  await instance.stop();
}
