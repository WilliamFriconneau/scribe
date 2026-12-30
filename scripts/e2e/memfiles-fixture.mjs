// SPDX-License-Identifier: AGPL-3.0-only
// Throwaway instance with invented data for the memory, files and search screens:
// folders on six levels, a folder with 8800 notes, hostile titles, files of every kind,
// a table and a folder linked to a repository copy. Nothing here is real data.
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { randomBytes } from "node:crypto";

// 1x1 PNG, a minimal one page PDF and some text
const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
const PDF = Buffer.from("%PDF-1.1\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF").toString("base64");
const b64 = (text) => Buffer.from(text).toString("base64");

export async function startInstance(binary, { port = 18830, notes = 8800 } = {}) {
  const secret = randomBytes(18).toString("hex");
  const dir = mkdtempSync(join(tmpdir(), "scribe-memfiles-"));
  const env = { ...process.env, ARCULA_DB: join(dir, "arcula.db"), ARCULA_DATA_DIR: dir, ARCULA_BOTS: "1", ARCULA_BOTS_AUTH: "local", ARCULA_BOTS_LOCAL_TOKEN: secret, ARCULA_BOTS_LOCAL_ACCOUNT: "essai", ARCULA_BOTS_GENERAL_SPACE: "assistants", SCRIBE_UI_DIR: process.env.SCRIBE_UI_DIR || "" };
  const cli = (...args) => execFileSync(binary, args, { env, encoding: "utf8" });
  cli("init");
  cli("account", "create", "essai");
  const key = cli("key", "create", "essai", "--label", "e2e").match(/\b[A-Za-z0-9_-]{32,}\b/)[0];
  const code = join(dir, "code", "essai");
  mkdirSync(code, { recursive: true });
  const files = {};
  for (let at = 0; at < 60; at += 1) files[`src/module${at % 6}/file${at}.rs`] = "fn main() {}\n".repeat(5 + ((at * 37) % 300));
  writeFileSync(join(code, "demo.json"), JSON.stringify({ name: "demo", revision: "a41f3c2d9e", date: 1767000000, files, skipped: { secret: 0, large: 0, unreadable: 0 }, config: "" }));
  execFileSync("sqlite3", [join(dir, "arcula.db"), "INSERT OR REPLACE INTO settings(key,value) VALUES('code:essai:work-alpha','demo')"]);
  const server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
  const url = `http://127.0.0.1:${port}`;
  for (let at = 0; at < 50; at += 1) {
    try { if ((await fetch(`${url}/healthz`)).ok) break; } catch { /* starting */ }
    await new Promise((r) => setTimeout(r, 200));
  }
  async function tool(name, args) {
    const response = await fetch(`${url}/mcp`, { method: "POST", headers: { authorization: `Bearer ${key}`, "content-type": "application/json" }, body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } }) });
    const { result } = await response.json();
    if (result.isError) throw new Error(`${name}: ${result.content[0].text}`);
    return JSON.parse(result.content[0].text);
  }
  const FOLDERS = [
    ["household", "Household"], ["household-garden", "Garden", "household"], ["household-bed", "Spring vegetable bed", "household-garden"],
    ["household-kitchen", "Kitchen", "household"], ["empty", "Empty folder"],
    ["work", "Work"], ["work-projects", "Projects", "work"], ["work-alpha", "Alpha", "work-projects"],
    ["work-alpha-doc", "Documentation", "work-alpha"], ["work-alpha-doc-api", "Programming interface", "work-alpha-doc"],
    ["work-alpha-doc-api-v2", "Version two of the programming interface", "work-alpha-doc-api"],
    ["journal", "Journal"], ["assistants", "Assistants"],
    ["personal", "A folder whose name is deliberately very very long to check the truncation in the tree and in the breadcrumb"],
    ...Array.from({ length: 40 }, (_, at) => [`folder-${at}`, `Folder ${String(at).padStart(2, "0")}`, "personal"]),
  ];
  for (const [name, label, parent] of FOLDERS) await tool("space_create", { name, label, ...(parent ? { parent } : {}) });
  const long = (n, word = "word") => Array.from({ length: n }, (_, at) => `${word}${at}`).join(" ");
  const seeded = [
    ["household-garden", "Tomatoes: sow under glass in March\nPlant out after the last frost, keep 60 cm between plants, water at the foot only.", ["garden", "calendar"]],
    ["household-garden", "Repotting the olive tree\nUse a mix of two thirds soil and one third gravel. Do it in spring, not before the frost has gone.", ["garden"]],
    ["household-garden", "Café, thé et crème : liste des courses de l'été\nDes éléphants roses ? Non, des œufs frais, du lait et de la crème épaisse.", ["courses", "été"]],
    ["household-bed", `${"A title that goes on and on ".repeat(11)}\nBody of the note with the hostile title above.`, ["hostile"]],
    ["household-bed", `${"x".repeat(300)}\nA 300-character unbreakable title.`, ["hostile"]],
    ["household-kitchen", "Bread recipe\n500 g flour, 350 g water, 10 g salt, 100 g starter.\n\nBake 45 minutes at 240 degrees.", ["recipe", "bread"]],
    ["work-alpha", "Release checklist\n- tag\n- changelog\n- announce", ["release", "etat"]],
    ["work-alpha-doc-api", "Endpoint list\nGET /things, POST /things", ["api"]],
    ["work-alpha-doc-api-v2", "Breaking changes in version two\nPagination is now cursor based.", ["api", "release"]],
  ];
  for (const [space, text, tags] of seeded) await tool("remember", { space, text, tags, allow_personal: true });
  const pinned = (await tool("list", { space: "household-garden" })).items?.[0]?.id;
  if (pinned) await tool("pin", { id: pinned, pinned: true });
  // 8800 notes in one folder, in chunks
  const started = Date.now();
  for (let from = 0; from < notes; from += 200) {
    const batch = Array.from({ length: Math.min(200, notes - from) }, (_, at) => {
      const n = from + at;
      return { text: `Journal entry ${n}: ${["walk", "reading", "meeting", "cooking", "repair"][n % 5]} number ${n}\n${long(8 + (n % 30), `w${n}x`)}`, tags: [`t${n % 7}`, n % 11 === 0 ? "special" : "common"] };
    });
    await tool("remember_many", { space: "journal", notes: batch, force: true, allow_personal: true });
  }
  const seedMs = Date.now() - started;
  // files in several folders
  const put = (space, name, base64, mime) => tool("file_put", { space, name, base64, mime });
  await put("household-garden", "plan.png", PNG, "image/png");
  await put("household-garden", "seed catalogue.pdf", PDF, "application/pdf");
  await put("household-garden", "notes.txt", b64("Plain text file\nsecond line, with accents: éàù\n"), "text/plain");
  await put("household-garden", "harvest.csv", b64("name,kg\ntomato,12\ncourgette,7\n"), "text/csv");
  await put("household-garden", `${"a-very-long-file-name-".repeat(12)}end.txt`, b64("long name"), "text/plain");
  await put("household-bed", "bed-photo.png", PNG, "image/png");
  await put("household-kitchen", "bread.txt", b64("bread"), "text/plain");
  await put("work-alpha", "design.pdf", PDF, "application/pdf");
  await put("work-alpha", "model.stl", b64("solid x\nendsolid x\n"), "model/stl");
  await put("work-alpha-doc-api", "spec.txt", b64("spec"), "text/plain");
  await put("work", "budget.csv", b64("a,b\n1,2\n"), "text/csv");
  await put("household-kitchen", "archive.zip", b64("PK"), "application/zip");
  for (let at = 0; at < 80; at += 1) await put("household-garden", `bulk-${String(at).padStart(3, "0")}.txt`, b64(`bulk ${at}`), "text/plain");
  // a table
  await tool("base_create", { space: "household-garden", name: "Harvest log", columns: [{ name: "plant", kind: "text" }, { name: "kg", kind: "number" }, { name: "date", kind: "date" }] });
  const bases = await tool("base_list", { space: "household-garden" });
  const baseId = (Array.isArray(bases) ? bases : bases.items || []).find((b) => b.name === "Harvest log")?.id;
  if (baseId) await tool("base_add", { base: baseId, rows: Array.from({ length: 30 }, (_, at) => ({ values: { plant: `Plant ${at}`, kg: at / 2, date: "2026-07-01" } })) });
  return {
    url, secret, key, dir, tool, seedMs,
    token: `${url}/#token=${secret}`,
    stop() { server.kill(); rmSync(dir, { recursive: true, force: true }); },
  };
}

if (process.argv[1].endsWith("memfiles-fixture.mjs")) {
  const instance = await startInstance(resolve(process.argv[2]), { port: Number(process.env.E2E_PORT || 18830), notes: Number(process.env.NOTES || 8800) });
  console.log(`seeded in ${instance.seedMs} ms\n${instance.token}`);
  process.on("SIGINT", () => { instance.stop(); process.exit(0); });
  await new Promise(() => {});
}
