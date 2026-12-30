/* Core: state, i18n, theme, router, dialogs, menus, toasts. Vanilla, no dependencies. */
(function () {
  const SC = window.SC = { ACT: {}, screens: {}, LANG: { fr: window.SC_LANG_FR || {}, en: window.SC_LANG_EN || {} } };
  const store = {
    get: function (k, d) { try { const v = localStorage.getItem('sc2.' + k); return v === null ? d : v; } catch (e) { return d; } },
    set: function (k, v) { try { localStorage.setItem('sc2.' + k, v); } catch (e) { /* storage may be blocked */ } }
  };
  SC.store = store;
  SC.state = {
    lang: store.get('lang', 'fr'), theme: store.get('theme', 'auto'),
    folder: 'scribe', tab: 'chat', expanded: new Set(['perso', 'dev', 'travail', 'assistants']),
    panelW: parseInt(store.get('panelW2', '480'), 10), wide: false, insp: false,
    todoView: store.get('todoView', 'board'), dense: store.get('dense', '0') === '1',
    tree: null, itab: 'laws'
  };
  SC.esc = function (s) { return String(s == null ? '' : s).replace(/[&<>"']/g, function (c) { return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]; }); };
  const esc = SC.esc;
  SC.t = function (k, v) {
    const L = SC.LANG; let s = (L[SC.state.lang] && L[SC.state.lang][k]); if (s == null) s = L.fr && L.fr[k]; if (s == null) s = k;
    if (v) Object.keys(v).forEach(function (n) { s = s.split('{' + n + '}').join(v[n]); });
    return s;
  };
  window.t = SC.t;
  SC.$ = function (sel, root) { return (root || document).querySelector(sel); };
  SC.$$ = function (sel, root) { return Array.prototype.slice.call((root || document).querySelectorAll(sel)); };

  // theme
  const mq = window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null;
  SC.applyTheme = function () {
    const th = SC.state.theme; const dark = th === 'dark' || (th === 'auto' && mq && mq.matches);
    document.documentElement.setAttribute('data-theme', dark ? 'dark' : 'light');
    const m = document.querySelector('meta[name="theme-color"]'); if (m) m.content = dark ? '#1d2227' : '#eceff2';
  };
  if (mq && mq.addEventListener) mq.addEventListener('change', SC.applyTheme);
  SC.setTheme = function (v) { SC.state.theme = v; store.set('theme', v); SC.applyTheme(); };
  SC.setLang = function (v) { SC.state.lang = v; store.set('lang', v); document.documentElement.lang = v; SC.render(); };

  // routing
  SC.parse = function () {
    const raw = (location.hash || '#/f/scribe/chat').slice(1); const qi = raw.indexOf('?');
    const path = (qi < 0 ? raw : raw.slice(0, qi)).split('/').filter(Boolean);
    const q = {}; if (qi >= 0) raw.slice(qi + 1).split('&').forEach(function (p) { const a = p.split('='); q[a[0]] = decodeURIComponent(a[1] || ''); });
    return { path: path, q: q };
  };
  SC.go = function (hash) { if (location.hash === hash) SC.render(); else location.hash = hash; };
  window.addEventListener('hashchange', function () { SC.render(); });

  // helper: set which screen
  SC.render = function () {
    SC.applyTheme();
    const r = SC.parse(); SC.route = r; const p = r.path;
    const app = document.getElementById('app'); const content = document.getElementById('content');
    let name = p[0] || 'f';
    if (name === 'f') { SC.state.folder = FIX.folders[p[1]] ? p[1] : 'scribe'; SC.state.tab = p[2] || 'chat'; }
    app.dataset.view = 'content';
    if (name === 'f' && SC.state.tab === 'tree') { SC.state.tab = 'chat'; app.dataset.view = 'tree'; }
    if (r.q.view === 'tree') app.dataset.view = 'tree';
    SC.renderSidebar();
    const fn = SC.screens[name] || SC.screens.f;
    content.innerHTML = ''; content.scrollTop = 0;
    fn(content, r);
    document.title = SC.t('app.title');
    SC.after && SC.after();
  };

  // dialogs
  const stack = [];
  SC.dialog = function (o) {
    const layer = document.getElementById('layer'); const opener = document.activeElement;
    const sc = document.createElement('div'); sc.className = 'scrim';
    const id = 'dlg' + Math.random().toString(36).slice(2, 7);
    sc.innerHTML = '<div class="dialog' + (o.wide ? ' wide' : '') + '" role="dialog" aria-modal="true" aria-labelledby="' + id + '"><header><h2 id="' + id + '">' + esc(o.title) + '</h2><button class="btn flat icon" data-close aria-label="' + esc(t('a.close')) + '">' + ic('x') + '</button></header><div class="dbody">' + (o.body || '') + '</div>' + (o.footer ? '<footer>' + o.footer + '</footer>' : '') + '</div>';
    layer.appendChild(sc);
    const close = function (v) { sc.remove(); stack.pop(); if (opener && opener.focus) try { opener.focus(); } catch (e) { /* element may be gone */ } if (o.onclose) o.onclose(v); };
    sc.addEventListener('click', function (e) { if (e.target === sc || e.target.closest('[data-close]')) close(); });
    sc.addEventListener('keydown', function (e) {
      if (e.key === 'Escape') { e.stopPropagation(); close(); }
      if (e.key === 'Tab') { const f = SC.$$('button,input,select,textarea,[tabindex="0"],a[href]', sc).filter(function (x) { return !x.disabled && x.offsetParent !== null; }); if (!f.length) return; const a = f[0], z = f[f.length - 1]; if (e.shiftKey && document.activeElement === a) { z.focus(); e.preventDefault(); } else if (!e.shiftKey && document.activeElement === z) { a.focus(); e.preventDefault(); } }
    });
    stack.push(close);
    const first = SC.$('[autofocus], .dbody input, .dbody textarea, .dbody button, footer .btn.suggested, footer .btn', sc); if (first) first.focus();
    if (o.onopen) o.onopen(sc, close);
    return { el: sc, close: close };
  };
  SC.closeAll = function () { while (stack.length) stack[stack.length - 1](); SC.closeMenu(); };

  // popover menu
  let menuEl = null;
  SC.closeMenu = function () { if (menuEl) { menuEl.remove(); menuEl = null; } };
  SC.menu = function (anchor, items, opts) {
    SC.closeMenu(); opts = opts || {};
    const m = document.createElement('div'); m.className = 'popover'; m.setAttribute('role', 'menu');
    m.innerHTML = items.map(function (it, i) {
      if (it === '-') return '<hr>';
      return '<button class="mi' + (it.danger ? ' danger' : '') + '" role="menuitem" data-i="' + i + '">' + (it.icon ? ic(it.icon) : '') + '<span>' + esc(it.label) + '</span>' + (it.kbd ? '<kbd>' + esc(it.kbd) + '</kbd>' : '') + '</button>';
    }).join('');
    document.body.appendChild(m); menuEl = m;
    const r = anchor.getBoundingClientRect(); const mw = m.offsetWidth, mh = m.offsetHeight;
    let x = opts.right ? r.right - mw : r.left; let y = r.bottom + 4;
    if (opts.at) { x = opts.at.x; y = opts.at.y; }
    if (x + mw > innerWidth - 8) x = innerWidth - mw - 8; if (x < 8) x = 8; if (y + mh > innerHeight - 8) y = Math.max(8, (opts.at ? innerHeight - mh - 8 : r.top - mh - 4));
    m.style.left = x + 'px'; m.style.top = y + 'px';
    m.addEventListener('click', function (e) { const b = e.target.closest('.mi'); if (!b) return; const it = items[+b.dataset.i]; SC.closeMenu(); if (it.fn) it.fn(); });
    m.addEventListener('keydown', function (e) {
      const bs = SC.$$('.mi', m); const i = bs.indexOf(document.activeElement);
      if (e.key === 'ArrowDown') { bs[(i + 1) % bs.length].focus(); e.preventDefault(); }
      if (e.key === 'ArrowUp') { bs[(i - 1 + bs.length) % bs.length].focus(); e.preventDefault(); }
      if (e.key === 'Escape') { SC.closeMenu(); if (anchor && anchor.focus) anchor.focus(); }
    });
    const f = SC.$('.mi', m); if (f) f.focus();
    return m;
  };
  document.addEventListener('mousedown', function (e) { if (menuEl && !menuEl.contains(e.target)) SC.closeMenu(); });

  // toasts
  SC.toast = function (msg, o) {
    o = o || {}; const box = document.getElementById('toasts'); const el = document.createElement('div'); el.className = 'toast';
    el.innerHTML = '<span class="msg">' + esc(msg) + '</span>' + (o.undo ? '<button class="btn flat">' + esc(t('a.undo')) + '</button>' : '') + '<button class="btn flat icon" aria-label="' + esc(t('a.close')) + '">' + ic('x') + '</button>';
    box.appendChild(el); const kill = function () { el.remove(); };
    el.addEventListener('click', function (e) { const b = e.target.closest('button'); if (!b) return; if (!b.classList.contains('icon') && o.undo) o.undo(); kill(); });
    setTimeout(kill, o.ms || 6000);
  };

  // tooltips for clipped text: data-tip="full text" shows on hover and focus
  let tip = null, tipTimer = 0;
  function showTip(el) { const s = el.getAttribute('data-tip'); if (!s) return; hideTip(); tip = document.createElement('div'); tip.className = 'tooltip'; tip.setAttribute('role', 'tooltip'); tip.textContent = s; document.body.appendChild(tip); const r = el.getBoundingClientRect(); let x = r.left, y = r.bottom + 6; if (x + tip.offsetWidth > innerWidth - 8) x = innerWidth - tip.offsetWidth - 8; if (y + tip.offsetHeight > innerHeight - 8) y = r.top - tip.offsetHeight - 6; tip.style.left = Math.max(8, x) + 'px'; tip.style.top = y + 'px'; }
  function hideTip() { clearTimeout(tipTimer); if (tip) { tip.remove(); tip = null; } }
  document.addEventListener('mouseover', function (e) { const el = e.target.closest('[data-tip]'); if (el) { clearTimeout(tipTimer); tipTimer = setTimeout(function () { showTip(el); }, 450); } });
  document.addEventListener('mouseout', function (e) { if (e.target.closest('[data-tip]')) hideTip(); });
  document.addEventListener('focusin', function (e) { const el = e.target.closest && e.target.closest('[data-tip]'); if (el) showTip(el); });
  document.addEventListener('focusout', hideTip);

  // delegated actions
  document.addEventListener('click', function (e) {
    const el = e.target.closest('[data-act]'); if (!el) return;
    const fn = SC.ACT[el.dataset.act]; if (fn) { fn(el, e); }
  });
  document.addEventListener('keydown', function (e) {
    const mod = e.ctrlKey || e.metaKey;
    if (mod && e.key.toLowerCase() === 'k') { e.preventDefault(); SC.ACT.search(); }
    else if (mod && e.key.toLowerCase() === 'n') { e.preventDefault(); SC.ACT.newfolder(); }
    else if (e.key === 'F10') { e.preventDefault(); const b = SC.$('#main-menu-btn'); if (b) b.click(); }
    else if (e.key === 'Escape') { if (!stack.length && !menuEl) { SC.state.insp = false; const f = SC.$('.folder'); if (f) f.classList.remove('insp-open'); } }
  });

  // small helpers for templates
  SC.fld = function (id) { return FIX.folders[id]; };
  SC.path = function (id) { const a = []; let f = FIX.folders[id]; while (f) { a.unshift(f); f = f.parent ? FIX.folders[f.parent] : null; } return a; };
  SC.eff = function (id, kind) { // effective list: own lines first, then inherited from ancestors and general scope
    const src = kind === 'law' ? FIX.laws : FIX.truths; const out = []; const p = SC.path(id);
    p.slice().reverse().forEach(function (f) { (src[f.id] || []).forEach(function (x) { out.push({ text: x, from: f.id, own: f.id === id }); }); });
    const g = FIX.folders.assistants; if (!p.some(function (f) { return f.id === 'assistants'; })) { (src.assistants || []).forEach(function (x) { out.push({ text: x, from: 'assistants', own: false, general: true }); }); }
    return out;
  };
  SC.norm = function (s) { return String(s || '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase(); };
  // semantic folder icon: one per kind (area, folder, code folder, assistants), unless the owner picked one
  SC.icon = function (f) { if (f.userIcon) return f.userIcon; if (f.general) return 'sparkle'; if (f.dev) return 'code'; return f.parent ? 'folder' : 'brief'; };
  // status shapes: never colour alone
  SC.stIcon = function (s, label) { const n = s === 'ok' ? 'checkc' : s === 'warn' ? 'warn' : 'xcircle'; const c = s === 'ok' ? 'var(--ok)' : s === 'warn' ? 'var(--warn)' : 'var(--danger)'; return '<span role="img" aria-label="' + esc(label) + '" style="display:inline-flex;color:' + c + '">' + ic(n) + '</span>'; };
  SC.words = function (s) { return s.trim() ? s.trim().split(/\s+/).length : 0; };
  SC.statusDot = function (s) { return s === 'ok' ? 'ok' : s === 'warn' ? 'warn' : s === 'danger' ? 'danger' : ''; };
  SC.empty = function (icon, title, text, btn) { return '<div class="status-page">' + ic(icon, 'xl') + '<h2 class="title-3">' + esc(title) + '</h2>' + (text ? '<p>' + esc(text) + '</p>' : '') + (btn || '') + '</div>'; };
  SC.skel = function (n) { let s = '<div class="ipad" aria-busy="true" aria-label="' + esc(t('s.loading')) + '">'; for (let i = 0; i < n; i++) s += '<div style="display:flex;gap:12px;align-items:center"><div class="skeleton" style="width:32px;height:32px"></div><div style="flex:1;display:grid;gap:6px"><div class="skeleton" style="width:' + (60 + (i * 13) % 35) + '%"></div><div class="skeleton" style="width:' + (30 + (i * 17) % 30) + '%;height:10px"></div></div></div>'; return s + '</div>'; };
})();
