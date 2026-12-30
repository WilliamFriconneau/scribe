// Acceptance checks for the prototype and for the future implementation.
// Usage: PLAYWRIGHT=/path/to/playwright BROWSER=/path/to/chrome BASE=http://127.0.0.1:8000/ node acceptance.mjs
import { createRequire } from 'node:module';
const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT || 'playwright');
const BASE = process.env.BASE || 'http://127.0.0.1:8000/';
const routes = ['/home', '/f/scribe/chat', '/f/house/chat', '/f/scribe/memory', '/f/journal/memory', '/f/scribe/files', '/f/scribe/files?v=code', '/f/house/files', '/f/scribe/todo', '/f/projets/todo', '/f/proje/todo', '/f/scribe/laws', '/f/scribe/truths', '/f/scribe/config', '/f/house/config', '/connections', '/files', '/settings', '/settings/harnesses', '/onboarding/1', '/onboarding/2', '/states', '/system'];
const sizes = [[1440, 900], [1280, 800], [390, 844], [360, 800]];
const fails = []; let checks = 0;
const ok = (cond, msg) => { checks++; if (!cond) fails.push(msg); };
const browser = await chromium.launch(process.env.BROWSER ? { executablePath: process.env.BROWSER } : {});
for (const [w, h] of sizes) for (const theme of ['light', 'dark']) {
  const ctx = await browser.newContext({ viewport: { width: w, height: h }, colorScheme: theme });
  const page = await ctx.newPage();
  const errors = []; page.on('pageerror', (e) => errors.push(e.message));
  await page.addInitScript((t) => { try { localStorage.setItem('sc2.theme', t); localStorage.setItem('sc2.lang', 'fr'); } catch (e) { /* blocked */ } }, theme);
  const widths = {};
  for (const r of routes) {
    await page.goto(BASE + 'index.html#' + r); await page.reload(); await page.waitForTimeout(250);
    const tag = `${w}x${h} ${theme} ${r}`;
    const res = await page.evaluate(() => {
      const vw = innerWidth; const bad = [];
      document.querySelectorAll('body *').forEach((e) => { const b = e.getBoundingClientRect(); if (!b.width || b.right <= vw + 1) return; if (e.closest('.kanban,.xscroll,.tbl-wrap,.suggest,.tabs,.code,.proto,.toasts,.scrim,.popover,.detail,.codemap')) return; if (getComputedStyle(e).position === 'fixed') return; bad.push(e.className.toString().slice(0, 24)); });
      const tabs = document.querySelector('.tabs'); const tabRows = tabs ? new Set([...tabs.children].map((c) => Math.round(c.getBoundingClientRect().top))).size : 1;
      const insp = document.querySelector('.inspector'); const pw = insp ? Math.round(insp.getBoundingClientRect().width) : 0;
      const multi = [...document.querySelectorAll('.chip,.badge,.status')].filter((e) => { const b = e.getBoundingClientRect(); return b.width && b.height > 40; }).length;
      const big = [...document.querySelectorAll('body *')].filter((e) => { const cs = getComputedStyle(e); const rad = parseFloat(cs.borderTopLeftRadius) || 0; if (rad <= 12 || e.matches('.switch,.btn.circular,.dot,.avatar,.badge,.m .av,.swatches button,.skeleton')) return false; const b = e.getBoundingClientRect(); return b.height > parseFloat(cs.lineHeight || 20) * 1.8 && e.textContent.trim().length > 0 && b.width > 0; }).length;
      return { hs: document.documentElement.scrollWidth > vw, bad: bad.slice(0, 3), tabRows, pw, multi, big };
    });
    ok(!res.hs && !res.bad.length, `horizontal overflow: ${tag} ${JSON.stringify(res.bad)}`);
    ok(res.tabRows <= 1, `tab strip wraps: ${tag}`);
    ok(res.multi === 0, `chip, badge or tab taller than one line: ${tag}`);
    ok(res.big === 0, `large radius around multi-line text: ${tag}`);
    if (r.startsWith('/f/scribe/') && ['memory', 'files', 'todo', 'laws', 'truths', 'config'].some((x) => r.includes('/' + x)) && w >= 981) widths[r] = res.pw;
  }
  const set = new Set(Object.values(widths)); ok(set.size <= 1, `pane width differs between tabs at ${w}x${h} ${theme}: ${JSON.stringify(widths)}`);
  ok(errors.length === 0, `script errors at ${w}x${h}: ${errors.slice(0, 2).join(' | ')}`);
  if (w <= 400) { // touch targets on the phone: main interactive elements at least 44 px high
    for (const r of ['/f/scribe/chat', '/f/scribe/todo', '/f/scribe/laws']) {
      await page.goto(BASE + 'index.html#' + r); await page.reload(); await page.waitForTimeout(250);
      const small = await page.evaluate(() => [...document.querySelectorAll('.tabbar button,.btn,.tab,.nav-item,.trow,.row.activatable,.fab,.composer button')].filter((e) => { const b = e.getBoundingClientRect(); return b.width && e.offsetParent !== null && (b.height < 43.5 || b.width < 43.5) && !e.classList.contains('chip'); }).map((e) => (e.className.toString().slice(0, 18) + ' ' + Math.round(e.getBoundingClientRect().width) + 'x' + Math.round(e.getBoundingClientRect().height))));
      ok(small.length === 0, `targets under 44 px at ${w}x${h} ${theme} ${r}: ${small.slice(0, 4).join(', ')}`);
    }
  }
  await ctx.close();
}
await browser.close();
console.log(`${checks} checks, ${fails.length} failures`); fails.slice(0, 40).forEach((f) => console.log(' - ' + f)); process.exit(fails.length ? 1 : 0);
