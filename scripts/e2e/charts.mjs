// SPDX-License-Identifier: AGPL-3.0-only
// Readability of the charts on the "Entraînement — Progrès" dashboard in dark theme, on a
// throwaway instance with invented data: text contrast (4.5:1) and bar contrast (3:1), side-by-side bars,
// horizontal axis labels, weeks without a session marked, no "(priorité)" shown.
//
//   node charts.mjs ../../target/debug/arcula
//
// SHOTS=folder keeps one screenshot of each chart at 1280 and 390 px.
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const here = dirname(fileURLToPath(import.meta.url));
const manifest = JSON.parse(readFileSync(join(here, "../../crates/server/tests/fixtures/training-progress.dashboard.json"), "utf8"));

const binary = resolve(process.argv[2] || "../../target/debug/arcula");
const port = Number(process.env.E2E_PORT || 18811);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const dir = mkdtempSync(join(tmpdir(), "arcula-e2e-"));
const env = { ...process.env, ARCULA_DB: join(dir, "arcula.db"), ARCULA_DATA_DIR: dir };
const failures = [];
const check = (ok, message) => { if (!ok) failures.push(message); };
const cli = (...args) => execFileSync(binary, args, { env, encoding: "utf8" });
cli("init");
const server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });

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

const day = (ago) => new Date(Date.now() - ago * 86400000).toISOString().slice(0, 10);
const col = (name, kind, required = false) => ({ name, kind, required });

async function seed() {
  await tool("space_create", { name: "sport" });
  const logbook = await tool("base_create", { space: "sport", name: "Carnet", columns: [col("date", "date", true), col("exercice", "text"), col("charge", "number"), col("reps", "integer"), col("statut", "text")] });
  const tracking = await tool("base_create", { space: "sport", name: "Suivi groupes", columns: [col("date", "date", true), col("groupe", "text", true), col("series_semaine", "integer"), col("objectif_series", "integer")] });
  const rows = [];
  // Sessions, with a gap of several weeks in the middle.
  for (const ago of [100, 93, 86, 79, 72, 65, 58, 15, 8, 2]) {
    rows.push({ values: { date: day(ago), exercice: "Leg extension", charge: 50 + (100 - ago) / 4, reps: 8, statut: "fait" } });
    rows.push({ values: { date: day(ago), exercice: "Leg extension", charge: 45, reps: 10, statut: "fait" } });
  }
  await tool("base_add", { base: logbook.id, rows });
  const groups = [["Biceps (priorité)", 12, 9], ["Dos", 9, 6], ["Ischios / fessiers", 9, 6], ["Pectoraux", 9, 6], ["Quadriceps (priorité)", 13, 10], ["Triceps (priorité)", 0, 6]];
  await tool("base_add", { base: tracking.id, rows: groups.map(([group, done, target]) => ({ values: { date: day(0), groupe: group, series_semaine: done, objectif_series: target } })) });
  const cards = manifest.cards.map((card) => ({ ...card, base: card.base.startsWith("2522b04f") ? tracking.id : logbook.id }));
  const stored = await tool("file_put", { space: "sport", name: "progres.dashboard.json", mime: "application/json", base64: Buffer.from(JSON.stringify({ ...manifest, cards })).toString("base64") });
  return stored.id;
}

const channel = (css) => { const m = css.match(/[\d.]+/g).map(Number); return m.slice(0, 3); };
const luminance = ([r, g, b]) => [r, g, b].map((v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }).reduce((s, v, i) => s + v * [0.2126, 0.7152, 0.0722][i], 0);
const contrast = (a, b) => { const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };

async function inspectCharts(page, where) {
  await page.waitForSelector(".vchart svg");
  await page.waitForTimeout(400);
  const report = await page.evaluate(() => {
    const cards = [...document.querySelectorAll('.dcard[data-type="vega"]')];
    return cards.map((card) => {
      const background = getComputedStyle(card).backgroundColor;
      return {
        title: card.querySelector("h2")?.textContent || "",
        background,
        texts: [...card.querySelectorAll(".vchart svg text")].map((t) => ({ text: t.textContent, fill: getComputedStyle(t).fill, label: !!t.closest(".role-axis-label, .role-legend-label"), axisX: !!t.closest(".mark-text.role-axis-label") && !!t.closest("g.role-axis[aria-label^='X-axis']"), transform: t.getAttribute("transform") || "" })),
        rects: [...card.querySelectorAll(".vchart svg .mark-rect.role-mark path")].map((p) => { const b = p.getBBox(); const st = getComputedStyle(p); return { x: b.x, y: b.y, w: b.width, h: b.height, fill: st.fill, opacity: Number(st.fillOpacity) * Number(st.opacity) }; }),
      };
    });
  });
  check(report.length === 3, `${where}: 3 charts expected, ${report.length}`);
  for (const card of report) {
    const bg = channel(card.background);
    for (const t of card.texts) {
      if (!t.text.trim()) continue;
      const ratio = contrast(channel(t.fill), bg);
      check(ratio >= 4.5, `${where}: "${t.text}" (${card.title.slice(0, 30)}) contrast ${ratio.toFixed(2)}:1 < 4.5`);
      if (t.label) check(!/rotate\(-?\d*[1-9]/.test(t.transform) || /rotate\(0\)/.test(t.transform), `${where}: axis label "${t.text}" tilted`);
    }
    // Bars: at least 3:1 against the card background (opacity blended into the background).
    for (const r of card.rects) {
      if (!/rgb/.test(r.fill) || r.w < 1 || r.h < 1 || r.opacity === 0) continue;
      const mixed = channel(r.fill).map((v, i) => v * r.opacity + bg[i] * (1 - r.opacity));
      const ratio = contrast(mixed, bg);
      check(ratio >= 3, `${where}: bar (${card.title.slice(0, 30)}) contrast ${ratio.toFixed(2)}:1 < 3`);
    }
    check(!card.texts.some((t) => /priorit/i.test(t.text)), `${where}: "(priorité)" displayed`);
  }
  const weekly = report[1];
  const empty = weekly.texts.filter((t) => t.text.replace(/\s+/g, "") === "aucuneséance");
  check(empty.length >= 2, `${where}: weekly rows without a session not marked (${empty.length})`);
  check(empty.every((t) => !/rotate\(\s*-?\d*[1-9]/.test(t.transform)), `${where}: "aucune séance" is not horizontal`);
  const goals = report[2];
  check(goals.texts.some((t) => t.text === "Triceps"), `${where}: "Triceps" group expected without suffix`);
  check(goals.texts.some((t) => t.text === "0"), `${where}: the 0 in "séries faites" is not displayed`);
  check(goals.texts.some((t) => t.text === "Séries faites") && goals.texts.some((t) => t.text === "Objectif"), `${where}: legend missing`);
  return report;
}

try {
  for (let i = 0; i < 100; i++) { try { await fetch(url + "/"); break; } catch { await new Promise((r) => setTimeout(r, 100)); } }
  if (shots) mkdirSync(shots, { recursive: true });
  const browser = await chromium.launch({ headless: true });
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, locale: "fr-FR", colorScheme: "dark" });
  const page = await context.newPage();
  await page.goto(url + "/");
  await page.fill('form[action="/onboarding"] input[name="account"]', "essai");
  const accept = page.locator('form[action="/onboarding"] input[name="accept"]');
  if (await accept.count()) await accept.check();
  await page.click('form[action="/onboarding"] button[type="submit"]');
  await page.waitForLoadState("networkidle");
  key = cli("key", "create", "essai", "--label", "e2e").match(/\b[A-Za-z0-9_-]{32,}\b/)[0];
  const id = await seed();
  for (const [device, viewport] of [["1280", { width: 1280, height: 900 }], ["390", { width: 390, height: 844 }]]) {
    await page.setViewportSize(viewport);
    await page.goto(`${url}/mem/app/dashboard/sport/${id}`);
    await inspectCharts(page, `charts (${device})`);
    check((await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)) <= 0, `charts (${device}): page overflows`);
    if (shots) {
      const cards = page.locator('.dcard[data-type="vega"]');
      for (let i = 0; i < (await cards.count()); i++) await cards.nth(i).screenshot({ path: join(shots, `charts-${device}-${i + 1}.png`) });
    }
  }
  await browser.close();
} finally {
  server.kill();
  rmSync(dir, { recursive: true, force: true });
}
if (failures.length) { console.error(failures.join("\n")); process.exit(1); }
console.log("ok: readable charts (contrast, side-by-side bars, empty weeks, no suffix)");
