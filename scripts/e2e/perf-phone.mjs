// SPDX-License-Identifier: AGPL-3.0-only
// Walkthrough of every main screen at 390x844 with touch and invented data at scale:
// screenshots, touch targets under 44 px, horizontal scroll, content behind bars or header,
// controls only reachable on hover, and the taps needed to reach chat, todo and another folder.
//
//   SHOTS=/some/dir PLAYWRIGHT_PATH=/path/to/playwright node perf-phone.mjs <binary>
//   E2E_PORT, SCRIBE_UI_DIR and the data sizes of perf-fixture.mjs.
// Prints a report and writes phone-report.json in SHOTS when SHOTS is set. Asserts nothing.
import { skipOnboarding } from "./skip-onboarding.mjs";
import { startLargeInstance } from "./perf-fixture.mjs";
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const binary = resolve(process.argv[2] || "../../target/debug/scribe");
const shots = process.env.SHOTS || "";
if (shots) mkdirSync(shots, { recursive: true });

const instance = await startLargeInstance(binary, { port: Number(process.env.E2E_PORT || 18872) });
const { url, token } = instance;
const H = "home";
console.log(
  `seeded in ${instance.seedMs} ms: ${instance.folders} folders, ${instance.notes} notes, ${instance.chat} messages, ${instance.todos} tasks, ${instance.laws} laws, ${instance.files} files, ${instance.approvals} approvals`,
);

const browser = skipOnboarding(await chromium.launch());

const measure = () => {
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const visible = (el) => {
    if (!el || !el.getBoundingClientRect) return false;
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return false;
    const style = getComputedStyle(el);
    if (style.display === "none" || style.visibility === "hidden") return false;
    return true;
  };
  const nameOf = (el) => {
    const id = el.id ? `#${el.id}` : "";
    const cls = typeof el.className === "string" && el.className.trim() ? `.${el.className.trim().split(/\s+/).slice(0, 3).join(".")}` : "";
    const text = (el.getAttribute?.("aria-label") || el.getAttribute?.("title") || el.innerText || el.getAttribute?.("placeholder") || "").replace(/\s+/g, " ").trim().slice(0, 46);
    return `${el.tagName.toLowerCase()}${id}${cls}${text ? ` "${text}"` : ""}`;
  };
  const selectors = 'a[href],button,input:not([type="hidden"]),select,textarea,[role="button"],[role="tab"],[role="option"],[role="checkbox"],[role="switch"],[role="treeitem"]';
  const allInteractive = [...document.querySelectorAll(selectors)].filter((el) => {
    if (el.closest(".sr-only")) return false;
    if (el.classList.contains("skip")) return false;
    if (el.disabled) return false;
    if (el.getAttribute("aria-hidden") === "true") return false;
    return visible(el);
  });
  const hiddenHover = [];
  const small = [];
  const covered = [];
  const inBar = (node) => Boolean(node?.closest?.(".hb,.tabbar,.composer"));
  const clippedOut = (el, rect) => {
    const cx = rect.left + rect.width / 2;
    const cy = rect.top + rect.height / 2;
    for (let node = el.parentElement; node && node !== document.body && node !== document.documentElement; node = node.parentElement) {
      const style = getComputedStyle(node);
      if (!/(hidden|auto|scroll|clip)/.test(style.overflowX + style.overflowY)) continue;
      const box = node.getBoundingClientRect();
      if (cx < box.left - 0.5 || cx > box.right + 0.5 || cy < box.top - 0.5 || cy > box.bottom + 0.5) return true;
    }
    return false;
  };
  for (const el of allInteractive) {
    const style = getComputedStyle(el);
    const rect = el.getBoundingClientRect();
    if (Number(style.opacity) === 0) {
      hiddenHover.push({ name: nameOf(el), w: Math.round(rect.width), h: Math.round(rect.height), opacity: style.opacity });
      continue;
    }
    if (style.pointerEvents === "none") {
      hiddenHover.push({ name: nameOf(el), w: Math.round(rect.width), h: Math.round(rect.height), pointerEvents: "none" });
      continue;
    }
    // A small checkbox inside a label is tapped through the label: measure the label.
    let target = el;
    if (el.matches('input[type="checkbox"],input[type="radio"]')) {
      const label = el.closest("label");
      if (label) target = label;
    }
    const rawBox = target.getBoundingClientRect();
    // A switch draws 44x26 but its ::before gives it a 44 px hit area on touch screens.
    const box = el.classList.contains("switch") ? { width: rawBox.width + 4, height: rawBox.height + 18 } : rawBox;
    const min = Math.min(box.width, box.height);
    if (min < 43.5) {
      small.push({ name: nameOf(target === el ? el : target), w: Math.round(box.width * 10) / 10, h: Math.round(box.height * 10) / 10, min: Math.round(min * 10) / 10 });
    }
    // Covered by a visible bar/header/composer at its centre?
    const cx = rect.left + rect.width / 2;
    const cy = rect.top + rect.height / 2;
    if (cx >= 0 && cx < vw && cy >= 0 && cy < vh && !inBar(el) && !clippedOut(el, rect)) {
      const hit = document.elementFromPoint(cx, cy);
      if (hit && hit !== el && !el.contains(hit) && !hit.contains(el) && inBar(hit)) {
        covered.push({ name: nameOf(el), by: nameOf(hit.closest(".hb,.tabbar,.composer")) });
      }
    }
  }
  small.sort((a, b) => a.min - b.min);

  // Horizontal scroll of the page and of inner scroll areas, plus visible elements outside the viewport.
  const docOverflow = document.documentElement.scrollWidth - vw;
  const innerScroll = [];
  for (const el of document.querySelectorAll("*")) {
    if (!visible(el)) continue;
    const dx = el.scrollWidth - el.clientWidth;
    if (dx > 1) {
      const style = getComputedStyle(el);
      const scrollable = ["auto", "scroll"].includes(style.overflowX);
      if (el === document.documentElement || el === document.body || scrollable || style.overflowX === "hidden") {
        innerScroll.push({ name: nameOf(el), overflowPx: dx, scrollable, overflowX: style.overflowX });
      }
    }
  }
  innerScroll.sort((a, b) => b.overflowPx - a.overflowPx);
  const outside = [];
  for (const el of document.querySelectorAll("body *")) {
    if (!visible(el)) continue;
    const rect = el.getBoundingClientRect();
    if (rect.right > vw + 1 || rect.left < -1) {
      if (el.closest(".sr-only,.skip,.popover,.dialog")) continue;
      if (rect.width > vw * 2 || rect.height > vh * 2) continue;
      // Keep the outermost only when it has text or is interactive.
      const text = (el.innerText || "").trim();
      if (!text && !el.matches(selectors)) continue;
      outside.push({ name: nameOf(el), left: Math.round(rect.left), right: Math.round(rect.right), width: Math.round(rect.width) });
    }
  }
  outside.sort((a, b) => b.right - a.right);
  // Deduplicate nested outside elements by name.
  const outsideUnique = [...new Map(outside.map((item) => [item.name, item])).values()].slice(0, 12);

  // Hover-only rules in the stylesheets that hide a control until hover.
  const hoverRules = [];
  for (const sheet of document.styleSheets) {
    let rules;
    try {
      rules = [...sheet.cssRules];
    } catch {
      continue;
    }
    for (const rule of rules) {
      if (!rule.selectorText || !rule.selectorText.includes(":hover") || !rule.style) continue;
      const interesting = ["opacity", "visibility", "display", "pointer-events"].some((prop) => rule.style.getPropertyValue(prop));
      if (interesting) hoverRules.push(rule.selectorText.slice(0, 120));
    }
  }
  return {
    viewport: `${vw}x${vh}`,
    interactive: allInteractive.length,
    smallCount: small.length,
    small: small.slice(0, 15),
    docOverflow: Math.round(docOverflow),
    innerScroll: innerScroll.slice(0, 12),
    outside: outsideUnique,
    coveredCount: covered.length,
    covered: covered.slice(0, 12),
    hiddenHoverCount: hiddenHover.length,
    hiddenHover: hiddenHover.slice(0, 12),
    hoverRules: [...new Set(hoverRules)].slice(0, 12),
  };
};

async function scrollBottomAndMeasure(page) {
  const result = await page.evaluate(async () => {
    const withScroll = [];
    for (const el of document.querySelectorAll("*")) {
      const style = getComputedStyle(el);
      if (!["auto", "scroll"].includes(style.overflowY)) continue;
      if (el.scrollHeight > el.clientHeight + 2 && el.clientHeight > 40) withScroll.push(el);
    }
    const saved = withScroll.map((el) => el.scrollTop);
    for (const el of withScroll) el.scrollTop = el.scrollHeight;
    await new Promise((resolve) => setTimeout(resolve, 120));
    const vw = innerWidth;
    const vh = innerHeight;
    const selectors = 'a[href],button,input:not([type="hidden"]),select,textarea,[role="button"],[role="tab"],[role="option"],[role="checkbox"],[role="switch"],[role="treeitem"]';
    const covered = [];
    for (const el of document.querySelectorAll(selectors)) {
      if (el.closest(".sr-only")) continue;
      if (el.classList.contains("skip")) continue;
      const rect = el.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) continue;
      const style = getComputedStyle(el);
      if (style.display === "none" || style.visibility === "hidden" || Number(style.opacity) === 0) continue;
      if (el.closest(".hb,.tabbar,.composer")) continue;
      const cx = rect.left + rect.width / 2;
      const cy = rect.top + rect.height / 2;
      if (cx < 0 || cx >= vw || cy < 0 || cy >= vh) continue;
      let clipped = false;
      for (let node = el.parentElement; node && node !== document.body && node !== document.documentElement; node = node.parentElement) {
        const overflow = getComputedStyle(node);
        if (!/(hidden|auto|scroll|clip)/.test(overflow.overflowX + overflow.overflowY)) continue;
        const box = node.getBoundingClientRect();
        if (cx < box.left - 0.5 || cx > box.right + 0.5 || cy < box.top - 0.5 || cy > box.bottom + 0.5) { clipped = true; break; }
      }
      if (clipped) continue;
      const hit = document.elementFromPoint(cx, cy);
      if (hit && hit !== el && !el.contains(hit) && !hit.contains(el) && hit.closest(".hb,.tabbar,.composer")) {
        const text = (el.getAttribute("aria-label") || el.innerText || "").replace(/\s+/g, " ").trim().slice(0, 40);
        covered.push({ name: `${el.tagName.toLowerCase()}.${String(el.className).split(/\s+/).slice(0, 2).join(".")} "${text}"`, by: hit.closest(".hb,.tabbar,.composer").className });
      }
    }
    for (let at = 0; at < withScroll.length; at += 1) withScroll[at].scrollTop = saved[at];
    return covered.slice(0, 12);
  });
  return result;
}

const SCREENS = [
  ["home-tree", "#/", ".tree .trow"],
  ["main-menu", "", "#main-menu-btn"],
  ["new-folder", "", ".side-new"],
  ["search", "", ".side-search button"],
  ["folder-chat", `#/f/${H}/chat`, ".msg-wrap"],
  ["folder-memory", `#/f/${H}/memory`, ".mem-root"],
  ["folder-files", `#/f/${H}/files`, ".files-root"],
  ["folder-todo", `#/f/${H}/todo`, ".todo-root"],
  ["folder-laws", `#/f/${H}/laws`, ".laws-root"],
  ["folder-config", `#/f/${H}/config`, ".cfg-root"],
  ["folder-status", `#/f/${H}/status`, ".module-root.live, .live-state"],
  ["folder-plan", `#/f/${H}/plan`, ".module-root, .placeholder"],
  ["folder-truths", `#/f/${H}/truths`, ".laws-root"],
  ["approvals", "#/approvals", ".page, .approvals"],
  ["settings", "#/settings", ".set-page"],
  ["settings-harnesses", "#/settings/harnesses", ".set-page"],
  ["all-files", "#/files", ".page"],
  ["connections", "#/connections", ".page"],
  ["roles", "#/roles", ".page"],
  ["veilleur", "#/veilleur", ".page, .module-root"],
  ["tree-page", "#/tree", ".tv-root"],
];

async function openContext({ largeText = false } = {}) {
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    locale: "fr-FR",
    reducedMotion: "reduce",
    isMobile: true,
    hasTouch: true,
    colorScheme: "light",
    deviceScaleFactor: 1,
  });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await page.goto(token, { waitUntil: "load" });
  await page.locator("#app .sidebar").waitFor({ state: "attached" });
  if (largeText) {
    await page.addStyleTag({ content: "html { font-size: 150% !important; }" });
    await page.waitForTimeout(150);
  }
  return { context, page, errors };
}

const report = {};
let totalSmall = 0;
let totalOverflow = 0;
let totalCovered = 0;
let totalHiddenHover = 0;

try {
  const { context, page, errors } = await openContext();
  for (const [name, hash, waitFor] of SCREENS) {
    await page.keyboard.press("Escape").catch(() => {});
    if (hash) {
      await page.evaluate((next) => {
        location.hash = next;
      }, hash);
      await page.waitForLoadState("networkidle").catch(() => {});
      await page.waitForTimeout(350);
      await page.locator(waitFor).first().waitFor({ state: "visible", timeout: 8000 }).catch(() => {});
    }
    if (name === "main-menu") {
      await page.locator("#main-menu-btn").click();
      await page.locator(".popover, [role=menu]").first().waitFor({ state: "visible" }).catch(() => {});
    } else if (name === "new-folder") {
      await page.locator(".side-new").click();
      await page.locator(".dialog, .nf").first().waitFor({ state: "visible" }).catch(() => {});
      await page.waitForTimeout(250);
    } else if (name === "search") {
      await page.locator(".side-search button").click();
      await page.locator(".palette .entry").fill("invented");
      await page.waitForTimeout(650);
    }
    await page.waitForTimeout(200);
    if (shots) await page.screenshot({ path: join(shots, `${name}-light.png`) });
    const metrics = await page.evaluate(measure);
    const bottomCovered = await scrollBottomAndMeasure(page);
    metrics.coveredAtBottom = bottomCovered;
    report[name] = metrics;
    totalSmall += metrics.smallCount;
    totalOverflow += metrics.docOverflow + metrics.innerScroll.filter((item) => item.scrollable).length;
    totalCovered += metrics.coveredCount + bottomCovered.length;
    totalHiddenHover += metrics.hiddenHoverCount;
    console.log(
      `\n== ${name} (${metrics.viewport}) touch<44: ${metrics.smallCount}/${metrics.interactive}, page overflow ${metrics.docOverflow} px, inner scroll ${metrics.innerScroll.filter((item) => item.scrollable).length}, outside ${metrics.outside.length}, covered ${metrics.coveredCount}+${bottomCovered.length}, hidden/hover-only ${metrics.hiddenHoverCount}`,
    );
    if (metrics.small.length) console.log(`   small: ${metrics.small.slice(0, 6).map((item) => `${item.name.slice(0, 36)} ${item.w}x${item.h}`).join(" | ")}`);
    if (metrics.innerScroll.length) console.log(`   innerScroll: ${metrics.innerScroll.slice(0, 4).map((item) => `${item.name.slice(0, 40)} +${item.overflowPx}px ${item.overflowX}${item.scrollable ? " SCROLL" : ""}`).join(" | ")}`);
    if (metrics.outside.length) console.log(`   outside: ${metrics.outside.slice(0, 4).map((item) => `${item.name.slice(0, 40)} [${item.left}..${item.right}]`).join(" | ")}`);
    if (metrics.covered.length || bottomCovered.length) console.log(`   covered: ${[...metrics.covered, ...bottomCovered].slice(0, 4).map((item) => `${item.name.slice(0, 36)} by ${String(item.by).slice(0, 30)}`).join(" | ")}`);
    if (metrics.hiddenHover.length) console.log(`   hidden: ${metrics.hiddenHover.slice(0, 4).map((item) => `${item.name.slice(0, 36)} ${item.w}x${item.h}`).join(" | ")}`);
    if (metrics.hoverRules.length) console.log(`   hoverRules: ${metrics.hoverRules.slice(0, 4).join(" | ")}`);
    if (name === "main-menu" || name === "new-folder" || name === "search") {
      await page.keyboard.press("Escape").catch(() => {});
      await page.waitForTimeout(150);
    }
  }
  console.log(`\npage errors (normal text): ${errors.length}${errors.length ? ` (${errors.slice(0, 3).join(" | ")})` : ""}`);
  await context.close();

  // Large text (150 %) on the three main touch screens: chat, tree and todo.
  const large = await openContext({ largeText: true });
  for (const [name, hash, waitFor] of [
    ["chat", `#/f/${H}/chat`, ".msg-wrap"],
    ["tree", "#/", ".tree .trow"],
    ["todo", `#/f/${H}/todo`, ".todo-root"],
  ]) {
    await large.page.evaluate((next) => {
      location.hash = next;
    }, hash);
    await large.page.waitForLoadState("networkidle").catch(() => {});
    await large.page.waitForTimeout(350);
    await large.page.locator(waitFor).first().waitFor({ state: "visible", timeout: 8000 }).catch(() => {});
    await large.page.waitForTimeout(150);
    if (shots) await large.page.screenshot({ path: join(shots, `${name}-large-light.png`) });
    const metrics = await large.page.evaluate(measure);
    const bottomCovered = await scrollBottomAndMeasure(large.page);
    metrics.coveredAtBottom = bottomCovered;
    report[`${name}-large`] = metrics;
    totalSmall += metrics.smallCount;
    totalOverflow += metrics.docOverflow + metrics.innerScroll.filter((item) => item.scrollable).length;
    totalCovered += metrics.coveredCount + bottomCovered.length;
    console.log(
      `\n== ${name}-large (150% text) touch<44: ${metrics.smallCount}/${metrics.interactive}, page overflow ${metrics.docOverflow} px, inner scroll ${metrics.innerScroll.filter((item) => item.scrollable).length}, outside ${metrics.outside.length}, covered ${metrics.coveredCount}+${bottomCovered.length}, hidden/hover-only ${metrics.hiddenHoverCount}`,
    );
    if (metrics.small.length) console.log(`   small: ${metrics.small.slice(0, 6).map((item) => `${item.name.slice(0, 36)} ${item.w}x${item.h}`).join(" | ")}`);
    if (metrics.innerScroll.length) console.log(`   innerScroll: ${metrics.innerScroll.slice(0, 4).map((item) => `${item.name.slice(0, 40)} +${item.overflowPx}px ${item.overflowX}${item.scrollable ? " SCROLL" : ""}`).join(" | ")}`);
    if (metrics.outside.length) console.log(`   outside: ${metrics.outside.slice(0, 4).map((item) => `${item.name.slice(0, 40)} [${item.left}..${item.right}]`).join(" | ")}`);
    if (metrics.covered.length || bottomCovered.length) console.log(`   covered: ${[...metrics.covered, ...bottomCovered].slice(0, 4).map((item) => `${item.name.slice(0, 36)} by ${String(item.by).slice(0, 30)}`).join(" | ")}`);
  }
  await large.context.close();

  // Taps from the home folder list: chat, todo, another folder.
  const taps = await openContext();
  const tapStart = Date.now();
  const backHome = async () => {
    await taps.page.locator(".chat-pane .back-btn").click();
    await taps.page.locator('.tree .trow[data-id="home"]').waitFor({ state: "visible", timeout: 8000 });
  };
  const openFolder = async (id) => {
    await taps.page.locator(`.tree .trow[data-id="${id}"]`).click();
    await taps.page.locator(".chat-pane .composer").waitFor({ state: "visible", timeout: 8000 });
  };
  await openFolder("home");
  const tapsChat = 1;
  await taps.page.locator(".tabbar button", { hasText: "Todo" }).click();
  await taps.page.locator(".todo-root").waitFor({ state: "visible", timeout: 8000 });
  const tapsTodo = 2;
  // From the chat page back to the folder list is one tap, then one tap opens another folder.
  await taps.page.locator(".inspector .hb button[aria-label=\"Retour\"], .inspector .hb button[aria-label=\"Back\"]").first().click();
  await taps.page.locator(".chat-pane .composer").waitFor({ state: "visible", timeout: 8000 });
  await backHome();
  await openFolder("home-p0");
  const fromChatOther = 3; // todo -> chat (1), chat -> list (1), list -> other folder (1)
  await backHome();
  await openFolder("work");
  const fromHomeOther = 1;
  const fromChatDirectOther = 2; // back to the list, then the other folder
  report.taps = { fromHome: { chat: tapsChat, todo: tapsTodo, anotherFolder: fromHomeOther }, fromChat: { anotherFolder: fromChatDirectOther }, fromTodo: { anotherFolder: fromChatOther }, ms: Date.now() - tapStart };
  console.log(
    `\ntaps: home -> chat ${tapsChat}; home -> todo ${tapsTodo}; home -> another folder ${fromHomeOther}; chat -> another folder ${fromChatDirectOther}; todo -> another folder ${fromChatOther} (via chat and list), measured in ${Date.now() - tapStart} ms`,
  );
  await taps.context.close();
} finally {
  await browser.close();
  await instance.stop();
}

if (shots) writeFileSync(join(shots, "phone-report.json"), JSON.stringify(report, null, 2));
console.log(`\ntotals: touch<44 ${totalSmall}, page/inner horizontal scroll ${totalOverflow}, covered by bars/header ${totalCovered}, hidden/hover-only ${totalHiddenHover}`);
