// SPDX-License-Identifier: AGPL-3.0-only
// End to end for reading: note text in Markdown (no HTML or script link
// interpreted), search without duplicates and excerpts without syntax, compact space on phone
// (tabs and list start above the bottom bar), breadcrumb on one line.
// Desktop and phone, invented data.
//
//   node reading.mjs ../../target/debug/arcula      (SHOTS=folder keeps the screenshots)
import { spawn, execFileSync } from "node:child_process";
import { rmSync, mkdtempSync, mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import assert from "node:assert/strict";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/arcula");
const port = Number(process.env.E2E_PORT || 18798);
const url = `http://127.0.0.1:${port}`;
const shots = process.env.SHOTS;
const dir = mkdtempSync(join(tmpdir(), "arcula-reading-"));
const env = { ...process.env, ARCULA_DB: join(dir, "arcula.db"), ARCULA_DATA_DIR: dir };
const cli = (...args) => execFileSync(binary, args, { env, encoding: "utf8" });
cli("init");
const server = spawn(binary, ["serve", "--bind", `127.0.0.1:${port}`], { env, stdio: ["ignore", "ignore", "inherit"] });
await new Promise((r) => setTimeout(r, 1500));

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

const RICH = [
  "# Todo",
  "",
  "Texte d'introduction avec du **gras**, de l'*italique* et un [lien d'exemple](https://exemple.org/page).",
  "",
  "## Étapes",
  "",
  "- premier point",
  "- second point avec `du code`",
  "  - sous-point",
  "",
  "1. un",
  "2. deux",
  "",
  "> une citation",
  "",
  "[piège](javascript:window.__xss=1) et ![image](https://exemple.org/photo.png)",
  "",
  "<img src=x onerror=\"window.__xss=1\"> <script>window.__xss=1</script>",
  "",
  "<div onclick=\"window.__xss=1\">bloc</div>",
  "",
  "| Version | Statut | Responsable | Vérification | Emplacement |",
  "| --- | --- | --- | --- | --- |",
  "| 20260101.2 | Disponible | Développement | Contrôle automatique réussi avant publication | `exemple/dossier/configuration.toml` |",
  "| 20260102.1 | Programmée | Documentation | Relecture | https://exemple.org/une/adresse/plutot/longue |",
].join("\n");
const LONG_PARENT = "Projets d'exemple au long cours";
const LONG_CHILD = "Outillage d'exemple (coffre, intégration continue, poste de développement, sauvegardes)";

// DOM measurements, shared by the three screens.
const measure = () => {
  const cs = (el) => getComputedStyle(el);
  const box = (el) => el && el.getBoundingClientRect();
  const out = {
    pageScrollWidth: document.documentElement.scrollWidth,
    pageClientWidth: document.documentElement.clientWidth,
    viewportHeight: window.innerHeight,
  };
  const trail = document.querySelector(".crumbs.trail");
  if (trail) {
    const links = [...trail.querySelectorAll("a")];
    const last = links[links.length - 1];
    const tops = new Set(links.map((a) => Math.round(box(a).top)));
    // One line = all levels on the same row. The vertical padding of the
    // links (their touch target) thickens the trail without wrapping it: the row
    // is counted on the tops of the links, not on the height of the trail.
    const lineHeight = parseFloat(cs(trail).lineHeight);
    const rows = new Set(links.map((a) => Math.round(box(a).top / lineHeight)));
    out.trail = {
      lines: rows.size,
      distinctTops: tops.size,
      whiteSpace: cs(trail).whiteSpace,
      lastTextOverflow: cs(last).textOverflow,
      lastCut: last.scrollWidth > last.clientWidth,
      lastText: last.textContent,
      overflowsBox: trail.scrollWidth > trail.clientWidth + 1,
    };
  }
  const md = document.querySelector(".note.md");
  if (md) {
    // A word of a table stays in one piece: a wide table scrolls in its own box.
    const cut = [];
    for (const cell of md.querySelectorAll("th, td")) {
      const walker = document.createTreeWalker(cell, NodeFilter.SHOW_TEXT);
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        for (const word of node.data.matchAll(/[\p{L}\p{N}.]+/gu)) {
          const range = document.createRange();
          range.setStart(node, word.index);
          range.setEnd(node, word.index + word[0].length);
          if (new Set([...range.getClientRects()].map((r) => Math.round(r.top))).size > 1) cut.push(word[0]);
        }
      }
    }
    out.tables = { count: md.querySelectorAll("table").length, cut };
    out.markdown = {
      headings: md.querySelectorAll("h1, h2").length,
      lists: md.querySelectorAll("ul, ol").length,
      strong: md.querySelectorAll("strong").length,
      links: [...md.querySelectorAll("a")].map((a) => a.getAttribute("href")),
      scripts: md.querySelectorAll("script, img, iframe, svg, div").length,
      handlers: [...md.querySelectorAll("*")].filter((el) => [...el.attributes].some((a) => /^on/i.test(a.name))).length,
      rawSyntax: /(^|\n)\s*(#{1,6}\s|[-*+]\s)/.test(md.innerText) || md.innerText.includes("**"),
      xss: window.__xss === 1,
    };
  }
  const excerpts = [...document.querySelectorAll("ul.notes .excerpt")].map((el) => el.textContent);
  out.excerpts = {
    count: excerpts.length,
    withSyntax: excerpts.filter((t) => /(^|\s)#{1,6}\s|(^|\s)[-*+]\s\S|\*\*|\]\(/.test(t)),
  };
  const hrefs = [...document.querySelectorAll("ul.notes li > a, ul.notes li > div > a")].map((a) => a.getAttribute("href"));
  out.results = { count: hrefs.length, distinct: new Set(hrefs).size };
  const bar = document.querySelector("nav.tabs");
  const barTop = bar && cs(bar).position === "fixed" ? box(bar).top : window.innerHeight;
  const filters = document.querySelector(".chips.filters");
  if (filters) {
    const feed = [...document.querySelectorAll("ul.notes:not(.pins) > li")][0];
    const pins = [...document.querySelectorAll("ul.pins > li")].map((li) => Math.round(box(li).height));
    out.space = {
      bottomBarTop: Math.round(barTop),
      filtersBottom: Math.round(box(filters).bottom),
      firstNoteTop: feed ? Math.round(box(feed).top) : null,
      firstNoteBottom: feed ? Math.round(box(feed).bottom) : null,
      pinnedRowHeights: pins,
    };
  }
  return out;
};

const noOverflow = (m, where) =>
  assert.ok(m.pageScrollWidth <= m.pageClientWidth, `${where}: no horizontal scrolling (${m.pageScrollWidth} > ${m.pageClientWidth})`);

try {
  if (shots) mkdirSync(shots, { recursive: true });
  const browser = await chromium.launch({ headless: true });
  const desktop = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "fr-FR" });
  const page = await desktop.newPage();
  await page.goto(url + "/");
  await page.fill('form[action="/onboarding"] input[name="account"]', "essai");
  const accept = page.locator('form[action="/onboarding"] input[name="accept"]');
  if (await accept.count()) await accept.check();
  await page.click('form[action="/onboarding"] button[type="submit"]');
  await page.waitForLoadState("networkidle");
  if (new URL(page.url()).pathname === "/mem/setup" || (await page.goto(`${url}/mem/app`), new URL(page.url()).pathname === "/mem/setup")) {
    await page.check('form.setup-storage input[value="sqlite"]');
    await page.click('form.setup-storage button[type="submit"]');
    await page.waitForLoadState("networkidle");
  }
  key = cli("key", "create", "essai", "--label", "e2e").match(/\b[A-Za-z0-9_-]{32,}\b/)[0];

  await tool("space_create", { name: "projets", label: LONG_PARENT });
  await tool("space_create", { name: "outillage", label: LONG_CHILD, parent: "projets" });
  await tool("space_create", { name: "outillage-annexe", label: "Annexe d'exemple pour le poste de développement", parent: "outillage" });
  // A todo replaced by a new note: only the new one is active.
  const old = await tool("memory_write", { space: "outillage-annexe", title: "Todo", body: RICH, tags: ["todo"], pinned: true });
  const todo = await tool("memory_write", { space: "outillage-annexe", title: "Todo", body: RICH, tags: ["todo"], pinned: true, replaces: old.note.id });
  for (let i = 1; i <= 3; i++) {
    await tool("memory_write", { space: "outillage-annexe", title: `Plan d'exemple ${i}`, body: `## Plan ${i}\n\n- étape une\n- étape deux\n\n**Statut** : en cours`, tags: ["plan"], pinned: true });
  }
  for (let i = 1; i <= 10; i++) await tool("memory_write", { space: "outillage-annexe", title: `Note d'exemple ${i}`, body: `# Note ${i}\n\n- point ${i}` });
  const notePath = `/mem/app/note/outillage-annexe/${todo.note.id}`;
  const shoot = async (p, name) => { if (shots) await p.screenshot({ path: join(shots, `${name}.png`) }); };

  // The keyboard skip link must stay above the sticky header.
  const skipFailures = [];
  let skipCases = 0;
  for (const width of [320, 390, 800]) {
    for (const [locale, label] of [["fr-FR", "Aller au contenu"], ["en-GB", "Skip to content"]]) {
      for (const colorScheme of ["light", "dark"]) {
        const context = await browser.newContext({
          viewport: { width, height: 844 }, locale, colorScheme,
          storageState: await desktop.storageState(),
        });
        const keyboardPage = await context.newPage();
        for (const route of ["/mem/account", "/mem/app/search?q=todo"]) {
          await keyboardPage.goto(url + route);
          await keyboardPage.keyboard.press("Tab");
          const link = keyboardPage.getByRole("link", { name: label, exact: true });
          const measured = await link.evaluate((element) => {
            const box = element.getBoundingClientRect();
            const style = getComputedStyle(element);
            const outline = parseFloat(style.outlineWidth) + parseFloat(style.outlineOffset);
            const covered = [box.left + 8, (box.left + box.right) / 2, box.right - 8].some((x) =>
              [box.top + 8, (box.top + box.bottom) / 2, box.bottom - 8].some((y) =>
                !element.contains(document.elementFromPoint(x, y))));
            return {
              focused: element === document.activeElement,
              outline: style.outlineStyle !== "none" && outline > 0,
              inViewport: box.top >= outline && box.left >= outline &&
                box.bottom + outline <= innerHeight && box.right + outline <= innerWidth,
              covered,
            };
          });
          await keyboardPage.keyboard.press("Enter");
          const focusedContent = await keyboardPage.locator("#contenu").evaluate((main) =>
            location.hash === "#contenu" && document.activeElement === main);
          skipCases++;
          if (!measured.focused || !measured.outline || !measured.inViewport || measured.covered || !focusedContent) {
            skipFailures.push({ route, width, locale, colorScheme, ...measured, focusedContent });
          }
        }
        await context.close();
      }
    }
  }
  assert.equal(skipCases, 24);
  assert.deepEqual(skipFailures, [], JSON.stringify(skipFailures));
  console.log(`ok: skip link visible and focus on content (${skipCases}/24)`);

  const report = {};
  for (const [label, context] of [["desktop", desktop], ["phone", await browser.newContext({ viewport: { width: 390, height: 844 }, locale: "fr-FR", deviceScaleFactor: 2, isMobile: true, hasTouch: true, storageState: await desktop.storageState() })]]) {
    const p = label === "desktop" ? page : await context.newPage();
    const phone = label === "phone";

    // 1 and 4. Reading a note: rendered Markdown, nothing interpreted, breadcrumb on one line.
    await p.goto(url + notePath);
    let m = await p.evaluate(measure);
    noOverflow(m, `${label} note`);
    // "# Todo" repeats the title: it is not displayed, "## Étapes" stays.
    assert.ok(m.markdown.headings >= 1 && m.markdown.lists >= 2 && m.markdown.strong >= 1, `${label}: rendered Markdown ${JSON.stringify(m.markdown)}`);
    assert.deepEqual(m.markdown.links.filter((h) => !/^https:\/\//.test(h)), [], `${label}: safe links only`);
    assert.equal(m.markdown.scripts, 0, `${label}: no raw HTML element`);
    assert.equal(m.markdown.handlers, 0, `${label}: no on… attribute`);
    assert.equal(m.markdown.xss, false, `${label}: no script executed`);
    assert.equal(m.markdown.rawSyntax, false, `${label}: no syntax visible`);
    assert.equal(m.tables.count, 1, `${label}: table rendered`);
    assert.deepEqual(m.tables.cut, [], `${label}: no word cut in a table`);
    assert.equal(m.trail.lines, 1, `${label}: breadcrumb on one line ${JSON.stringify(m.trail)}`);
    assert.equal(m.trail.distinctTops, 1, `${label}: levels aligned`);
    assert.equal(m.trail.whiteSpace, "nowrap");
    assert.equal(m.trail.lastTextOverflow, "ellipsis");
    if (phone) assert.ok(m.trail.lastCut, `${label}: last level shortened (${m.trail.lastText})`);
    report[`${label} note`] = { trail: m.trail, markdown: m.markdown };
    await shoot(p, `note-${phone ? "phone" : "desktop"}`);

    // 2. Search: a single "Todo", excerpts without syntax.
    await p.goto(`${url}/mem/app/search?q=todo`);
    m = await p.evaluate(measure);
    noOverflow(m, `${label} search`);
    assert.equal(m.results.count, m.results.distinct, `${label}: no duplicate`);
    const todos = await p.locator("ul.notes .nt", { hasText: /^Todo$/ }).count();
    assert.equal(todos, 1, `${label}: the replaced todo does not show`);
    assert.deepEqual(m.excerpts.withSyntax, [], `${label}: excerpts without syntax`);
    await p.goto(`${url}/mem/app/search?q=exemple`);
    m = await p.evaluate(measure);
    assert.equal(m.results.count, m.results.distinct, `${label}: no duplicate (example)`);
    assert.deepEqual(m.excerpts.withSyntax, [], `${label}: excerpts without syntax (example)`);
    report[`${label} search`] = m.results;
    await shoot(p, `search-${phone ? "phone" : "desktop"}`);

    // 3. Space: compact pinned notes, tabs and list start in the first screen.
    await p.goto(`${url}/mem/app/space/outillage-annexe`);
    m = await p.evaluate(measure);
    noOverflow(m, `${label} space`);
    assert.deepEqual(m.excerpts.withSyntax, [], `${label}: pinned note excerpts without syntax`);
    assert.equal(m.space.pinnedRowHeights.length, 4);
    // One row per pinned note: title alone on phone, title and one preview line on desktop.
    assert.ok(Math.max(...m.space.pinnedRowHeights) <= (phone ? 56 : 72), `${label}: compact pinned notes ${m.space.pinnedRowHeights}`);
    if (phone) {
      assert.ok(m.space.filtersBottom <= m.space.bottomBarTop, `${label}: tabs above the bottom bar ${JSON.stringify(m.space)}`);
      assert.ok(m.space.firstNoteTop !== null && m.space.firstNoteTop < m.space.bottomBarTop - 24, `${label}: list start visible ${JSON.stringify(m.space)}`);
    }
    report[`${label} space`] = m.space;
    await shoot(p, `space-${phone ? "phone" : "desktop"}`);
  }

  // A long reference is readable without scrolling the whole page sideways.
  const matchingReference = "fixture" + "W".repeat(72);
  const missingReference = "missing" + "W".repeat(72);
  await tool("memory_write", {
    space: "outillage-annexe", title: "Exemple de référence",
    body: "Contenu fictif. ".repeat(20) + matchingReference,
  });
  const overflow = [];
  let referenceCases = 0;
  for (const width of [320, 390]) {
    for (const locale of ["fr-FR", "en-GB"]) {
      for (const colorScheme of ["light", "dark"]) {
        const context = await browser.newContext({
          viewport: { width, height: 844 }, locale, colorScheme,
          storageState: await desktop.storageState(),
        });
        const searchPage = await context.newPage();
        for (const [reference, count] of [[matchingReference, 1], [missingReference, 0]]) {
          await searchPage.goto(`${url}/mem/app/search?q=${encodeURIComponent(reference)}`);
          const summary = searchPage.locator(".mem-main > p.meta");
          assert.ok((await summary.innerText()).includes(reference));
          assert.equal(await searchPage.locator(".mem-main ul.notes > li").count(), count);
          const measured = await summary.evaluate((element) => {
            const range = document.createRange();
            range.selectNodeContents(element);
            const lineCount = new Set([...range.getClientRects()].map((rect) => rect.top)).size;
            return {
              viewport: document.documentElement.clientWidth,
              scrollWidth: document.documentElement.scrollWidth,
              summaryWidth: element.clientWidth,
              summaryScrollWidth: element.scrollWidth,
              lineCount,
            };
          });
          referenceCases++;
          if (measured.scrollWidth !== measured.viewport ||
              measured.summaryScrollWidth > measured.summaryWidth || measured.lineCount < 2) {
            overflow.push({ width, locale, colorScheme, count, ...measured });
          }
        }
        await context.close();
      }
    }
  }
  assert.equal(referenceCases, 16);
  assert.deepEqual(overflow, [], JSON.stringify(overflow));
  console.log(`ok: long reference readable without horizontal scrolling (${referenceCases}/16)`);

  // The "Désépingler" icon keeps its accessible name and works.
  await page.goto(`${url}/mem/app/space/outillage-annexe`);
  await page.locator("details#pinned li", { hasText: "Plan d'exemple 1" }).getByRole("button", { name: "Désépingler" }).click();
  await page.waitForURL(/\/mem\/app\/space\/outillage-annexe/);
  assert.equal(await page.locator("details#pinned li").count(), 3);
  await browser.close();
  console.log(JSON.stringify(report));
  console.log("ok: safe Markdown, search without duplicates, excerpts without syntax, compact space on phone, breadcrumb on one line");
} finally {
  server.kill();
  rmSync(dir, { recursive: true, force: true });
}
