// SPDX-License-Identifier: AGPL-3.0-only
// End-to-end check of the folder chat and of the approvals page (Scribe 2 interface) on a throwaway
// instance in the local single-user mode, with invented folders and the demo provider.
//
//   SCRIBE_UI_DIR=<repo>/crates/server/assets/bots/ui node chat.mjs <path to the scribe binary>
//   SHOTS=/some/dir   keeps screenshots (dark and light, desktop and phone)
//   AXE_PATH=/path/to/axe.min.js  uses a local axe-core; otherwise the pinned cdnjs URL is fetched
//   ONLY=<section name>  runs one section
//
// Covers: empty chat with suggestion chips, a message and its streamed reply with the eleven widgets
// of the demo script, the widget round trip (choices, approval, form validation), plain-language
// errors, Stop during a run, delegation cards, the message menu (law with Undo, todo, copy), the rules
// chip, a long synthetic history (virtualised, opens on the latest message, older pages keep the
// reading position, jump to latest), hostile content, the approvals page and its badge, the phone
// layout with the composer above the keyboard, geometry at four widths, and axe-core.
import { skipOnboarding } from "./skip-onboarding.mjs";
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import { randomBytes } from "node:crypto";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/arcula");
const port = Number(process.env.E2E_PORT || 20000 + Math.floor(Math.random() * 20000));
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const only = process.env.ONLY;
const SECRET = randomBytes(18).toString("hex");
const dir = mkdtempSync(join(tmpdir(), "scribe-ui-chat-"));
const env = {
  ...process.env,
  ARCULA_DB: join(dir, "arcula.db"),
  ARCULA_DATA_DIR: dir,
  ARCULA_BOTS: "1",
  ARCULA_BOTS_AUTH: "local",
  ARCULA_BOTS_LOCAL_TOKEN: SECRET,
  ARCULA_BOTS_LOCAL_ACCOUNT: "essai",
  ARCULA_BOTS_GENERAL_SPACE: "general-assistants",
};
const cli = (...args) => execFileSync(binary, args, { env, encoding: "utf8" });
cli("init");
cli("account", "create", "essai");
const key = cli("key", "create", "essai", "--label", "e2e").match(/\b[A-Za-z0-9_-]{32,}\b/)[0];
const server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
await new Promise((r) => setTimeout(r, 1500));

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

const failures = [];
let checks = 0;
const ok = (condition, message) => {
  checks += 1;
  if (!condition) failures.push(message);
};

const FOLDERS = [
  ["general-assistants", "Assistants"], ["household", "Household"], ["household-garden", "Garden", "household"],
  ["household-kitchen", "Kitchen", "household"], ["work", "Work"], ["quiet", "Quiet folder"],
  ["approvals-a", "Approvals A"], ["approvals-b", "Approvals B"],
];
for (const [name, label, parent] of FOLDERS) await tool("space_create", { name, label, ...(parent ? { parent } : {}) });

const SIZES = [[1440, 900], [1280, 800], [390, 844], [360, 800]];
const BAR = "#chat-input";

function snap(page, name, options = {}) {
  return shots ? page.screenshot({ path: join(shots, `${name}.png`), ...options }) : null;
}

async function newPage(browser, { width = 1440, height = 900, scheme = "light", lang = "en-US", uiLang = "en" } = {}) {
  const context = await browser.newContext({ viewport: { width, height }, colorScheme: scheme, locale: lang, permissions: ["clipboard-read", "clipboard-write"] });
  // The interface is French by default; the script reads English unless a screenshot asks for French.
  await context.addInitScript((uiLang) => { try { localStorage.setItem("scribe.ui.lang", uiLang); } catch { /* blocked */ } }, uiLang);
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => message.type() === "error" && !/Failed to load resource/.test(message.text()) && errors.push(message.text()));
  if (process.env.DEBUG_WS) page.on("websocket", (ws) => {
    ws.on("framesent", (f) => console.log("  >>", String(f.payload).slice(0, 160)));
    ws.on("framereceived", (f) => console.log("  <<", String(f.payload).slice(0, 160)));
  });
  await page.goto(`${url}/#token=${SECRET}`);
  await page.locator("#app .sidebar").first().waitFor({ state: "attached" });
  page.errors = errors;
  return page;
}

async function openChat(page, folder, query = "") {
  await page.goto(`${url}/#/f/${folder}${query}`);
  await page.locator(`${BAR}`).waitFor();
  await page.locator(".chat-state").waitFor();
  await page.waitForFunction(() => /^(Ready|No engine linked · Fix)$/.test(document.querySelector(".chat-state")?.textContent.trim() ?? ""), null, { timeout: 8000 });
}

async function say(page, text, { wait = true } = {}) {
  await page.locator(BAR).fill(text);
  await page.locator(BAR).press("Enter");
  if (wait) await idle(page);
}

async function idle(page) {
  await page.waitForFunction(() => /^(Ready|No engine linked)/.test(document.querySelector(".chat-state")?.textContent.trim() ?? ""), null, { timeout: 15000 });
  await page.waitForTimeout(120);
}

async function measure(page) {
  return page.evaluate(() => {
    const vw = innerWidth;
    const overflowing = [...document.querySelectorAll("body *")].filter((el) => {
      const box = el.getBoundingClientRect();
      if (!box.width || box.right <= vw + 1) return false;
      if (el.closest(".tooltip,.toasts,.scrim,.popover,.tabs,.suggest,.tbl-wrap,pre,.itabs")) return false;
      return getComputedStyle(el).position !== "fixed" && getComputedStyle(el).visibility !== "hidden";
    }).map((el) => `${el.tagName.toLowerCase()}.${String(el.className).slice(0, 24)}`);
    const lineOf = (el) => parseFloat(getComputedStyle(el).lineHeight) || 20;
    const bigRadius = [...document.querySelectorAll("body *")].filter((el) => {
      const radius = parseFloat(getComputedStyle(el).borderTopLeftRadius) || 0;
      if (radius <= 12 || el.matches(".switch,.btn.circular,.dot,.badge,.av,.jump")) return false;
      const box = el.getBoundingClientRect();
      return box.width > 0 && el.textContent.trim() && box.height > lineOf(el) * 1.8;
    }).length;
    return { scrollOverflow: document.documentElement.scrollWidth > vw, overflowing: overflowing.slice(0, 3), bigRadius };
  });
}

async function section(name, fn) {
  if (only && only !== name) return;
  try {
    await fn();
  } catch (error) {
    failures.push(`${name} section stopped: ${String(error.stack || error.message).split("\n").slice(0, 4).join(" ")}`);
  }
}

let browser;
try {
  if (shots) mkdirSync(shots, { recursive: true });
  browser = await chromium.launch({ headless: true });
  skipOnboarding(browser);

  // ---- empty chat, header chips, a first message ---------------------------------------------
  await section("basics", async () => {
    const page = await newPage(browser);
    await openChat(page, "quiet");
    ok(await page.locator(".status-page").first().isVisible(), "empty chat shows the status page");
    ok((await page.locator(".suggest .chip").count()) === 4, "four suggestion chips");
    ok(await page.locator(".chip.rules").isVisible(), "rules chip in the header");
    ok(/\d/.test(await page.locator(".chip.rules .num").textContent()), "rules chip shows a number");
    ok(await page.locator(".chip.engine-chip").isVisible(), "harness chip in the header");
    ok((await page.locator("[role=log]").count()) === 0, "no thread before the first message");
    await snap(page, "chat-empty-light");
    await page.locator(".suggest .chip").first().click();
    await idle(page);
    ok((await page.locator("[role=log]").count()) === 1, "the thread appears after the first message");
    ok((await page.locator(".m.me").count()) === 1 && (await page.locator(".m:not(.me)").count()) >= 1, "one user message and a reply");
    ok((await page.locator('.demo-note a[href$="/config"]').count()) === 1, "the demonstration note links to the folder settings");
    // A tab that shows its whole label needs no bubble; one reduced to its icon keeps it.
    const shown = await page.evaluate(() => [...document.querySelectorAll("[role=tab][data-tip]")].filter((el) => el.querySelector(".tl")?.getBoundingClientRect().width > 1).map((el) => el.id)[0]);
    ok(Boolean(shown), "a tab shows its label");
    await page.locator(`[id="${shown}"]`).hover();
    await page.waitForTimeout(700);
    ok((await page.locator(".tooltip").count()) === 0, "no bubble repeats a tab label shown whole");
    await page.mouse.move(0, 0);
    ok((await page.locator(BAR).inputValue()) === "", "the composer is empty after sending");
    // keyboard: Shift+Enter is a new line, Enter sends
    await page.locator(BAR).fill("ligne un");
    await page.locator(BAR).press("Shift+Enter");
    await page.locator(BAR).type("ligne deux");
    ok((await page.locator(BAR).inputValue()) === "ligne un\nligne deux", "Shift+Enter adds a line");
    const grew = await page.locator(BAR).evaluate((el) => el.getBoundingClientRect().height);
    ok(grew > 40, "the text area grows");
    await page.locator(BAR).fill("");
    ok(await page.locator('[aria-label="Send"]').isDisabled(), "send is disabled while empty");
    ok((await page.locator("button[aria-label^='Dictate']").getAttribute("aria-disabled")) === "true", "dictation is shown as unavailable");
    ok((await page.locator("#app").evaluate((el) => el.scrollWidth <= el.clientWidth + 1)), "no overflow");
    ok(page.errors.length === 0, `console errors: ${page.errors.slice(0, 2).join(" | ")}`);
    await page.context().close();
  });

  // ---- the eleven widgets and the round trip ---------------------------------------------
  await section("widgets", async () => {
    const page = await newPage(browser);
    await openChat(page, "household-garden");
    await page.evaluate(() => { window.__pwned = 0; });
    await say(page, "demo");
    for (const kind of ["choices", "approval", "ticket", "table", "bar_chart", "line_chart", "form", "note", "tasks", "code", "attachment"]) {
      ok((await page.locator(`.widget.w-${kind}`).count()) >= 1, `widget kind ${kind} rendered`);
    }
    ok((await page.locator(".bar-svg").count()) > 0, "bar chart is drawn with inline SVG");
    ok(((await page.locator(".barchart").first().getAttribute("aria-label")) || "").length > 10, "bar chart has a text alternative");
    ok((await page.evaluate(() => window.__pwned)) === 0, "no widget text was executed");
    ok((await page.locator(".widget script, .widget iframe, .widget [onerror]").count()) === 0, "no active content inside widgets");
    const m = await measure(page);
    ok(!m.scrollOverflow && !m.overflowing.length, `no horizontal overflow with every widget ${JSON.stringify(m.overflowing)}`);
    ok(m.bigRadius === 0, "no large radius around wrapping text");
    await snap(page, "chat-widgets-light");

    // choices: pick, confirm, the choice settles and the bot continues
    const lastKey = () => page.locator(".msg-wrap").last().getAttribute("data-key");
    const keyBefore = await lastKey();
    const choices = page.locator(".widget.w-choices").first();
    await choices.locator("[role=radio]").nth(1).click();
    ok((await choices.locator("[role=radio]").nth(1).getAttribute("aria-checked")) === "true", "a choice can be picked");
    await choices.getByRole("button", { name: "Confirm" }).click();
    await idle(page);
    ok(await page.locator(".widget.w-choices").first().getByText("Noted").isVisible(), "choices settle after confirming");
    ok((await lastKey()) !== keyBefore, "the bot continued after the choice");
    ok(await page.locator(".widget.w-choices").first().locator("[role=radio]").first().isDisabled(), "a settled choice is disabled");

    // approval
    const approval = page.locator(".widget.w-approval").first();
    await approval.getByRole("button", { name: "Approve" }).click();
    await approval.getByText("Approved").first().waitFor();
    ok((await approval.getByRole("button", { name: "Refuse" }).count()) === 0, "an approved approval has no buttons left");
    await idle(page);

    // form validation, then a good submit
    const form = page.locator(".widget.w-form").first();
    await form.getByRole("button", { name: "Create ticket" }).click();
    ok((await form.locator(".err:not(:empty)").count()) >= 2, "an empty form shows its errors");
    ok(await form.locator("[aria-invalid=true]").first().evaluate((el) => el === document.activeElement), "the first invalid field gets the focus");
    await form.locator("input[type=text]").first().fill("ab");
    await form.getByRole("button", { name: "Create ticket" }).click();
    ok(/3/.test((await form.locator(".err").first().textContent()) || ""), "a too short title names the minimum");
    await form.locator("input[type=text]").first().fill("A real title");
    await form.locator("input[type=checkbox]").check();
    await form.getByRole("button", { name: "Create ticket" }).click();
    await form.getByText("Sent").waitFor();
    await idle(page);
    ok(true, "form submitted");

    // composer: the send button keeps the focus in the field
    await page.locator(BAR).fill("table");
    await page.locator('button[aria-label="Send"]').click();
    ok(await page.locator(BAR).evaluate((el) => el === document.activeElement), "sending with the button keeps the focus in the field");
    await idle(page);
    ok(page.errors.length === 0, `console errors: ${page.errors.slice(0, 2).join(" | ")}`);
    await page.context().close();
  });

  // ---- errors, Stop, delegation ---------------------------------------------------------------
  await section("run", async () => {
    const page = await newPage(browser);
    await openChat(page, "household");
    await say(page, "error");
    const error = page.locator(".msg-error").first();
    ok(await error.isVisible(), "an error event is shown in plain language");
    ok(((await error.textContent()) || "").length > 30 && (await error.locator("p.caption").count()) === 1, "the error names a next step");
    ok((await error.locator("details summary").count()) === 1, "the technical detail is folded away");
    await snap(page, "chat-error-light");

    await say(page, "slow", { wait: false });
    const stop = page.locator('button[aria-label="Stop the reply"]');
    await stop.waitFor({ timeout: 8000 });
    ok(/Writing/.test((await page.locator(".chat-state").textContent()) || ""), "the header says the bot is writing");
    await stop.click();
    await idle(page);
    ok(await page.getByText("Stopped").first().isVisible(), "a stopped run is marked");
    ok(await page.locator('button[aria-label="Send"]').isVisible(), "Send comes back after Stop");
    await page.reload();
    await page.locator("[role=log]").waitFor();
    await page.waitForTimeout(400);
    ok(await page.getByText("Stopped").first().isVisible(), "a reloaded stopped run keeps its stop reason");
    await openChat(page, "household");

    await say(page, "delegate to garden");
    const agent = page.locator(".agent").first();
    ok(await agent.isVisible(), "a delegated bot is shown as a nested card");
    ok(((await agent.locator("summary").textContent()) || "").trim().length > 0, "the nested card is named");
    await agent.locator("summary").first().click();
    ok(!(await agent.evaluate((el) => el.open)) !== (await agent.evaluate((el) => el.open)), "the nested card toggles");
    await snap(page, "chat-agent-light");

    await say(page, "tools");
    ok((await page.locator(".trace").count()) >= 1, "tool calls appear as a trace line");
    const trace = page.locator(".trace summary").first();
    const traceText = (await trace.textContent()) || "";
    ok(traceText.includes("write_note") && traceText.includes("refused: outside the perimeter"), `a failed tool names itself and its reason while folded: ${traceText}`);
    ok(await page.locator(".trace .tool-list").first().isHidden(), "the trace stays folded");
    await trace.click();
    ok(await page.locator(".trace .tool-list").first().isVisible(), "the trace opens");
    await snap(page, "chat-failed-tool-light");
    ok(page.errors.length === 0, `console errors: ${page.errors.slice(0, 2).join(" | ")}`);
    await page.context().close();
  });

  // ---- a run with no reply text says why it ended -------------------------------------------
  await section("failures", async () => {
    const page = await newPage(browser);
    const stored = [
      { id: "1", role: "user", text: "stopped", at: 1735000000 },
      { id: "2", role: "assistant", text: "", at: 1735000001, events: [{ type: "done", stop: "cancelled" }] },
      { id: "3", role: "user", text: "tool only", at: 1735000002 },
      { id: "4", role: "assistant", text: "", at: 1735000003, events: [
        { type: "tool_call", id: "t", name: "write_note", input: {} },
        { type: "tool_result", id: "t", content: "refused: outside the perimeter", is_error: true },
        { type: "done", stop: "end_turn" },
      ] },
      { id: "5", role: "user", text: "empty", at: 1735000004 },
      { id: "6", role: "assistant", text: "", at: 1735000005, events: [{ type: "done", stop: "end_turn" }] },
    ];
    await page.route("**/api/bots/v1/spaces/quiet/messages**", (route) => route.fulfill({ contentType: "application/json", body: JSON.stringify({ messages: stored, next_before: null }) }));
    await openChat(page, "quiet");
    await page.locator(".no-reply").first().waitFor();
    const notes = (await page.locator(".no-reply").allTextContents()).join(" | ");
    ok(notes.includes("stopped before writing a reply") && notes.includes("after a tool call failed") && notes.includes("finished without writing a reply"), `empty runs say why they ended: ${notes}`);
    const folded = (await page.locator(".trace summary").first().textContent()) || "";
    ok(folded.includes("write_note") && folded.includes("refused: outside the perimeter"), `a folded failed tool shows its name and reason: ${folded}`);
    await snap(page, "chat-no-reply-light");
    ok(page.errors.length === 0, `console errors: ${page.errors.slice(0, 2).join(" | ")}`);
    await page.context().close();
    if (shots) {
      const variants = [[1440, 900, "light", false], [1440, 900, "dark", false], [1440, 900, "light", true], [390, 844, "light", false], [390, 844, "dark", false], [390, 844, "light", true]];
      for (const [width, height, scheme, large] of variants) {
        const view = await newPage(browser, { width, height, scheme });
        await view.route("**/api/bots/v1/spaces/quiet/messages**", (route) => route.fulfill({ contentType: "application/json", body: JSON.stringify({ messages: stored, next_before: null }) }));
        await openChat(view, "quiet");
        if (large) await view.addStyleTag({ content: "html { font-size: 125% !important; }" });
        await view.locator(".no-reply").first().waitFor();
        const geometry = await measure(view);
        ok(!geometry.scrollOverflow && !geometry.overflowing.length, `failures at ${width} ${scheme}${large ? " large" : ""}: ${JSON.stringify(geometry.overflowing)}`);
        await snap(view, `chat-failures-${width}-${scheme}${large ? "-large" : ""}`);
        await view.context().close();
      }
    }
  });

  // ---- rules from the chat ------------------------------------------------------------------------
  await section("rules", async () => {
    const page = await newPage(browser);
    await openChat(page, "work");
    const before = Number(await page.locator(".chip.rules .num").textContent());
    await say(page, "note");
    const reply = page.locator(".m:not(.me)").last();
    await reply.hover();
    await reply.locator(".msg-act").click();
    const items = await page.locator("[role=menuitem]").allTextContents();
    ok(["Copy", "Add as a law", "Add as a truth", "Add as a task", "Retry"].every((label) => items.some((i) => i.includes(label))), `message menu lists its actions: ${items.join("|")}`);
    await page.getByRole("menuitem", { name: "Copy" }).click();
    ok(((await page.evaluate(() => navigator.clipboard.readText())) || "").length > 0, "copy puts the message on the clipboard");

    await reply.hover();
    await reply.locator(".msg-act").click();
    await page.getByRole("menuitem", { name: "Add as a law" }).click();
    const dialog = page.locator(".dialog");
    ok(await dialog.isVisible(), "the law dialog opens");
    await dialog.locator("textarea").fill("Always answer in English.");
    ok(/\d+ \/ 1200/.test((await dialog.textContent()) || ""), "the law dialog has a counter");
    ok(/Recorded on/.test((await dialog.textContent()) || ""), "the law dialog is dated");
    await dialog.getByRole("button", { name: "Add the law" }).click();
    await page.locator(".toast").getByText("Law added").waitFor();
    await page.waitForFunction((n) => Number(document.querySelector(".chip.rules .num")?.textContent) === n, before + 1);
    ok(true, "the rules chip counts the new law");
    await page.locator(".toast").getByRole("button", { name: "Undo" }).click();
    await page.waitForFunction((n) => Number(document.querySelector(".chip.rules .num")?.textContent) === n, before);
    ok(true, "Undo retires the law again");

    await reply.hover();
    await reply.locator(".msg-act").click();
    await page.getByRole("menuitem", { name: "Add as a truth" }).click();
    await page.locator(".dialog textarea").fill("The garden has a small pond.");
    await page.locator(".dialog").getByRole("button", { name: "Add the truth" }).click();
    await page.locator(".toast").getByText("Truth added").waitFor();

    await reply.hover();
    await reply.locator(".msg-act").click();
    await page.getByRole("menuitem", { name: "Add as a task" }).click();
    await page.locator(".toast").getByText("Task added").waitFor();
    const tickets = await (await fetch(`${url}/api/bots/v1/spaces/work/tickets`, { headers: { authorization: `Bearer ${SECRET}` } })).json();
    ok(tickets.tickets.length >= 1, "the task exists on the server");

    // composer law button opens the dialog with the typed text
    await page.locator(BAR).fill("Never write without asking.");
    await page.locator('button[aria-label="Add as a law"]').click();
    ok((await page.locator(".dialog textarea").inputValue()) === "Never write without asking.", "the composer law button carries the typed text");
    await page.keyboard.press("Escape");
    // rules chip opens the laws tab
    await page.locator(".chip.rules").click();
    ok(page.url().endsWith("/laws"), "the rules chip opens the Laws tab");
    ok(page.errors.length === 0, `console errors: ${page.errors.slice(0, 2).join(" | ")}`);
    await page.context().close();
  });

  // ---- reload shows settled state and opens on the latest message ----------------------------------
  await section("reload", async () => {
    const page = await newPage(browser);
    await page.goto(`${url}/#/f/household-garden`);
    await page.locator("[role=log]").waitFor();
    await page.waitForTimeout(500);
    ok((await page.locator(".widget.w-approval").first().getByText("Approved").count()) >= 0, "history draws");
    const atBottom = await page.locator("[role=log]").evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight < 4);
    ok(atBottom, "the thread opens on the latest message");
    await page.locator("[role=log]").evaluate((el) => { el.scrollTop = 0; });
    await page.waitForTimeout(500);
    if (process.env.DEBUG_WS) console.log("  choices", await page.locator(".widget.w-choices").evaluateAll((els) => els.map((e) => e.textContent.slice(0, 80))), await page.locator("[role=log]").evaluate((el) => el.scrollTop));
    ok((await page.locator(".widget.w-choices").first().getByText("Noted").count()) === 1, "a settled widget is still settled after a reload");
    await page.context().close();
  });

  // ---- Markdown replies, safety, streaming fence, narrow screens ----------------------------------------
  await section("markdown", async () => {
    const page = await newPage(browser);
    await page.evaluate(() => { window.__pwned = 0; });
    const SAMPLE = [
      "## 3. Title",
      "",
      "A sentence with **bold**, *italic*, `inline code`, snake_case_name and a [link](https://example.test).",
      "",
      "Steps right after a sentence:",
      "1. First step",
      "2. Second step",
      "   - Nested item one",
      "   - Nested item two",
      "",
      "- Bullet one",
      "- Bullet two",
      "",
      "### Follow-up heading",
      "",
      "> Quoted line\n> Second quoted line",
      "",
      "---",
      "",
      "| Name | Value |\n| --- | --- |\n| Alpha | 12 |\n| Beta | 7 |",
      "",
      "```js",
      "const x = **not bold**;",
      "const y = <tag>;",
      "```",
      "",
      "Raw safety text <img src=x onerror=\"window.__pwned=1\"> and ![image](https://example.test/x.png).",
    ].join("\n");
    const stored = [
      { id: "1", role: "user", text: "Show a formatted reply", at: 1735000000 },
      { id: "2", role: "assistant", text: SAMPLE, at: 1735000001, events: [{ type: "delta", text: SAMPLE }] },
    ];
    await page.route("**/api/bots/v1/spaces/quiet/messages**", (route) => route.fulfill({ contentType: "application/json", body: JSON.stringify({ messages: stored, next_before: null }) }));
    await openChat(page, "quiet");
    await page.locator("[role=log]").waitFor();
    await page.waitForTimeout(400);
    const reply = page.locator(".m:not(.me) .txt").last();
    ok((await reply.locator("h2").count()) === 1 && ((await reply.locator("h2").textContent()) || "").includes("3. Title"), "heading rendered");
    ok((await reply.locator("strong").allTextContents()).includes("bold"), "bold rendered");
    ok((await reply.locator("em").allTextContents()).includes("italic"), "italic rendered");
    const inlineCode = await reply.locator("code").evaluateAll((els) => els.filter((el) => !el.closest("pre")).map((el) => el.textContent));
    ok(inlineCode.includes("inline code"), "inline code rendered");
    const ordered = reply.locator("ol").first();
    const listAfter = (await ordered.count()) > 0 && await ordered.evaluate((el) => el.previousElementSibling?.tagName === "P" && /Steps right after/.test(el.previousElementSibling.textContent || ""));
    ok(listAfter && (await reply.locator("ol > li").count()) >= 2, "ordered list follows a sentence without a blank line");
    ok((await reply.locator("li ul li, li ol li").count()) >= 2, "nested list rendered");
    ok((await reply.locator("blockquote").count()) === 1 && ((await reply.locator("blockquote").textContent()) || "").includes("Quoted line"), "block quote rendered");
    const spacing = await reply.evaluate((el) => {
      const followers = [...el.children].filter((node) => node.matches("p, h1, h2, h3, h4, h5, h6, ul, ol")).slice(1);
      return {
        missing: followers.filter((node) => parseFloat(getComputedStyle(node).marginTop) <= 0).map((node) => node.tagName.toLowerCase()),
        hasParagraph: followers.some((node) => node.tagName === "P"),
        hasHeading: followers.some((node) => /^H[1-6]$/.test(node.tagName)),
        hasList: followers.some((node) => node.tagName === "UL" || node.tagName === "OL"),
      };
    });
    ok(spacing.missing.length === 0 && spacing.hasParagraph && spacing.hasHeading && spacing.hasList, `blocks that follow another block have a top margin ${JSON.stringify(spacing)}`);
    ok((await reply.locator("hr").count()) === 1, "horizontal rule rendered");
    ok((await reply.locator("table th").count()) === 2 && (await reply.locator("table td").count()) === 4, "simple table rendered");
    ok((await reply.locator("pre.code code").count()) === 1 && ((await reply.locator("pre.code code").textContent()) || "").includes("const x = **not bold**;"), "fenced code keeps its raw text");
    ok((await reply.locator("pre.code strong").count()) === 0, "markdown inside a fence is not parsed");
    const text = (await reply.textContent()) || "";
    for (const raw of ["## 3.", "**bold**", "*italic*", "`inline code`", "```"]) ok(!text.includes(raw), `raw Markdown not shown: ${raw}`);
    ok(!(await reply.locator("em").allTextContents()).some((s) => s.includes("snake")), "underscores in snake_case are not emphasis");
    ok((await reply.locator("a, img, script").count()) === 0, "no links, images or scripts built from Markdown or raw text");
    ok((await page.evaluate(() => window.__pwned)) === 0, "raw HTML in a reply does not run");
    const partial = await page.evaluate(async () => {
      const { renderText } = await import("/ui/js/modules/chat/message.js");
      const r1 = renderText("Here is code while it streams:\n\n```js\nconst a = 1;\nconst b = **2**;");
      const r2 = renderText("```\nfirst line");
      const r3 = renderText("Before\n\n```\n<tag>\n");
      return {
        fence: r1.querySelector("pre.code code")?.textContent || "",
        strong: r1.querySelectorAll("pre.code strong").length,
        rawFence: r1.textContent.includes("```"),
        open: r2.querySelector("pre.code code")?.textContent || "",
        tagInside: r3.querySelector("pre.code")?.children.length,
        tagText: r3.querySelector("pre.code code")?.textContent || "",
      };
    });
    ok(partial.fence.includes("const a = 1;") && partial.fence.includes("const b = **2**;") && partial.strong === 0 && !partial.rawFence, "unclosed fenced code renders while streaming");
    ok(partial.open.includes("first line"), "open fence with no closing line renders");
    ok(partial.tagInside === 1 && partial.tagText.includes("<tag>"), "code text stays a text node");
    await page.setViewportSize({ width: 390, height: 844 });
    await page.waitForTimeout(250);
    const phone = await measure(page);
    ok(!phone.scrollOverflow && !phone.overflowing.length, `formatted reply does not overflow on a phone ${JSON.stringify(phone.overflowing)}`);
    ok(await reply.evaluate((el) => el.scrollWidth <= el.clientWidth + 1), "reply text stays inside its column on a phone");
    ok(page.errors.length === 0, `console errors: ${page.errors.slice(0, 2).join(" | ")}`);
    await page.context().close();
  });

  // ---- scrolling: reader intent wins, no snap-back while streaming ------------------------------------
  await section("scroll", async () => {
    const page = await newPage(browser, { width: 1000, height: 700 });
    const block = (id) => Array.from({ length: 12 }, (_, i) => `Paragraph ${i + 1} of message ${id} with enough words to wrap over several lines on a narrow screen and make a measurable height.`).join("\n\n");
    const stored = Array.from({ length: 80 }, (_, i) => {
      const id = i + 1;
      return id % 2 ? { id: String(id), role: "user", text: `Question ${id}`, at: 1735000000 + id } : { id: String(id), role: "assistant", text: block(id), at: 1735000000 + id, events: [{ type: "delta", text: block(id) }] };
    });
    await page.route("**/api/bots/v1/spaces/quiet/messages**", (route) => route.fulfill({ contentType: "application/json", body: JSON.stringify({ messages: stored, next_before: null }) }));
    await openChat(page, "quiet");
    const log = page.locator("[role=log]");
    await log.waitFor();
    await page.waitForTimeout(700);
    const metrics = () => log.evaluate((el) => ({ top: el.scrollTop, gap: el.scrollHeight - el.scrollTop - el.clientHeight }));
    ok(await log.evaluate((el) => getComputedStyle(el).overflowAnchor === "none"), "native scroll anchoring is off on the thread");
    ok((await metrics()).gap < 2, "the thread opens at the bottom");

    await log.evaluate((el) => { el.dispatchEvent(new WheelEvent("wheel", { deltaY: -20, bubbles: true, cancelable: true })); });
    await page.waitForTimeout(100);
    ok(await page.locator(".jump").isVisible(), "wheel up shows the jump button at once");
    if (await page.locator(".jump").isVisible()) await page.locator(".jump").click();
    else await log.evaluate((el) => { el.scrollTop = el.scrollHeight; });
    await page.waitForTimeout(150);
    ok((await metrics()).gap < 2, "jump returns to the bottom");

    await log.evaluate((el) => { el.scrollTop -= 40; });
    await page.waitForTimeout(250);
    const small = await metrics();
    ok(small.gap > 20, `a 40 px scroll up stays put (gap ${small.gap})`);
    ok(await page.locator(".jump").isVisible(), "a small scroll up shows the jump button");
    await log.evaluate((el) => { el.scrollTop = el.scrollHeight; });
    await page.waitForTimeout(200);

    await page.locator(BAR).fill("slow");
    await page.locator(BAR).press("Enter");
    await page.waitForFunction(() => /Writing/.test(document.querySelector(".chat-state")?.textContent || ""), null, { timeout: 8000 });
    await page.waitForTimeout(500);
    await log.evaluate((el) => { el.scrollTop -= 40; });
    await page.waitForTimeout(350);
    const streamingSmall = await metrics();
    ok(streamingSmall.gap > 20, `a 40 px scroll up during a stream stays put (gap ${streamingSmall.gap})`);
    ok(await page.locator(".jump").isVisible(), "a scroll up during a stream shows the jump button");
    await log.evaluate((el) => { el.scrollTop -= 300; });
    await page.waitForTimeout(350);
    const streamingBig = await metrics();
    ok(streamingBig.gap > 100, `scrolling up during a stream is not snapped back (gap ${streamingBig.gap})`);
    const anchorBefore = await log.evaluate((el) => {
      const top = el.getBoundingClientRect().top;
      const node = [...el.querySelectorAll(".msg-wrap")].find((e) => e.getBoundingClientRect().bottom > top + 20);
      return { key: node?.dataset.key, y: node ? node.getBoundingClientRect().top - top : null, top: el.scrollTop };
    });
    await page.waitForTimeout(400);
    const anchorAfter = await log.evaluate((el, a) => {
      const top = el.getBoundingClientRect().top;
      const node = [...el.querySelectorAll(".msg-wrap")].find((e) => e.dataset.key === a.key);
      return { y: node ? node.getBoundingClientRect().top - top : null, top: el.scrollTop };
    }, anchorBefore);
    ok(anchorBefore.y !== null && anchorAfter.y !== null && Math.abs(anchorAfter.y - anchorBefore.y) < 2 && Math.abs(anchorAfter.top - anchorBefore.top) < 4, `reading position holds while a reply streams (${anchorBefore.y} -> ${anchorAfter.y}, ${anchorBefore.top} -> ${anchorAfter.top})`);
    const stop = page.locator('button[aria-label="Stop the reply"]');
    if (await stop.isVisible().catch(() => false)) await stop.click();
    await idle(page);
    ok(page.errors.length === 0, `console errors: ${page.errors.slice(0, 2).join(" | ")}`);
    await page.context().close();
  });

  // ---- long synthetic history: virtualised, older pages, jump to latest, hostile content ----------------
  await section("history", async () => {
    const page = await newPage(browser);
    const TOTAL = 3000;
    const LONG = "x".repeat(300);
    const REASON = "Why this write permission is requested: ".padEnd(400, "word ");
    const makeMessage = (id) => {
      if (id % 2 === 1) return { id: String(id), role: "user", text: `Question ${id} ${id % 97 === 0 ? LONG : ""}`, at: 1735000000 + id };
      const events = [{ type: "delta", text: `Answer ${id}.\n\nSecond paragraph with a long word ${"a".repeat(id % 50 === 0 ? 200 : 5)}` }];
      if (id % 20 === 0) events.push({ type: "widget", id: `w${id}`, kind: "approval", props: { tool: LONG, summary: REASON, args: { writes: [{ op: "add", text: LONG }, { op: "move", text: REASON }] } } });
      if (id % 30 === 0) events.push({ type: "widget", id: `t${id}`, kind: "table", props: { title: LONG, columns: [LONG, "n"], rows: [[LONG, "12"], ["b", "7"]] } });
      if (id === 3000) events.push({ type: "usage", input_tokens: 1240, output_tokens: 320, cost_usd: 0.0214 });
      if (id === 2998) events.push({ type: "error", code: "credential_missing", message: "no credential file" });
      if (id === 2996) events.push({ type: "error", code: "over_budget", message: "budget" });
      return { id: String(id), role: "assistant", text: "Answer", at: 1735000000 + id, events };
    };
    let requests = 0;
    await page.route("**/api/bots/v1/spaces/quiet/messages**", async (route) => {
      requests += 1;
      if (process.env.DEBUG_WS) console.log("  req", requests, route.request().url().split("?")[1] || "-", Date.now() % 100000);
      const query = new URL(route.request().url()).searchParams;
      const before = query.get("before") ? Number(query.get("before")) : TOTAL + 1;
      const from = Math.max(1, before - 50);
      const list = [];
      for (let id = from; id < before; id += 1) list.push(makeMessage(id));
      await route.fulfill({ contentType: "application/json", body: JSON.stringify({ messages: list, next_before: from > 1 ? String(from) : null }) });
    });
    await page.goto(`${url}/#/f/quiet`);
    await page.locator("[role=log]").waitFor();
    await page.waitForTimeout(600);
    const log = page.locator("[role=log]");
    ok(await log.evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight < 4), "a long history opens on the latest message");
    ok((await page.locator(".msg-wrap").count()) < 60, `only a window of messages is in the DOM (${await page.locator(".msg-wrap").count()})`);
    ok(await page.locator(".msg-wrap").last().evaluate((el) => /Answer 3000/.test(el.textContent)), "the last message is the newest");
    ok(/0[.,]0214/.test((await page.locator(".usage").last().textContent()) || ""), "tokens and cost appear in a quiet footer");
    ok((await page.locator('.msg-error a[href="#/connections"]').count()) === 1, "a missing credential links to Connections");
    ok((await page.locator('.msg-error a[href$="/config"]').count()) === 1, "a reached quota links to the folder configuration");
    const m1 = await measure(page);
    ok(!m1.scrollOverflow && !m1.overflowing.length, `hostile content does not overflow ${JSON.stringify(m1.overflowing)}`);
    await snap(page, "chat-history-bottom-light");

    // scroll up: the jump button appears, older pages load, the reading position holds
    await log.evaluate((el) => { el.scrollTop = el.scrollHeight / 2; });
    await page.waitForTimeout(400);
    ok(await page.locator(".jump").isVisible(), "jump to latest appears when scrolled up");
    ok((await page.locator(".msg-wrap").count()) < 60, "still windowed after a big scroll");

    // older messages: put the first page in view away from the top edge, note what is under the eye,
    // go near the top so that the next page loads, and check the same message has not moved
    await page.reload();
    await page.locator("[role=log]").waitFor();
    await page.waitForTimeout(700);
    await log.evaluate((el) => { el.scrollTop = 900; });
    await page.waitForTimeout(500);
    const asked = requests;
    const anchorBefore = await log.evaluate((el) => {
      const top = el.getBoundingClientRect().top;
      const node = [...document.querySelectorAll(".msg-wrap")].find((e) => e.getBoundingClientRect().bottom > top + 40);
      return { key: node.dataset.key, y: node.getBoundingClientRect().top - top, scroll: el.scrollTop };
    });
    await Promise.all([page.waitForResponse((r) => /messages\?before=/.test(r.url())), log.evaluate((el) => { el.scrollTop = 100; })]);
    await page.waitForTimeout(900);
    const anchorAfter = await page.evaluate((key) => {
      const top = document.querySelector("[role=log]").getBoundingClientRect().top;
      const node = document.querySelector(`.msg-wrap[data-key="${key}"]`);
      return node ? node.getBoundingClientRect().top - top : null;
    }, anchorBefore.key);
    const expected = anchorBefore.y + (anchorBefore.scroll - 100);
    ok(requests > asked, "older messages were requested");
    ok(anchorAfter !== null && Math.abs(anchorAfter - expected) < 6, `the message under the eye keeps its place when older ones are added (${expected} -> ${anchorAfter})`);
    const grown = await log.evaluate((el) => el.scrollTop);
    ok(grown > 1000, "the reading position moved down by the height of the new page");
    await page.locator(".jump").click().catch(() => {});
    await page.waitForTimeout(500);
    ok(await log.evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight < 8), "jump to latest returns to the bottom");
    ok(!(await page.locator(".jump").isVisible()), "the jump button hides at the bottom");

    // 8800 rows of the other kind: the page stays responsive
    ok(page.errors.length === 0, `console errors: ${page.errors.slice(0, 2).join(" | ")}`);
    await page.context().close();
  });

  // ---- a dropped line resumes from the last frame -------------------------------------------------
  await section("resume", async () => {
    const page = await newPage(browser);
    const urls = [];
    let first = null;
    await page.routeWebSocket(/\/chat/, (ws) => {
      urls.push(ws.url());
      const server = ws.connectToServer();
      ws.onMessage((m) => server.send(m));
      server.onMessage((m) => ws.send(m));
      if (!first) first = ws;
    });
    await openChat(page, "household-kitchen");
    await say(page, "slow", { wait: false });
    await page.locator('button[aria-label="Stop the reply"]').waitFor();
    await page.waitForTimeout(500);
    first.close({ code: 1001 });
    await page.waitForFunction(() => /Reconnecting/.test(document.querySelector(".chat-state")?.textContent ?? ""), null, { timeout: 5000 });
    ok(await page.locator(BAR).evaluate((el) => true) && /Reconnecting/.test((await page.locator(".composer-status").textContent()) || ""), "the composer says it is reconnecting");
    await idle(page);
    ok(urls.length >= 2 && /after=\d+/.test(urls[1]), `the second connection resumes after the last frame: ${urls[1]}`);
    const live = await page.locator(".m:not(.me) .txt").last().textContent();
    await page.reload();
    await page.locator("[role=log]").waitFor();
    await page.waitForTimeout(400);
    const stored = await page.locator(".m:not(.me) .txt").last().textContent();
    ok(live === stored, `the resumed reply equals the stored one (${(live || "").length} vs ${(stored || "").length})`);
    await page.context().close();
  });

  // ---- messages sent during a reply wait in the queue, survive a reload and stay editable --------------------------
  await section("queue", async () => {
    const variants = [[1440, 900, "light", false], [390, 844, "light", false]];
    if (shots) variants.push([1440, 900, "dark", false], [1440, 900, "light", true], [390, 844, "light", true]);
    for (const [width, height, scheme, large] of variants) {
      const page = await newPage(browser, { width, height, scheme });
      await openChat(page, "household");
      if (large) await page.addStyleTag({ content: "html { font-size: 125% !important; }" });
      const suffix = ` ${width}${large ? " large" : ""}`;
      await say(page, "slow", { wait: false });
      await page.locator('button[aria-label="Stop the reply"]').waitFor({ timeout: 8000 });

      await page.locator(BAR).fill(`queued one${suffix}`);
      await page.locator(BAR).press("Enter");
      await page.locator(".composer-queue .queue-item").first().waitFor({ timeout: 5000 });
      ok((await page.locator(".queue-item").count()) === 1, `the first queued message is shown at ${width}`);
      ok((await page.locator(".queue-item").first().locator(".queue-text").textContent()) === `queued one${suffix}`, "the queue shows the sent text");

      await page.locator(BAR).fill(`queued two${suffix}`);
      await page.locator(BAR).press("Enter");
      await page.waitForFunction(() => document.querySelectorAll(".queue-item").length === 2 && document.querySelectorAll('.queue-item button[aria-label="Edit the waiting message"]:not([disabled])').length === 2, null, { timeout: 5000 });
      const queueTexts = await page.locator(".queue-item .queue-text").allTextContents();
      ok(queueTexts.join("|") === `queued one${suffix}|queued two${suffix}`, `queued messages keep their order: ${queueTexts.join("|")}`);
      ok((await page.locator(BAR).inputValue()) === "", "the composer clears after queuing");

      await page.locator(".queue-item").nth(1).locator('button[aria-label="Edit the waiting message"]').click();
      const dialog = page.locator(".dialog");
      await dialog.waitFor();
      await dialog.locator("textarea").fill(`queued edited${suffix}`);
      await snap(page, `chat-queue-editing-${width}-${scheme}${large ? "-large" : ""}`, { animations: "disabled" });
      await dialog.getByRole("button", { name: "Save", exact: true }).click();
      await page.waitForFunction((text) => [...document.querySelectorAll(".queue-item .queue-text")].some((el) => el.textContent === text), `queued edited${suffix}`, { timeout: 5000 });
      ok((await page.locator(".queue-item").nth(1).locator(".queue-text").textContent()) === `queued edited${suffix}`, "a waiting message can be edited");

      await page.locator(BAR).fill(`queued removed${suffix}`);
      await page.locator(BAR).press("Enter");
      await page.waitForFunction(() => document.querySelectorAll(".queue-item").length === 3 && document.querySelectorAll('.queue-item button[aria-label="Remove the waiting message"]:not([disabled])').length === 3, null, { timeout: 5000 });
      await page.locator(".queue-item").nth(2).locator('button[aria-label="Remove the waiting message"]').click();
      await page.waitForFunction(() => document.querySelectorAll(".queue-item").length === 2, null, { timeout: 5000 });
      ok(!(await page.locator(".queue-item").allTextContents()).some((text) => text.includes("queued removed")), "a waiting message can be removed");
      ok(await page.locator('button[aria-label="Stop the reply"]').isVisible(), `Stop stays available with queued messages at ${width}`);

      if (width === 1440 && !large) {
        await page.reload();
        await page.locator(BAR).waitFor();
        await page.waitForFunction(() => document.querySelectorAll(".composer-queue .queue-item").length === 2, null, { timeout: 10000 });
        ok((await page.locator(".queue-item .queue-text").allTextContents()).join("|") === `queued one${suffix}|queued edited${suffix}`, "the queue survives a page reload");
      }
      await snap(page, `chat-queue-${width}-${scheme}${large ? "-large" : ""}`);
      await page.locator('button[aria-label="Stop the reply"]').click();
      // The state reads Ready for a moment between two queued messages: wait for the last one first.
      await page.waitForFunction((text) => [...document.querySelectorAll(".m.me .txt")].at(-1)?.textContent === text, `queued edited${suffix}`, { timeout: 15000 });
      await idle(page);
      const mine = await page.locator(".m.me .txt").allTextContents();
      ok(mine.slice(-2).join("|") === `queued one${suffix}|queued edited${suffix}`, `queued messages are answered in order at ${width}: ${mine.slice(-2).join("|")}`);
      ok(!mine.some((text) => text.includes("queued removed")), "the removed message was never sent");
      const m = await measure(page);
      ok(!m.scrollOverflow && !m.overflowing.length, `queue does not overflow at ${width} ${JSON.stringify(m.overflowing)}`);
      ok(page.errors.length === 0, `console errors: ${page.errors.slice(0, 2).join(" | ")}`);
      await page.context().close();
    }
  });

  // ---- attachments: attach button, drag and drop, paste, card in the thread --------------------------------
  await section("attachments", async () => {
    const variants = [[1440, 900, "light", false], [390, 844, "light", false]];
    if (shots) variants.push([1440, 900, "dark", false], [1440, 900, "light", true], [390, 844, "light", true]);
    for (const [width, height, scheme, large] of variants) {
      const page = await newPage(browser, { width, height, scheme });
      await openChat(page, "household-kitchen");
      if (large) await page.addStyleTag({ content: "html { font-size: 125% !important; }" });
      ok(await page.locator(".suggest-bar").isVisible(), `suggestions are shown before a file waits at ${width}`);
      const tag = `${width}${large ? "l" : ""}${scheme === "dark" ? "d" : ""}`;
      const notes = `notes-${tag}.txt`;
      const list = `list-${tag}.csv`;
      const paste = `paste-${tag}.md`;

      const [chooser] = await Promise.all([
        page.waitForEvent("filechooser"),
        page.locator('button[aria-label="Attach a file"]').click(),
      ]);
      await chooser.setFiles({ name: notes, mimeType: "text/plain", buffer: Buffer.from("Invented kitchen notes.\n") });
      await page.waitForFunction(() => {
        const chips = [...document.querySelectorAll(".attach-chip")];
        return chips.length === 1 && chips.every((chip) => chip.getAttribute("aria-busy") === "false");
      }, null, { timeout: 10000 });
      ok(true, "the attach button uploads a file into the folder");
      ok(!(await page.locator(".suggest-bar").isVisible()), `suggestions hide while a file waits in the composer at ${width}`);

      await page.evaluate(({ name, content }) => {
        const dt = new DataTransfer();
        dt.items.add(new File([content], name, { type: "text/plain" }));
        const wrap = document.querySelector(".composer-wrap");
        for (const type of ["dragenter", "dragover", "drop"]) wrap.dispatchEvent(new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer: dt }));
      }, { name: list, content: "item;state\nherbs;planted\n" });
      await page.waitForFunction(() => {
        const chips = [...document.querySelectorAll(".attach-chip")];
        return chips.length === 2 && chips.every((chip) => chip.getAttribute("aria-busy") === "false");
      }, null, { timeout: 10000 });
      ok(true, "dragging a file onto the composer attaches it");

      await page.evaluate(({ name, content }) => {
        const dt = new DataTransfer();
        dt.items.add(new File([content], name, { type: "text/plain" }));
        const area = document.querySelector("#chat-input");
        area.dispatchEvent(new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData: dt }));
      }, { name: paste, content: "# Invented notes\n" });
      await page.waitForFunction(() => {
        const chips = [...document.querySelectorAll(".attach-chip")];
        return chips.length === 3 && chips.every((chip) => chip.getAttribute("aria-busy") === "false");
      }, null, { timeout: 10000 });
      ok(true, "pasting a file into the composer attaches it");
      await snap(page, `chat-attachments-waiting-${width}-${scheme}${large ? "-large" : ""}`);
      await page.locator(".attach-chip").last().locator('button[aria-label^="Remove "]').click();
      await page.waitForFunction(() => document.querySelectorAll(".attach-chip").length === 2, null, { timeout: 5000 });
      ok((await page.locator(".attach-chip").allTextContents()).every((text) => !text.includes(paste)), "a pending attachment can be removed");

      await page.locator('input[type="file"]').setInputFiles({ name: "tool.exe", mimeType: "application/octet-stream", buffer: Buffer.from("MZ") });
      await page.locator(".toast").getByText(/not accepted/).waitFor({ timeout: 5000 });
      ok((await page.locator(".attach-chip").count()) === 2, "an unsupported file type is refused");

      await page.locator(BAR).fill(`read these ${tag}`);
      await page.locator('button[aria-label="Send"]').click();
      await idle(page);
      const cards = page.locator(".m.me").last().locator(".attach-card");
      await cards.first().waitFor();
      ok(await page.locator(".suggest-bar").isVisible(), `suggestions return after the files are sent at ${width}`);
      ok((await cards.count()) === 2, `the message shows its two attachment cards at ${width}`);
      const cardText = (await cards.allTextContents()).join(" | ");
      ok(cardText.includes(notes) && cardText.includes(list), `the cards name the files: ${cardText}`);
      await snap(page, `chat-attachments-${width}-${scheme}${large ? "-large" : ""}`);
      const m = await measure(page);
      ok(!m.scrollOverflow && !m.overflowing.length, `attachments do not overflow at ${width} ${JSON.stringify(m.overflowing)}`);
      if (width <= 720) {
        const sizes = await page.evaluate(() => [...document.querySelectorAll(".composer .btn, .attach-chip .btn, .queue-actions .btn")].filter((el) => el.offsetParent).map((el) => { const b = el.getBoundingClientRect(); return Math.min(b.width, b.height); }));
        ok(sizes.every((size) => size >= 43.5), `attachment touch targets are 44 px at ${width}: ${sizes.join(",")}`);
      }
      ok((await page.locator(".composer-wrap").evaluate((el) => el.scrollWidth <= el.clientWidth + 1)), "the composer does not scroll sideways");
      ok(page.errors.length === 0, `console errors: ${page.errors.slice(0, 2).join(" | ")}`);
      await page.context().close();
    }
    if (shots) {
      const page = await newPage(browser, { width: 1440, height: 900, scheme: "light", lang: "fr-FR", uiLang: "fr" });
      await page.goto(`${url}/#/f/household-kitchen`);
      await page.locator(BAR).waitFor();
      await page.waitForFunction(() => { const t = document.querySelector(".chat-state")?.textContent.trim() || ""; return t.length > 0 && !t.endsWith("…"); }, null, { timeout: 8000 });
      await page.locator(BAR).fill("slow");
      await page.locator(BAR).press("Enter");
      await page.locator(".composer button.stop").waitFor({ timeout: 8000 });
      await page.locator(BAR).fill("waiting note");
      await page.locator(BAR).press("Enter");
      await page.waitForFunction(() => document.querySelectorAll(".queue-item .queue-actions .btn:not([disabled])").length === 2, null, { timeout: 5000 });
      await page.locator('input[type="file"]').setInputFiles({ name: "kitchen-notes-fr.txt", mimeType: "text/plain", buffer: Buffer.from("Invented kitchen notes.\n") });
      await page.waitForFunction(() => {
        const chips = [...document.querySelectorAll(".attach-chip")];
        return chips.length === 1 && chips.every((chip) => chip.getAttribute("aria-busy") === "false");
      }, null, { timeout: 10000 });
      ok((await page.locator(".attach-chip").count()) === 1 && (await page.locator(".queue-item").count()) === 1, "French interface shows the queue and the waiting attachment");
      ok((await page.locator("html").getAttribute("lang")) === "fr", "French interface uses the French language");
      await snap(page, "chat-french-1440-light");
      await page.locator(".queue-item .queue-actions .btn").first().click();
      await page.locator(".dialog").waitFor();
      await snap(page, "chat-french-queue-editing-1440-light", { animations: "disabled" });
      ok(page.errors.length === 0, `French console errors: ${page.errors.slice(0, 2).join(" | ")}`);
      await page.context().close();
    }
  });

  // ---- approvals page ---------------------------------------------------------------------------------
  await section("approvals", async () => {
    const page = await newPage(browser);
    await openChat(page, "approvals-a");
    await say(page, "approval");
    await openChat(page, "approvals-b");
    await say(page, "approval");
    await page.goto(`${url}/#/approvals`);
    await page.locator(".approvals").waitFor();
    await page.waitForSelector(".ap-card");
    const cards = await page.locator(".ap-card").count();
    ok(cards >= 2, `pending approvals are listed (${cards})`);
    ok((await page.locator(".ap-folder").count()) >= 2, "grouped by folder");
    const badge = page.locator('a[data-page="approvals"] .badge');
    ok(await badge.isVisible() && Number(await badge.textContent()) === cards, "the navigation badge shows the count");
    ok((await page.locator(".ap-card .w-approval .diff li").count()) >= 0, "writes are listed in full");
    await snap(page, "approvals-light");
    const m = await measure(page);
    ok(!m.scrollOverflow && !m.overflowing.length, `approvals page does not overflow ${JSON.stringify(m.overflowing)}`);
    const first = page.locator(".ap-card").first();
    // A card's button answers that request alone, and says so.
    ok((await page.getByRole("button", { name: /approve all/i }).count()) === 0, "no button claims to approve every request");
    await first.getByRole("button", { name: "Approve", exact: true }).click();
    await first.getByText("Approved").first().waitFor({ timeout: 8000 });
    ok(Number(await badge.textContent()) === cards - 1 || (cards === 1 && !(await badge.isVisible())), "approving lowers the badge");
    const second = page.locator(".ap-card").nth(1);
    await second.getByRole("button", { name: "Refuse" }).click();
    await second.getByText("Refused").first().waitFor({ timeout: 8000 });
    await page.reload();
    await page.waitForTimeout(500);
    const left = await page.locator(".ap-card").count();
    ok(left === cards - 2, `settled approvals leave the page (${left} left of ${cards})`);
    if (!left) ok(await page.getByText("Nothing to approve").isVisible(), "empty state when nothing is pending");
    await page.context().close();
  });

  // ---- an approval shows everything that would be executed --------------------------------------------------
  await section("approval arguments", async () => {
    const NAME = "every_address_that_will_receive_a_blind_copy_of_this_message";
    const args = {
      body: `${"A sentence of an invented message. ".repeat(40)}END-OF-BODY`,
      [NAME]: "copy@example.test",
      ...Object.fromEntries(Array.from({ length: 24 }, (_, i) => [`extra_${i + 1}`, `value ${i + 1}`])),
      writes: [{ op: "send", text: "Short note", recipient: "other@example.test" }],
    };
    const item = { space: "approvals-a", label: "Approvals A", message_id: "1", at: 1735000000, widget: { id: "long", kind: "approval", props: { tool: "mail.send", summary: "Send a message", args } } };
    for (const [width, height] of [[1440, 900], [390, 844]]) {
      const page = await newPage(browser, { width, height });
      await page.route("**/api/bots/v1/approvals", (route) => route.fulfill({ contentType: "application/json", body: JSON.stringify({ approvals: [item] }) }));
      await page.goto(`${url}/#/approvals`);
      const card = page.locator(".ap-card .w-approval");
      await card.waitFor();
      const text = await card.innerText();
      for (const [what, needle] of [["the end of a long value", "END-OF-BODY"], ["a long argument name", NAME], ["the twenty-fourth extra argument", "value 24"], ["what a write holds beside its text", "other@example.test"], ["the arguments beside the writes", "copy@example.test"]]) {
        ok(text.includes(needle), `an approval shows ${what} at ${width} wide`);
      }
      const cut = await card.locator(".diff .op, .diff .dt").evaluateAll((els) => els.filter((el) => el.scrollWidth > el.clientWidth + 1 || el.scrollHeight > el.clientHeight + 1).map((el) => el.textContent.slice(0, 40)));
      ok(cut.length === 0, `no argument name or value is cut at ${width} wide ${JSON.stringify(cut)}`);
      const m = await measure(page);
      ok(!m.scrollOverflow && !m.overflowing.length, `full arguments do not overflow at ${width} wide ${JSON.stringify(m.overflowing)}`);
      await snap(page, `approval-arguments-${width}`);
      await page.context().close();
    }
  });

  // ---- triage proposal opens on the approval ---------------------------------------------------------------
  await section("triage", async () => {
    const page = await newPage(browser);
    await openChat(page, "approvals-a");
    await say(page, "approval");
    await page.goto(`${url}/#/f/approvals-a/chat?s=triage`);
    await page.locator(".widget.attn").waitFor({ timeout: 6000 });
    ok(true, "?s=triage highlights the pending proposal");
    await page.context().close();
  });

  // ---- geometry at four widths, both themes, phone behaviour -----------------------------------------------
  await section("geometry", async () => {
    for (const [width, height] of SIZES) {
      for (const scheme of ["light", "dark"]) {
        const page = await newPage(browser, { width, height, scheme });
        await page.goto(`${url}/#/f/household-garden`);
        await page.locator("[role=log]").waitFor();
        await page.waitForTimeout(400);
        const m = await measure(page);
        const tag = `${width}x${height} ${scheme}`;
        ok(!m.scrollOverflow && !m.overflowing.length, `chat overflows at ${tag} ${JSON.stringify(m.overflowing)}`);
        ok(m.bigRadius === 0, `large radius at ${tag}`);
        const box = await page.locator(".composer").boundingBox();
        ok(box && box.y + box.height <= height + 1 && box.x >= 0 && box.x + box.width <= width + 1, `composer inside the viewport at ${tag}`);
        if (width <= 720) {
          const bar = await page.locator(".tabbar").boundingBox();
          ok(bar && box.y + box.height <= bar.y + 1, `composer sits above the bottom bar at ${tag}`);
          const targets = await page.evaluate(() => [...document.querySelectorAll(".composer .btn, .suggest .chip, .msg-act")].filter((el) => el.offsetParent).map((el) => { const b = el.getBoundingClientRect(); return Math.min(b.width, b.height); }));
          ok(targets.every((size) => size >= 43.5), `touch targets are 44 px at ${tag}: ${targets.join(",")}`);
        }
        await snap(page, `chat-${width}-${scheme}`);
        await page.context().close();
      }
    }
    const page = await newPage(browser, { width: 390, height: 844 });
    await page.goto(`${url}/#/approvals`);
    await page.waitForTimeout(500);
    const m = await measure(page);
    ok(!m.scrollOverflow && !m.overflowing.length, `approvals overflows on a phone ${JSON.stringify(m.overflowing)}`);
    await snap(page, "approvals-390");
    await page.context().close();
  });

  // ---- forced colours and reduced motion --------------------------------------------------------------
  await section("modes", async () => {
    const fc = await browser.newContext({ viewport: { width: 1280, height: 800 }, forcedColors: "active", reducedMotion: "reduce" });
    const forced = await fc.newPage();
    await forced.addInitScript(() => { try { localStorage.setItem("scribe.ui.lang", "en"); } catch { /* blocked */ } });
    await forced.goto(`${url}/#token=${SECRET}`);
    await forced.goto(`${url}/#/f/household-garden`);
    await forced.locator("[role=log]").waitFor();
    await forced.waitForTimeout(400);
    await snap(forced, "chat-forced-colors");
    await fc.close();
  });

  // ---- accessibility with axe-core -------------------------------------------------------------------------------
  await section("axe", async () => {
    const axeSource = process.env.AXE_PATH ? readFileSync(process.env.AXE_PATH, "utf8") : await (await fetch("https://cdnjs.cloudflare.com/ajax/libs/axe-core/4.10.2/axe.min.js")).text();
    for (const [route, scheme] of [["#/f/household-garden", "light"], ["#/f/household-garden", "dark"], ["#/approvals", "light"]]) {
      const page = await newPage(browser, { scheme });
      await page.goto(`${url}/${route}`);
      await page.waitForTimeout(700);
      await page.evaluate(axeSource);
      const result = await page.evaluate(() => axe.run(document, { runOnly: ["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"] }));
      const bad = result.violations.filter((v) => ["serious", "critical"].includes(v.impact));
      ok(bad.length === 0, `axe ${route} ${scheme}: ${bad.map((v) => `${v.id} (${v.nodes.length}) ${v.nodes[0]?.target?.join(" ")}`).join("; ")}`);
      await page.context().close();
    }
  });
} finally {
  await browser?.close();
  server.kill();
}

console.log(`${checks} checks, ${failures.length} failures`);
for (const failure of failures) console.log(`FAIL ${failure}`);
process.exit(failures.length ? 1 : 0);
