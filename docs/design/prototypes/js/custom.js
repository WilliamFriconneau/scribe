/* Custom tabs (small sandboxed apps living in a folder) and rules from the chat. */
(function () {
  const SC = window.SC; const esc = SC.esc; const row = SC.row;
  SC.tabName = function (id, tab) { if (tab.indexOf('app:') === 0) { const c = (FIX.custom[id] || []).filter(function (x) { return 'app:' + x.id === tab; })[0]; return c ? c.name : ''; } return t('tab.' + tab); };
  const TPL = [['table', 'table', 'app.t.table'], ['form', 'edit', 'app.t.form'], ['dashboard', 'chart', 'app.t.dashboard'], ['checklist', 'todo', 'app.t.checklist'], ['empty', 'plus', 'app.t.empty'], ['bot', 'sparkle', 'app.t.bot']];

  // ----- the app itself: a sandboxed frame fed with the folder's own data, no network
  function colors() { const cs = getComputedStyle(document.documentElement); const g = function (n) { return cs.getPropertyValue(n).trim(); }; return { view: g('--view'), ground: g('--ground'), ink: g('--ink'), ink2: g('--ink-2'), line: g('--line'), accent: g('--accent'), on: g('--on-accent'), font: g('--font') }; }
  function appHTML(c, tpl) {
    const k = colors();
    const css = 'body{margin:0;padding:16px;background:' + k.view + ';color:' + k.ink + ';font:14px/1.5 ' + k.font + '}h1{font-size:16px;margin:0 0 12px}.c{border:1px solid ' + k.line + ';border-radius:12px;padding:12px;margin-bottom:12px}.m{color:' + k.ink2 + ';font-size:13px}.b{display:flex;gap:6px;align-items:end;height:90px}.b i{flex:1;background:' + k.accent + ';border-radius:3px 3px 0 0}.b span{display:block;text-align:center;font-size:12px;color:' + k.ink2 + '}table{border-collapse:collapse;width:100%}td,th{border-bottom:1px solid ' + k.line + ';padding:6px;text-align:left}input,select{font:inherit;padding:8px;border:1px solid ' + k.ink2 + ';border-radius:6px;background:' + k.view + ';color:' + k.ink + ';width:100%;box-sizing:border-box}button{font:inherit;padding:10px 14px;border:0;border-radius:6px;background:' + k.accent + ';color:' + k.on + ';margin-top:8px}label{display:block;margin:8px 0 4px;font-weight:600}';
    const sleep = [6.5, 7.2, 5.8, 7.5, 8, 6.9, 7.4]; const day = ['L', 'M', 'M', 'J', 'V', 'S', 'D'];
    let body;
    if (tpl === 'dashboard') body = '<h1>' + esc(t('app.ex.title')) + '</h1><div class="c"><div class="m">' + esc(t('app.ex.sleep')) + '</div><div class="b" role="img" aria-label="' + esc(t('app.ex.sleep')) + '">' + sleep.map(function (v) { return '<div style="flex:1"><i style="display:block;height:' + v * 10 + 'px;background:' + k.accent + ';border-radius:3px 3px 0 0"></i><span>' + day[sleep.indexOf(v)] + ' ' + v + '</span></div>'; }).join('') + '</div></div><div class="c"><div class="m">' + esc(t('app.ex.fatigue')) + '</div><p style="font-size:28px;margin:4px 0">3 / 10</p><div class="m">' + esc(t('app.ex.fatigue.s')) + '</div></div><div class="c"><div class="m">' + esc(t('app.ex.last')) + '</div><table><tr><th>' + esc(t('app.ex.d')) + '</th><th>' + esc(t('app.ex.n')) + '</th></tr><tr><td>29 déc.</td><td>' + esc(t('app.ex.n1')) + '</td></tr><tr><td>28 déc.</td><td>' + esc(t('app.ex.n2')) + '</td></tr></table></div>';
    else if (tpl === 'table') body = '<h1>' + esc(c.name) + '</h1><table><tr><th>' + esc(t('app.ex.d')) + '</th><th>' + esc(t('app.ex.n')) + '</th></tr><tr><td>29 déc.</td><td>…</td></tr><tr><td>28 déc.</td><td>…</td></tr></table>';
    else if (tpl === 'form') body = '<h1>' + esc(c.name) + '</h1><label for="a">' + esc(t('app.ex.d')) + '</label><input id="a"><label for="b">' + esc(t('app.ex.n')) + '</label><input id="b"><button>' + esc(t('a.save')) + '</button>';
    else if (tpl === 'checklist') body = '<h1>' + esc(c.name) + '</h1>' + ['one', 'two', 'three'].map(function (x, i) { return '<label style="font-weight:400"><input type="checkbox" style="width:auto"' + (i === 0 ? ' checked' : '') + '> ' + esc(t('app.ex.item' + (i + 1))) + '</label>'; }).join('');
    else body = '<h1>' + esc(c.name) + '</h1><p class="m">' + esc(t('app.empty.s')) + '</p>';
    return '<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'; script-src \'none\'; img-src data:; form-action \'none\'"><style>' + css + '</style>' + body;
  }
  SC.panels.app = function (body, f, q, tab) {
    const list = FIX.custom[f.id] || []; const c = list.filter(function (x) { return 'app:' + x.id === tab; })[0];
    if (!c) { body.innerHTML = SC.empty('plus', t('app.none.t'), t('app.none.s'), '<button class="btn suggested" data-act="addtab">' + esc(t('app.add')) + '</button>'); return; }
    const head = '<div class="toolbar"><span class="chip outline" data-tip="' + esc(t('app.sec')) + '">' + ic('lock') + '<span>' + esc(t('app.sandbox')) + '</span></span><span class="sp"></span><button class="btn flat" data-act="appbot" data-id="' + c.id + '">' + ic('sparkle') + '<span>' + esc(t('app.edit.bot')) + '</span></button><button class="btn flat icon" data-act="appmenu" data-id="' + c.id + '" aria-haspopup="menu" aria-label="' + esc(t('a.more')) + '">' + ic('more') + '</button></div>';
    if (c.tpl === 'bot' || c.tpl === 'empty') { body.innerHTML = head + SC.empty(c.tpl === 'bot' ? 'sparkle' : 'plus', t(c.tpl === 'bot' ? 'app.building' : 'app.empty.t'), t(c.tpl === 'bot' ? 'app.building.s' : 'app.empty.s'), '<button class="btn suggested" data-act="appbot" data-id="' + c.id + '">' + esc(t('app.ask.bot')) + '</button>'); return; }
    body.innerHTML = '<div style="display:flex;flex-direction:column;height:100%">' + head + '<iframe title="' + esc(c.name) + '" sandbox="" referrerpolicy="no-referrer" style="flex:1;border:0;width:100%;min-height:360px" srcdoc="' + esc(appHTML(c, c.tpl)) + '"></iframe><p class="caption" style="padding:6px 12px">' + esc(t('app.sec')) + '</p></div>';
    body.style.overflow = 'hidden';
  };
  SC.ACT.appmenu = function (el) {
    const f = SC.state.folder; const list = FIX.custom[f]; const i = list.findIndex(function (x) { return x.id === el.dataset.id; }); const c = list[i];
    SC.menu(el, [{ label: t('m.rename'), icon: 'edit', fn: function () { SC.dialog({ title: t('m.rename'), body: '<div class="field"><label for="rn2">' + esc(t('f.name')) + '</label><input class="entry" id="rn2" value="' + esc(c.name) + '" maxlength="40"></div>', footer: '<button class="btn" data-close>' + esc(t('a.cancel')) + '</button><button class="btn suggested" id="rn2ok">' + esc(t('a.save')) + '</button>', onopen: function (d, close) { SC.$('#rn2ok', d).onclick = function () { c.name = SC.$('#rn2', d).value.trim() || c.name; close(); SC.render(); }; } }); } },
      { label: t('m.icon'), icon: 'palette', fn: function () { c.icon = FOLDER_ICONS[(FOLDER_ICONS.indexOf(c.icon) + 1) % FOLDER_ICONS.length]; SC.render(); } },
      { label: t('app.left'), icon: 'chevL', fn: function () { if (i > 0) { list.splice(i - 1, 0, list.splice(i, 1)[0]); SC.render(); } } },
      { label: t('app.right'), icon: 'chevR', fn: function () { if (i < list.length - 1) { list.splice(i + 1, 0, list.splice(i, 1)[0]); SC.render(); } } }, '-',
      { label: t('app.delete'), icon: 'trash', danger: true, fn: function () { SC.dialog({ title: t('app.delete.t', { n: c.name }), body: '<p>' + esc(t('app.delete.s')) + '</p>', footer: '<button class="btn" data-close>' + esc(t('a.cancel')) + '</button><button class="btn destructive" id="apdel">' + esc(t('a.delete')) + '</button>', onopen: function (d, close) { SC.$('#apdel', d).onclick = function () { list.splice(i, 1); close(); SC.go('#/f/' + f + '/laws'); SC.toast(t('toast.deleted'), { undo: function () { list.splice(i, 0, c); SC.go('#/f/' + f + '/app:' + c.id); } }); }; } }); } }], { right: true });
  };
  SC.ACT.appbot = function (el) { SC.go('#/f/' + SC.state.folder + '/chat'); SC.toast(t('app.bot.toast')); };

  // ----- add a tab: name it, pick a template or ask the bot
  SC.ACT.addtab = function () {
    const f = SC.state.folder; let tpl = 'dashboard';
    const draw = function (d) { SC.$('.dbody', d).innerHTML = '<div class="banner inline info" role="note">' + ic('lock') + '<span class="msg">' + esc(t('app.sec')) + '</span></div><div class="field"><label for="atn">' + esc(t('f.name')) + '</label><input class="entry" id="atn" maxlength="40" value="' + esc(SC._atn || '') + '" placeholder="' + esc(t('app.name.ph')) + '"></div><div class="field"><div class="label" id="atl">' + esc(t('app.tpl')) + '</div><ul class="boxed" role="radiogroup" aria-labelledby="atl">' + TPL.map(function (x) { return row({ cls: 'activatable', attrs: 'role="radio" tabindex="0" data-tpl="' + x[0] + '" aria-checked="' + (tpl === x[0]) + '"', prefix: ic(x[1]), title: esc(t(x[2])), sub: esc(t(x[2] + '.s')), suffix: '<span class="rdo"></span>' }); }).join('') + '</ul></div>' + (tpl === 'bot' ? '<div class="field"><label for="atd">' + esc(t('app.desc')) + '</label><textarea class="entry" id="atd" rows="3" placeholder="' + esc(t('app.desc.ph')) + '"></textarea></div>' : ''); };
    SC.dialog({ title: t('app.add'), wide: true, body: '', footer: '<button class="btn" data-close>' + esc(t('a.cancel')) + '</button><button class="btn suggested" id="atok">' + esc(t('a.create')) + '</button>',
      onopen: function (d, close) {
        draw(d);
        const pick = function (e) { const r = e.target.closest('[data-tpl]'); if (!r) return; SC._atn = SC.$('#atn', d).value; tpl = r.dataset.tpl; draw(d); const n = SC.$('[data-tpl="' + tpl + '"]', d); if (n) n.focus(); };
        d.addEventListener('click', pick); d.addEventListener('keydown', function (e) { if (e.key === 'Enter' || e.key === ' ') { if (e.target.dataset && e.target.dataset.tpl) { e.preventDefault(); pick(e); } } });
        SC.$('#atok', d).onclick = function () { const n = SC.$('#atn', d).value.trim(); if (!n) { SC.$('#atn', d).setAttribute('aria-invalid', 'true'); SC.$('#atn', d).focus(); return; } const id = 'a' + Date.now().toString(36); (FIX.custom[f] = FIX.custom[f] || []).push({ id: id, name: n, icon: (TPL.filter(function (x) { return x[0] === tpl; })[0] || TPL[0])[1], tpl: tpl }); SC._atn = ''; close(); SC.go('#/f/' + f + '/app:' + id); SC.toast(t('app.created', { n: n })); };
      } });
  };

  // ----- rules from the chat
  SC.lawDialog = function (text, kind) {
    const K = kind || 'law'; const txt = text.trim().split(/\s+/).slice(0, 20).join(' ');
    SC.dialog({ title: t(K === 'law' ? 'rules.new' : 'rules.newtruth'), body: '<div class="field"><label for="rl1">' + esc(t(K === 'law' ? 'law.add' : 'truth.add')) + '</label><textarea class="entry" id="rl1" rows="3">' + esc(txt) + '</textarea><div class="hint" style="display:flex;justify-content:space-between;gap:12px"><span id="rlm"></span><span class="words" id="rlw"></span></div></div><p class="caption">' + esc(t('rules.where', { n: FIX.folders[SC.state.folder].name })) + '</p>', footer: '<button class="btn" data-close>' + esc(t('a.cancel')) + '</button><button class="btn suggested" id="rlok">' + esc(t('a.add')) + '</button>',
      onopen: function (d, close) {
        const a = SC.$('#rl1', d), w = SC.$('#rlw', d), m = SC.$('#rlm', d), ok = SC.$('#rlok', d);
        const chk = function () { const n = SC.words(a.value); w.textContent = n + ' / 20'; w.classList.toggle('over', n > 20); const dated = /(\d{1,2}\s?(janv|févr|mars|avr|mai|juin|juil|août|sept|oct|nov|déc)|demain|lundi|avant le|une fois|d’ici|jusqu’au)/i.test(a.value); m.textContent = n > 20 ? t('add.long') : (dated && K === 'law' ? t('add.dated') : ''); m.style.color = n > 20 ? 'var(--danger)' : 'var(--warn)'; ok.disabled = !n || n > 20; }; a.oninput = chk; chk();
        ok.onclick = function () { const store = K === 'law' ? FIX.laws : FIX.truths; (store[SC.state.folder] = store[SC.state.folder] || []).push(a.value.trim()); close(); SC.render(); SC.toast(t(K === 'law' ? 'toast.lawadded' : 'toast.truthadded'), { undo: function () { store[SC.state.folder].pop(); SC.render(); } }); };
      } });
  };
  SC.ACT.msgmenu = function (el) {
    const m = el.closest('.m'); const txt = (m.querySelector('.txt') || {}).textContent || '';
    SC.menu(el, [{ label: t('rules.asrule'), icon: 'law', fn: function () { SC.lawDialog(txt, 'law'); } }, { label: t('rules.astruth'), icon: 'truth', fn: function () { SC.lawDialog(txt, 'truth'); } }, { label: t('rules.astask'), icon: 'todo', fn: function () { SC.toast(t('toast.promoted.todo')); } }, '-', { label: t('a.copy'), icon: 'clip', fn: function () { try { navigator.clipboard.writeText(txt); } catch (e) { /* blocked */ } SC.toast(t('a.copied')); } }], { right: true });
  };
  SC.ACT.composerrule = function () { const ta = SC.$('#msg'); SC.lawDialog(ta ? ta.value : '', 'law'); };
  // long press on a message opens the same menu on a phone
  document.addEventListener('touchstart', function (e) { const m = e.target.closest && e.target.closest('.m .txt'); if (!m) return; const b = m.closest('.m').querySelector('.msg-act'); SC._lp = setTimeout(function () { if (b) b.click(); }, 520); }, { passive: true });
  ['touchend', 'touchmove'].forEach(function (ev) { document.addEventListener(ev, function () { clearTimeout(SC._lp); }, { passive: true }); });
})();
