// SPDX-License-Identifier: AGPL-3.0-only
// End-to-end migration check for one list of laws on a throwaway database with invented data.
// An older binary seeds truths and laws, the new binary opens the same database (additive
// migration), then the older binary opens the migrated copy again and answers /healthz.
//
//   node laws-migration.mjs <new-binary> <old-binary>
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { randomBytes } from "node:crypto";

const freshBinary = resolve(process.argv[2]);
const oldBinary = resolve(process.argv[3]);
const port = Number(process.env.E2E_PORT || 18876);
const url = `http://127.0.0.1:${port}`;
const SECRET = randomBytes(18).toString("hex");
const root = process.env.E2E_TMP || "/var/tmp";
const dir = mkdtempSync(join(root, "scribe-laws-migration-"));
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
const cli = (binary, ...args) => execFileSync(binary, args, { env, encoding: "utf8" });

const failures = [];
let checks = 0;
const ok = (condition, message) => {
  checks += 1;
  if (!condition) failures.push(message);
};

let server;
async function start(binary) {
  server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
  for (let at = 0; at < 100; at += 1) {
    try {
      const response = await fetch(`${url}/healthz`);
      if (response.ok) return response;
    } catch { /* not up yet */ }
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`server did not start: ${binary}`);
}
async function stop() {
  if (!server) return;
  const done = new Promise((r) => server.once("exit", r));
  server.kill();
  await done;
  server = null;
}

let key;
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

let csrf = null;
async function api(method, path, body) {
  const headers = { authorization: `Bearer ${SECRET}`, accept: "application/json" };
  if (body !== undefined) headers["content-type"] = "application/json";
  if (method !== "GET") {
    if (!csrf) csrf = (await (await fetch(`${url}/api/bots/v1/session`, { headers })).json()).csrf;
    headers["x-csrf-token"] = csrf;
  }
  const response = await fetch(`${url}/api/bots/v1/${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await response.text();
  const json = text ? JSON.parse(text) : null;
  if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${text.slice(0, 200)}`);
  return json;
}

try {
  cli(oldBinary, "init");
  cli(oldBinary, "account", "create", "essai");
  key = cli(oldBinary, "key", "create", "essai", "--label", "e2e").match(/\b[A-Za-z0-9_-]{32,}\b/)[0];

  // ---- seed an old database with invented data through the old binary ---------------------
  await start(oldBinary);
  await tool("space_create", { name: "assistants", label: "Assistants" });
  await tool("space_create", { name: "household", label: "Household" });
  await tool("space_create", { name: "garden", label: "Garden", parent: "household" });
  const add = (space, kind, text, extra = {}) => api("POST", `spaces/${space}/laws/items`, { kind, text, ...extra }).then((r) => r.item);
  const generalLaw = await add("assistants", "law", "General law: never invent a source.", { title: "General law", source: "invented-general" });
  const generalTruth = await add("assistants", "truth", "General fact: the household speaks French.", { title: "General fact", source: "invented-general" });
  const houseTruth = await add("household", "truth", "Household fact: heating is electric.", { title: "Heating", source: "invented-house" });
  const ownLaw = await add("garden", "law", "Garden law: water in the evening.", { title: "Water", source: "invented-garden" });
  const ownTruth = await add("garden", "truth", "Garden fact: the soil is clay.", { title: "Soil", source: "invented-garden" });
  await api("POST", "spaces/garden/laws/exceptions", { target_space: "household", target_item: houseTruth.id, reason: "No heating in the greenhouse." });
  const oldGarden = (await api("GET", "spaces/garden/laws")).effective;
  const oldOwnTruth = oldGarden.truths.find((entry) => entry.id === ownTruth.id);
  const oldHouseTruth = oldGarden.excepted.find((entry) => entry.entry.id === houseTruth.id)?.entry;
  ok(oldGarden.truths.length === 2 && oldGarden.excepted.length === 1, "old binary seeds truths and one exception");
  ok(oldOwnTruth && oldOwnTruth.title === "Soil" && oldOwnTruth.source === "invented-garden" && typeof oldOwnTruth.order === "number", "old truth keeps its title, source and order before migration");
  await stop();

  // ---- the new binary opens the database and migrates truth rows to laws ------------------
  await start(freshBinary);
  const migrated = (await api("GET", "spaces/garden/laws")).effective;
  ok(!("truths" in migrated), "new binary has a single law list");
  const migratedOwn = migrated.laws.filter((entry) => entry.owner === "garden");
  ok(migratedOwn.some((entry) => entry.id === ownTruth.id && entry.text === ownTruth.text), "the former truth is a law with the same text");
  const ownAfter = migratedOwn.find((entry) => entry.id === ownTruth.id);
  ok(ownAfter && ownAfter.title === oldOwnTruth.title && ownAfter.source === oldOwnTruth.source && ownAfter.order === oldOwnTruth.order, "former truth keeps title, source and order");
  ok(ownAfter && ownAfter.created_at === oldOwnTruth.created_at && ownAfter.version === oldOwnTruth.version + 1, "former truth keeps its history and gains one version");
  ok(migrated.laws.some((entry) => entry.id === generalTruth.id) && migrated.laws.some((entry) => entry.id === generalLaw.id), "general laws and former general truths are all listed");
  ok(migrated.excepted.some((entry) => entry.entry.id === houseTruth.id && entry.reason === "No heating in the greenhouse."), "the exception still targets the inherited former truth");
  ok(oldHouseTruth && !migrated.laws.some((entry) => entry.id === houseTruth.id) && migrated.excepted.some((entry) => entry.entry.id === houseTruth.id), "the excepted former truth stays out of the list");
  const gardenPrompt = (await api("GET", "spaces/garden/laws")).text;
  ok(gardenPrompt.includes("Garden fact: the soil is clay.") && !gardenPrompt.includes("Household fact: heating is electric."), "the prompt carries former truths as laws and respects the exception");
  await stop();

  // ---- reopening the new binary changes nothing (idempotent) -------------------------------
  await start(freshBinary);
  const again = (await api("GET", "spaces/garden/laws")).effective;
  const ownAgain = again.laws.find((entry) => entry.id === ownTruth.id);
  ok(ownAgain && ownAgain.version === ownAfter.version && again.laws.length === migrated.laws.length, "opening the migrated database again changes nothing");
  await stop();

  // ---- the older binary starts and answers /healthz on the migrated copy -------------------
  const health = await start(oldBinary);
  ok(health.status === 200, "the older binary answers /healthz on the migrated database");
  const oldAfter = (await api("GET", "spaces/garden/laws")).effective;
  ok(oldAfter.laws.some((entry) => entry.id === ownTruth.id && entry.text === ownTruth.text), "the older binary shows a former truth in its Laws list");
  ok(oldAfter.truths.length === 0, "the older binary shows no truth left in its Truths list");
  ok(oldAfter.notices.some((notice) => notice.code === "law_exception_ignored"), "the older binary reports the former truth exception as a law exception with no effect");
  const shown = {
    health: health.status,
    old_laws: oldAfter.laws.map((entry) => `${entry.owner}:${entry.text}`),
    old_truths: oldAfter.truths.map((entry) => entry.text),
    old_excepted: oldAfter.excepted.map((entry) => entry.entry.text),
    old_notices: oldAfter.notices.map((notice) => notice.message),
  };
  console.log(JSON.stringify(shown));
  await stop();
} finally {
  await stop();
  rmSync(dir, { recursive: true, force: true });
}

console.log(`${checks} checks, ${failures.length} failures`);
for (const failure of failures) console.log(` - ${failure}`);
process.exit(failures.length ? 1 : 0);
