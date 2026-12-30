// Acceptance checks for the prototype and for the future implementation.
// Usage: PLAYWRIGHT=/path/to/playwright BROWSER=/path/to/chrome BASE=http://127.0.0.1:8000/ node acceptance.mjs
import { createRequire } from 'node:module';
const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT || 'playwright');
const BASE = process.env.BASE || 'http://127.0.0.1:8000/';
const routes = ['/tree', '/veilleur', '/settings/import', '/home', '/f/scribe/chat', '/f/house/chat', '/f/scribe/memory', '/f/journal/memory', '/f/scribe/files', '/f/scribe/files?v=code', '/f/house/files', '/f/scribe/todo', '/f/projets/todo', '/f/proje/todo', '/f/scribe/laws', '/f/scribe/truths', '/f/scribe/config', '/f/house/config', '/connections', '/files', '/settings', '/settings/harnesses', '/onboarding/1', '/onboarding/2', '/states', '/system'];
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
      document.querySelectorAll('body *').forEach((e) => { const b = e.getBoundingClientRect(); if (!b.width || b.right <= vw + 1) return; if (e.closest('.kanban,.xscroll,.tv-pal,.tv,.tbl-wrap,.suggest,.tabs,.code,.proto,.toasts,.scrim,.popover,.detail,.codemap')) return; if (getComputedStyle(e).position === 'fixed') return; bad.push(e.className.toString().slice(0, 24)); });
      const tabs = document.querySelector('.tabs'); const tabRows = tabs ? new Set([...tabs.children].map((c) => Math.round(c.getBoundingClientRect().top))).size : 1;
      const insp = document.querySelector('.inspector'); const pw = insp ? Math.round(insp.getBoundingClientRect().width) : 0;
      const multi = [...document.querySelectorAll('.chip,.badge,.status')].filter((e) => { const b = e.getBoundingClientRect(); return b.width && b.height > 48; }).length;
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

// ---- targeted assertions for the fixes of the review pass
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
const here = dirname(fileURLToPath(import.meta.url));
ok(spawnSync('python3', [join(here, 'contrast.py')]).status === 0, 'palette contrast script reports failures');
ok(readFileSync(join(here, '..', 'css', 'base.css'), 'utf8').includes('@media (forced-colors: active)'), 'forced-colors rules missing');
{
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } }); const page = await ctx.newPage(); const go = async (h) => { await page.goto(BASE + 'index.html#' + h); await page.reload(); await page.waitForTimeout(250); };
  await go('/f/scribe/laws');
  const fx = await page.evaluate(() => ({ n: Object.keys(FIX.folders).length, d: Math.max(...Object.values(FIX.folders).map((f) => f.depth)), body: getComputedStyle(document.body).fontSize, chev: Math.round(document.querySelector('.trow .tw').getBoundingClientRect().width), mic: !!document.querySelector('[data-act=dictate] .ic-mic'), tabs: [...document.querySelectorAll('.itabs .tab .tl')].map((e) => e.getBoundingClientRect().width > 0) }));
  ok(fx.n === 55, 'fixtures hold 55 folders: ' + fx.n); ok(fx.d >= 4, 'fixtures nest at least 4 levels: ' + fx.d); ok(fx.chev >= 24, 'tree chevron under 24 px'); ok(fx.mic, 'dictation icon is not a microphone');
  ok(fx.tabs.length === 6 && fx.tabs.every(Boolean), 'all six tab labels must be visible at 1440 px');
  for (const r of ['/settings', '/f/scribe/config', '/f/scribe/todo', '/system']) { await go(r); const bad = await page.evaluate(() => ({ radioPressed: document.querySelectorAll('[role=radio][aria-pressed]').length, selects: [...document.querySelectorAll('select')].filter((e) => !(e.getAttribute('aria-label') || e.labels?.length || e.getAttribute('aria-labelledby'))).length })); ok(bad.radioPressed === 0, 'aria-pressed on a radio at ' + r); ok(bad.selects === 0, 'select without a name at ' + r); }
  await go('/f/scribe/chat'); const sc = await page.evaluate(() => ['.ibody', '.messages'].every((q) => document.querySelector(q).tabIndex === 0)); ok(sc, 'scrollable regions must be focusable');
  await go('/home'); ok((await page.getAttribute('.boxed .btn', 'href')) === '#/approvals', 'Home See must open the approvals screen');
  await go('/approvals'); ok(await page.evaluate(() => { const b = document.querySelector('[data-act=apdecide][data-v=yes]').getBoundingClientRect(); return b.top >= 0 && b.bottom <= innerHeight; }), 'Approve all must be visible without scrolling on the approvals screen');
  await go('/tree');
  ok((await page.locator('.tnode').count()) > 10 && (await page.locator('.pal').count()) >= 3 && (await page.locator('.tv-mini svg').count()) === 1, 'tree view needs nodes, an assistant palette and a mini-map');
  const nb = await page.locator('.tnode').count(); await page.click('[data-act=tntoggle][data-id=dev]'); ok((await page.locator('.tnode').count()) < nb, 'collapse must hide the descendants');
  await page.click('[data-act=tntoggle][data-id=dev]'); await page.fill('#tvq', 'api'); await page.waitForTimeout(500); ok((await page.locator('.tnode.hit').count()) >= 1, 'search must find and highlight a node');
  await page.fill('#tvq', 'Développement'); await page.waitForTimeout(500); await page.fill('#tvq', ''); await page.dragAndDrop('[data-as=opus]', '#tn-dev'); await page.waitForSelector('#asok'); ok((await page.locator('.dialog:has-text("Ce qui va changer")').count()) === 1, 'assignment needs the what-will-change preview'); await page.click('#asok'); await page.waitForTimeout(300);
  ok((await page.locator('#tn-projc .eng.faded').count()) === 1 && (await page.locator('#tn-dev .eng.solid').count()) === 1, 'children inherit (faded badge) and the branch shows a solid one');
  await page.fill('#tvq', 'Projet B'); await page.waitForTimeout(500); await page.fill('#tvq', ''); await page.click('[data-act=tnmenu][data-id=projb]'); await page.click('text=Assigner un assistant'); await page.selectOption('#asa', 'pi-ocgo'); await page.click('#asok'); await page.waitForTimeout(300); ok((await page.locator('#tn-projb .eng.solid').count()) === 1 && (await page.locator('#tn-projc .eng.faded').count()) === 1, 'override of one project must not change its siblings');
  await page.click('[data-act=tview][data-v=outline]'); ok((await page.locator('.tv-outline [role=tree] [role=treeitem]').count()) > 10, 'outline alternative must list the same folders'); await page.evaluate(() => SC.ACT.tvreset()); 
  await go('/f/projc/config'); ok((await page.locator('.group:has-text("Moteur") .chip:has-text("Hérité de")').count()) >= 1, 'config must mark inherited settings with the source folder');
  await go('/veilleur'); ok((await page.locator('.hbeat').count()) === 1, 'heartbeat strip missing'); await page.click('.switch[data-act=vlpause]'); ok((await page.locator('.banner:has-text("Tout est en pause")').count()) === 1, 'pause all must show a banner'); await page.click('.switch[data-act=vlpause]');
  const gl = await page.locator('#vbody .boxed > li').count(); await page.fill('#goalin', 'Un objectif de test.'); await page.click('[data-act=goaladd]'); ok((await page.locator('#vbody .boxed > li').count()) === gl + 1, 'a goal must be added to the list');
  await go('/settings/import'); ok((await page.locator('input[data-k]').count()) === 6 && !/sk-|key_|[A-Za-z0-9]{32}/.test(await page.locator('.page').textContent()), 'import lists six accounts by name only'); await page.click('#impgo'); await page.waitForTimeout(200); await page.evaluate(() => SC.go('#/settings/harnesses')); await page.waitForTimeout(200); ok((await page.locator('.boxed:has-text("Mistral")').count()) >= 1, 'imported accounts must appear in Harnesses and accounts');
  await go('/f/scribe/chat');
  ok((await page.locator('.chip.rules').count()) === 1 && /\d+/.test(await page.locator('.chip.rules .num').textContent()), 'rules chip with the count must sit in the chat header');
  await page.hover('.m >> nth=1'); await page.click('.msg-act >> nth=1'); ok((await page.locator('.popover:has-text("Ajouter comme loi")').count()) === 1, 'message menu must offer Add as a law');
  await page.keyboard.press('Escape'); ok((await page.locator('[data-act=composerrule]').count()) === 1, 'composer must offer Add as a law');
  for (const r of ['/home', '/f/scribe/chat', '/settings', '/onboarding/1', '/connections']) { await go(r); ok((await page.locator('.hb .linked, .topbar').count()) === 0 && !(await page.locator('text=/^Accueil\\s*Mémoire$/').count()), 'no Home or Memory toggle may exist at ' + r); }
  await go('/f/health/app:sj'); ok((await page.locator('iframe[sandbox=""]').count()) === 1, 'custom app must run in a sandboxed frame with no permissions');
  ok((await page.locator('[data-act=addtab]').count()) >= 1, 'tab strip must end with an add button');
  await go('/f/scribe/chat');
  ok((await page.locator('#messages .widget:has-text("Contenu externe")').count()) >= 1 && (await page.locator('#messages [role=alert]:has-text("Domaine refusé")').count()) === 1, 'browser result card with the external-content marker and a refused-domain message must appear in the chat');
  await go('/f/scribe/config'); ok((await page.locator('.group:has-text("Navigateur") .switch[aria-checked=true]').count()) === 1, 'browser grant row must exist in the folder config');
  await go('/f/house/config'); await page.click('[data-act=browsergrant]'); await page.waitForSelector('#bgok'); ok((await page.locator('.dialog:has-text("Contenu externe"), .dialog:has-text("Le texte de cette page")').count()) === 1, 'grant flow must warn that page content is external'); await page.keyboard.press('Escape');
  await go('/connections'); await page.click('#g-browser'); await page.click('[data-act=delprofile]'); ok((await page.locator('.detail .status-page:has-text("Aucun profil enregistré")').count()) === 1, 'browser empty state (no saved profile) missing');
  await go('/f/scribe/laws'); await page.click('[data-act=addtab]'); await page.waitForSelector('.dialog [data-tpl]'); ok((await page.locator('.dialog [data-tpl]').count()) === 6, 'add tab flow must offer five templates and Ask the bot'); await page.keyboard.press('Escape');
  await go('/f/scribe/chat'); await page.evaluate(() => SC.moveDialog('scribe', 'house', 'in')); await page.waitForSelector('.dialog .mini-tree');
  ok((await page.locator('.dialog .mini-tree .hl').count()) === 2, 'move preview must show the moved folder in both Before and After'); await page.keyboard.press('Escape');
  await page.evaluate(() => { SC.triage = 'projd'; SC.go('#/f/projd/chat'); }); await page.waitForTimeout(250); ok((await page.locator('#messages .msg-wrap').last().textContent()).includes('Tri'), 'sort proposal must be the last message');
  await page.keyboard.press('Control+k'); await page.fill('#cpq', 'reunions'); await page.waitForTimeout(100); ok((await page.locator('.cp-item').count()) > 0, 'search must ignore accents'); await page.keyboard.press('Escape');
  await go('/onboarding/2'); ok(!(await page.locator('#sidebar').isVisible()), 'onboarding must not show the sidebar');
  for (const n of [1, 2, 3, 4]) { await go('/onboarding/' + n); ok((await page.locator('text=Passer').count()) > 0, 'Skip missing on onboarding step ' + n); }
  await go('/connections'); ok((await page.locator('.gnode .dot').count()) === 0, 'status must not be a bare dot in the map');
  await page.click('.gcol .add-node >> nth=1'); await page.click('[data-p=cc]'); ok((await page.locator('[data-copy]').count()) === 1, 'Copy button missing'); ok((await page.locator('.dialog .switch[aria-checked=true]').count()) === 0, 'no source may be ticked by default for a new client');
  await ctx.close();
  const pctx = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true }); const ph = await pctx.newPage(); await ph.goto(BASE + 'index.html#/f/scribe/chat'); await ph.reload(); await ph.waitForTimeout(300);
  ok(await ph.evaluate(() => getComputedStyle(document.body).fontSize === '16px'), 'body text must be 16 px on a phone');
  await ph.goto(BASE + 'index.html#/tree'); await ph.reload(); await ph.waitForTimeout(300); ok(await ph.locator('.tv-outline:not(.hide)').count() === 1, 'phone tree view must default to the outline');
  await ph.goto(BASE + 'index.html#/f/scribe/chat'); await ph.reload(); await ph.waitForTimeout(300);
  ok((await ph.locator('.tabbar button').count()) === 6 && (await ph.locator('.tabbar button:has-text("Fichiers")').count()) === 1, 'bottom bar must show Files without hiding it in More');
  await ph.fill('#msg', 'Bonjour'); const sb = await ph.locator('[data-act=send]').boundingBox(); await ph.mouse.move(sb.x + 10, sb.y + 10); await ph.mouse.down(); await ph.mouse.up(); await ph.waitForTimeout(200);
  ok((await ph.locator('#messages').textContent()).includes('Bonjour'), 'Send must work while the text area has the focus');
  await pctx.close();
}
await browser.close();
console.log(`${checks} checks, ${fails.length} failures`); fails.slice(0, 40).forEach((f) => console.log(' - ' + f)); process.exit(fails.length ? 1 : 0);
