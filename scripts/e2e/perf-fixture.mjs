// SPDX-License-Identifier: AGPL-3.0-only
// Throwaway instance with invented data at scale for the performance and phone checks:
// hundreds of folders, thousands of notes, a long chat thread, many todo cards, laws,
// files, a table and a few pending approvals. Nothing here is real data.
import { spawn, execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import { randomBytes } from "node:crypto";
import { DatabaseSync } from "node:sqlite";

const require = createRequire(import.meta.url);

const words = (n, seed = "word") => Array.from({ length: n }, (_, at) => `${seed}${at}`).join(" ");

export async function startLargeInstance(binaryArg, options = {}) {
  const binary = resolve(binaryArg || "../../target/debug/scribe");
  const port = Number(options.port || process.env.E2E_PORT || 18871);
  const projects = Number(options.projects ?? process.env.PROJECTS ?? 12);
  const notes = Number(options.notes ?? process.env.NOTES ?? 2400);
  const chat = Number(options.chat ?? process.env.CHAT_MESSAGES ?? 400);
  const todos = Number(options.todos ?? process.env.TODO_ITEMS ?? 200);
  const laws = Number(options.laws ?? process.env.LAWS ?? 120);
  const files = Number(options.files ?? process.env.FILES ?? 100);
  const approvals = Number(options.approvals ?? process.env.APPROVALS ?? 8);

  const secret = randomBytes(18).toString("hex");
  const dir = mkdtempSync(join(tmpdir(), "scribe-perf-"));
  const env = {
    ...process.env,
    ARCULA_DB: join(dir, "arcula.db"),
    ARCULA_DATA_DIR: dir,
    ARCULA_BOTS: "1",
    ARCULA_BOTS_AUTH: "local",
    ARCULA_BOTS_LOCAL_TOKEN: secret,
    ARCULA_BOTS_LOCAL_ACCOUNT: "essai",
    ARCULA_BOTS_GENERAL_SPACE: "assistants",
  };
  if (process.env.SCRIBE_UI_DIR) env.SCRIBE_UI_DIR = process.env.SCRIBE_UI_DIR;
  const cli = (...args) => execFileSync(binary, args, { env, encoding: "utf8" });
  cli("init");
  cli("account", "create", "essai");
  const key = cli("key", "create", "essai", "--label", "perf").match(/\b[A-Za-z0-9_-]{32,}\b/)[0];
  const url = `http://127.0.0.1:${port}`;

  let server = null;
  const startServer = async () => {
    server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
    for (let at = 0; at < 100; at += 1) {
      try {
        if ((await fetch(`${url}/healthz`)).ok) return;
      } catch {
        /* starting */
      }
      await new Promise((r) => setTimeout(r, 150));
    }
    throw new Error("the test server did not answer /healthz");
  };
  const stopServer = async () => {
    if (!server) return;
    const done = new Promise((r) => server.once("exit", r));
    server.kill("SIGTERM");
    await Promise.race([done, new Promise((r) => setTimeout(r, 3000))]);
    server = null;
  };

  await startServer();

  async function tool(name, args) {
    for (let attempt = 0; ; attempt += 1) {
      const response = await fetch(`${url}/mcp`, {
        method: "POST",
        headers: { authorization: `Bearer ${key}`, "content-type": "application/json" },
        body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } }),
      });
      const raw = await response.text();
      if ((response.status === 429 || response.status >= 500) && attempt < 8) {
        await new Promise((r) => setTimeout(r, 500 * (attempt + 1)));
        continue;
      }
      if (!response.ok) throw new Error(`${name}: HTTP ${response.status} ${raw.slice(0, 300)}`);
      let envelope;
      try {
        envelope = JSON.parse(raw);
      } catch {
        throw new Error(`${name}: non-JSON response ${raw.slice(0, 300)}`);
      }
      if (!envelope.result) throw new Error(`${name}: ${raw.slice(0, 300)}`);
      if (envelope.result.isError) throw new Error(`${name}: ${envelope.result.content?.[0]?.text ?? raw.slice(0, 300)}`);
      const text = envelope.result.content?.[0]?.text ?? "";
      try {
        return JSON.parse(text);
      } catch {
        return text;
      }
    }
  }

  let csrf = null;
  async function api(method, path, body) {
    const headers = { authorization: `Bearer ${secret}`, accept: "application/json" };
    if (body !== undefined) headers["content-type"] = "application/json";
    if (method !== "GET") {
      if (!csrf) csrf = (await (await fetch(`${url}/api/bots/v1/session`, { headers })).json()).csrf;
      headers["x-csrf-token"] = csrf;
    }
    const response = await fetch(`${url}/api/bots/v1/${path}`, {
      method,
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await response.text();
    const json = text ? JSON.parse(text) : null;
    if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${text.slice(0, 200)}`);
    return json;
  }

  const started = Date.now();

  // Hundreds of folders: three roots, each with projects and five parts per project.
  await tool("space_create", { name: "assistants", label: "Assistants" });
  const folderNames = ["assistants"];
  for (const root of ["home", "work", "club"]) {
    await tool("space_create", { name: root, label: `Invented ${root}` });
    folderNames.push(root);
    for (let p = 0; p < projects; p += 1) {
      await tool("space_create", { name: `${root}-p${p}`, label: `Project ${p}`, parent: root });
      folderNames.push(`${root}-p${p}`);
      for (let s = 0; s < 5; s += 1) {
        await tool("space_create", { name: `${root}-p${p}-s${s}`, label: `Part ${s}`, parent: `${root}-p${p}` });
        folderNames.push(`${root}-p${p}-s${s}`);
      }
    }
  }
  const folders = folderNames.length;

  // Thousands of notes, in the home subtree, in batches.
  for (let from = 0; from < notes; from += 200) {
    const batch = Array.from({ length: Math.min(200, notes - from) }, (_, at) => {
      const n = from + at;
      const space = n % 3 === 0 ? "home" : `home-p${n % projects}`;
      return {
        text: `Invented note ${n}: ${["garden shed", "kitchen list", "reading notes", "repair log"][n % 4]}\n${words(18 + (n % 22), `n${n}x`)}`,
        tags: [`t${n % 7}`, n % 11 === 0 ? "special" : "common"],
      };
    });
    await tool("remember_many", { space: "home", notes: batch, force: true, allow_personal: true });
    // Keep the subfolder spread as well (a smaller slice, so the subtree is several thousand notes).
    if (from % 600 === 0) {
      const small = batch.slice(0, 20).map((note, at) => ({ ...note, text: `${note.text}\nSubfolder ${(from + at) % projects}` }));
      await tool("remember_many", { space: `home-p${(from / 600) % projects}`, notes: small, force: true, allow_personal: true });
    }
  }

  const home = "home";

  // Many files and a table in the root folder.
  const base64 = (text) => Buffer.from(text).toString("base64");
  for (let at = 0; at < files; at += 1) {
    await tool("file_put", { space: "home", name: `bulk-${String(at).padStart(3, "0")}.txt`, base64: base64(`Invented file ${at}\n`), mime: "text/plain" });
  }
  await tool("base_create", {
    space: "home",
    name: "Invented log",
    columns: [
      { name: "item", kind: "text" },
      { name: "amount", kind: "number" },
      { name: "date", kind: "date" },
    ],
  });
  const bases = await tool("base_list", { space: "home" });
  const baseId = (Array.isArray(bases) ? bases : bases.items || []).find((b) => b.name === "Invented log")?.id;
  if (baseId) {
    await tool("base_add", {
      base: baseId,
      rows: Array.from({ length: 60 }, (_, at) => ({ values: { item: `Row ${at}`, amount: at / 2, date: "2026-07-01" } })),
    });
  }

  // Many laws and truths in the home folder.
  for (let at = 0; at < laws; at += 1) {
    await api("POST", `spaces/${home}/laws/items`, {
      kind: at % 5 === 0 ? "truth" : "law",
      text: `Invented line ${at + 1}: ${words(10, `l${at}x`)}`,
    });
  }

  // Many todo cards across every native column.
  const made = [];
  for (let at = 0; at < todos; at += 1) {
    const answer = await api("POST", `spaces/${home}/tickets`, {
      title: `Invented task ${at + 1}: ${["write the plan", "order the seeds", "review the budget", "call the supplier"][at % 4]}`,
      body: `Invented description ${at + 1}: ${words(12, `t${at}x`)}`,
    });
    made.push(answer.ticket);
  }
  for (let at = 0; at < made.length; at += 1) {
    const ticket = made[at];
    if (at % 5 === 1) {
      await api("POST", `spaces/${home}/tickets/${ticket.id}/transition`, { state: "in_progress", expected_version: ticket.version });
    } else if (at % 9 === 2) {
      await api("POST", `spaces/${home}/tickets/${ticket.id}/transition`, { state: "needs_you", expected_version: ticket.version, question: `Which invented option should be chosen for task ${at + 1}?` });
    } else if (at % 13 === 3) {
      await api("POST", `spaces/${home}/tickets/${ticket.id}/transition`, { state: "needs_review", expected_version: ticket.version });
    }
  }

  // Chat messages and pending approvals go straight into the throwaway database, server stopped.
  await stopServer();
  const memoryDb = join(dir, "accounts", "essai", "arcula.db");
  mkdirSync(join(dir, "accounts", "essai"), { recursive: true });
  const db = new DatabaseSync(memoryDb);
  db.exec("BEGIN");
  const insert = db.prepare("INSERT INTO bot_messages (account, space, role, content, events, created_at) VALUES (?, ?, ?, ?, ?, ?)");
  const now = Math.floor(Date.now() / 1000);
  const ensureBot = db.prepare("INSERT OR IGNORE INTO bots (account, space, created_at, updated_at) VALUES (?, ?, ?, ?)");
  for (const space of folderNames) ensureBot.run("essai", space, now, now);
  for (let at = 0; at < chat; at += 1) {
    const role = at % 2 === 0 ? "user" : "assistant";
    const text = `Invented message ${at + 1}: ${role === "user" ? "Can you summarise the invented notes about the garden shed?" : "Here is an invented summary of the garden shed notes."}\n${words(10 + (at % 18), `m${at}x`)}`;
    insert.run("essai", "home", role, text, "[]", now - (chat - at) * 60);
  }
  for (let at = 0; at < approvals; at += 1) {
    const widget = {
      type: "widget",
      id: `invented-approval-${at}`,
      kind: "approval",
      expires: 4102444800,
      props: {
        tool: "mail.send",
        summary: `Send invented message ${at + 1}`,
        args: {
          to: `person${at}@example.test`,
          subject: `Invented subject ${at + 1}`,
          body: `Invented body of message ${at + 1}. ${words(16, "a")}`,
        },
      },
    };
    insert.run("essai", at % 2 ? "work" : "home", "assistant", `Approval requested for invented message ${at + 1}.`, JSON.stringify([widget]), now - at * 300);
  }
  db.exec("COMMIT");
  db.close();
  await startServer();

  return {
    url,
    key,
    secret,
    dir,
    tool,
    api,
    folders,
    notes,
    chat,
    todos,
    laws,
    files,
    approvals,
    seedMs: Date.now() - started,
    token: `${url}/#token=${secret}`,
    async stop() {
      await stopServer();
      rmSync(dir, { recursive: true, force: true });
    },
  };
}

if (process.argv[1]?.endsWith("perf-fixture.mjs")) {
  const instance = await startLargeInstance(process.argv[2], { port: Number(process.env.E2E_PORT || 18871) });
  console.log(`seeded ${instance.folders} folders, ${instance.notes} notes, ${instance.chat} messages, ${instance.todos} tasks, ${instance.laws} laws, ${instance.files} files in ${instance.seedMs} ms`);
  console.log(instance.token);
  process.on("SIGINT", async () => {
    await instance.stop();
    process.exit(0);
  });
  await new Promise(() => {});
}
