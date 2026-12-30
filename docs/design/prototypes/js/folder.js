/* Folder screen: header bars, breadcrumb, chat with widgets, inspector frame, splitter. */
(function () {
  const SC = window.SC; const esc = SC.esc; SC.panels = {};
  const TABS = [['memory', 'notes'], ['files', 'folder'], ['todo', 'todo'], ['laws', 'law'], ['truths', 'truth'], ['config', 'sliders']];

  function crumbsFor(p) {
    const item = function (f, last) { return '<button class="c' + (last ? ' last' : (f === p[p.length - 2] ? ' pen' : '')) + '" ' + (last ? 'aria-current="page" ' : '') + 'data-act="gofolder" data-id="' + f.id + '">' + ic(FIX.folders[f.id] ? SC.icon(FIX.folders[f.id]) : f.icon) + '<span>' + esc(f.name) + '</span></button>'; };
    const sep = '<span class="sep" aria-hidden="true">' + ic('chevR') + '</span>';
    let show = p.map(function (f, i) { return item(f, i === p.length - 1); });
    if (p.length > 3) { // collapse pattern: first, ellipsis menu, last two
      const hidden = p.slice(1, p.length - 2);
      show = [item(p[0], false), '<button class="c ell" data-act="crumbmenu" data-ids="' + hidden.map(function (x) { return x.id; }).join(',') + '" aria-haspopup="menu" aria-label="' + esc(t('a.more')) + '"><span>…</span></button>', item(p[p.length - 2], false), item(p[p.length - 1], true)];
    }
    const all = p.slice(0, -1).map(function (x) { return x.id; }).join(',');
    return '<nav class="crumbs" aria-label="' + esc(t('a.breadcrumb')) + '"><button class="c up" data-act="crumbmenu" data-ids="' + all + '" aria-haspopup="menu" aria-label="' + esc(t('a.more')) + '"><span>…</span></button>' + show.join(sep).replace(/<\/button><span class="sep" aria-hidden="true">(<svg[^]*?<\/svg>)<\/span><button class="c last/, '</button><span class="sep keep" aria-hidden="true">$1</span><button class="c last') + '</nav>';
  }
  function crumbs(id) { return crumbsFor(SC.path(id)); }
  SC.crumbsFor = crumbsFor;
  SC.ACT.gofolder = function (el) { SC.go('#/f/' + el.dataset.id + '/' + (SC.state.tab === 'chat' ? 'chat' : SC.state.tab)); };
  SC.ACT.crumbmenu = function (el) { SC.menu(el, el.dataset.ids.split(',').filter(function (i) { return FIX.folders[i]; }).map(function (i) { return { label: FIX.folders[i].name, icon: FIX.folders[i].icon, fn: function () { SC.go('#/f/' + i + '/chat'); } }; })); };
  SC.crumbs = crumbs;

  // ----- chat widgets
  const W = {
    table: function () { return '<div class="widget"><header>' + ic('table') + '<span class="grow">' + esc(t('w.table')) + '</span></header><div class="tbl-wrap"><table class="tbl"><thead><tr><th scope="col">' + esc(t('w.milestone')) + '</th><th class="r" scope="col">' + esc(t('w.open')) + '</th><th class="r" scope="col">' + esc(t('w.blocked')) + '</th><th class="r" scope="col">' + esc(t('w.done')) + '</th></tr></thead><tbody><tr><td>v2.1</td><td class="r">9</td><td class="r">1</td><td class="r">7</td></tr><tr><td>v2.2</td><td class="r">6</td><td class="r">1</td><td class="r">0</td></tr><tr><td>' + esc(t('w.later')) + '</td><td class="r">2</td><td class="r">0</td><td class="r">0</td></tr></tbody></table></div></div>'; },
    chart: function () { const d = [['S49', 6], ['S50', 9], ['S51', 4], ['S52', 7]]; return '<div class="widget"><header>' + ic('chart') + '<span class="grow">' + esc(t('w.chart')) + '</span></header><div class="wb"><div class="barchart" role="img" aria-label="' + esc(t('w.chart.alt')) + '">' + d.map(function (x) { return '<div class="bar"><span>' + x[0] + '</span><span class="track"><span class="fill" style="display:block;width:' + (x[1] * 10) + '%"></span></span><span class="num">' + x[1] + '</span></div>'; }).join('') + '</div></div></div>'; },
    approval: function () { return '<div class="widget" data-approval><header>' + ic('shield') + '<span class="grow">' + esc(t('w.approval')) + '</span><span class="status"><span class="dot warn"></span>' + esc(t('w.waiting')) + '</span></header><div class="wb"><div class="diff"><div class="dl"><span class="op">' + esc(t('w.add')) + '</span><span class="dt">' + esc(t('w.lawtype')) + ' · ' + esc(FIX.legacy.scribe[0].title) + '</span></div><div class="dl"><span class="op">' + esc(t('w.add')) + '</span><span class="dt">' + esc(t('w.truthtype')) + ' · ' + esc(FIX.legacy.scribe[2].title) + '</span></div><div class="dl"><span class="op">' + esc(t('w.move')) + '</span><span class="dt">' + esc(t('w.note.to')) + '</span></div></div></div><footer style="justify-content:space-between"><button class="btn" data-act="approve" data-v="no">' + esc(t('a.refuse')) + '</button><span style="display:flex;gap:12px;flex-wrap:wrap"><button class="btn" data-act="approve" data-v="pick">' + esc(t('a.choose')) + '</button><button class="btn suggested" data-act="approve" data-v="yes">' + esc(t('a.approveall')) + '</button></span></footer></div>'; },
    browser: function () { return '<div class="widget"><header>' + ic('globe') + '<span class="grow">' + esc(t('br.card')) + '</span><span class="chip outline" data-tip="' + esc(t('br.external.s')) + '">' + ic('warn') + '<span>' + esc(t('br.external')) + '</span></span></header><div class="wb"><svg viewBox="0 0 320 170" role="img" aria-label="' + esc(t('br.shot.alt')) + '" style="width:100%;height:auto;border:1px solid var(--line);border-radius:6px;background:var(--well)"><rect width="320" height="22" fill="var(--press)"/><circle cx="12" cy="11" r="3" fill="var(--ink-2)"/><circle cx="24" cy="11" r="3" fill="var(--ink-2)"/><rect x="40" y="5" width="200" height="12" rx="3" fill="var(--view)"/><rect x="20" y="40" width="150" height="12" rx="2" fill="var(--ink-2)"/><rect x="20" y="62" width="280" height="6" rx="2" fill="var(--line)"/><rect x="20" y="76" width="260" height="6" rx="2" fill="var(--line)"/><rect x="20" y="90" width="270" height="6" rx="2" fill="var(--line)"/><rect x="20" y="116" width="90" height="26" rx="4" fill="var(--accent)"/></svg><div class="caption wrap" style="display:flex;gap:6px;flex-wrap:wrap"><span class="mono">github.com/scribe-org/scribe/releases</span><span class="num">· 14:03</span></div></div><footer><button class="btn flat" data-act="copyurl">' + ic('clip') + '<span>' + esc(t('br.copy')) + '</span></button><a class="btn" href="https://github.com" target="_blank" rel="noopener noreferrer">' + ic('globe') + '<span>' + esc(t('br.open')) + '</span></a></footer></div>'; },
    refused: function () { return '<div class="banner inline danger" role="alert" style="width:100%;max-width:560px">' + ic('xcircle') + '<span class="msg"><b>' + esc(t('br.refused')) + '</b> ' + esc(t('br.refused.s')) + '</span><button class="btn" data-act="gotab" data-tab="config">' + esc(t('br.allow')) + '</button></div>'; },
    ticket: function () { return '<div class="widget"><header>' + ic('todo') + '<span class="grow">' + esc(t('w.ticket.created')) + '</span><span class="src">' + ic('github') + 'scribe-org/scribe</span></header><div class="wb"><div class="rt" style="font-weight:600">#413 · ' + esc(t('w.ticket.title')) + '</div><div style="display:flex;gap:6px;flex-wrap:nowrap;overflow:hidden"><span class="chip"><span class="pbar"></span><span>P2</span></span><span class="chip"><span>v2.1</span></span><span class="chip outline"><span class="dot"></span><span>' + esc(t('st.todo')) + '</span></span></div></div><footer><button class="btn flat" data-act="gotab" data-tab="todo">' + esc(t('a.opentodo')) + '</button></footer></div>'; },
    choices: function () { return '<div class="widget"><header>' + ic('msg') + '<span class="grow">' + esc(t('w.choice.q')) + '</span></header><div class="wb"><div class="choices" role="radiogroup" aria-label="' + esc(t('w.choice.q')) + '">' + ['law', 'truth', 'todo', 'keep'].map(function (k, i) { return '<button class="choice" role="radio" aria-checked="' + (i === 0) + '" data-act="pick"><span class="radio"></span><span><b>' + esc(t('w.c.' + k)) + '</b><br><span class="caption">' + esc(t('w.c.' + k + '.s')) + '</span></span></button>'; }).join('') + '</div></div><footer><button class="btn suggested" data-act="choiceok">' + esc(t('a.confirm')) + '</button></footer></div>'; },
    form: function () { return '<div class="widget"><header>' + ic('edit') + '<span class="grow">' + esc(t('w.form')) + '</span></header><div class="wb"><div class="field"><label for="wf1">' + esc(t('w.f.title')) + '</label><input class="entry" id="wf1" value="' + esc(t('w.f.title.v')) + '"></div><div class="two"><div class="field"><label for="wf2">' + esc(t('w.f.pri')) + '</label><select class="entry" id="wf2"><option>P1</option><option selected>P2</option><option>P3</option></select></div><div class="field"><label for="wf3">' + esc(t('w.milestone')) + '</label><select class="entry" id="wf3"><option>v2.1</option><option>v2.2</option></select></div></div></div><footer><button class="btn suggested" data-act="formok">' + esc(t('a.create')) + '</button></footer></div>'; }
  };
  SC.W = W;
  SC.ACT.approve = function (el) { const w = el.closest('.widget'); const v = el.dataset.v; w.querySelector('footer').innerHTML = '<span class="status"><span class="dot ' + (v === 'no' ? 'danger' : 'ok') + '"></span>' + esc(v === 'no' ? t('w.refused') : t('w.approved')) + '</span><button class="btn flat" data-act="undoapprove">' + esc(t('a.undo')) + '</button>'; SC.toast(v === 'no' ? t('w.refused') : t('w.approved'), { undo: function () { } }); };
  SC.ACT.undoapprove = function (el) { SC.render(); };
  SC.ACT.pick = function (el) { SC.$$('.choice', el.parentNode).forEach(function (c) { c.setAttribute('aria-checked', c === el); }); };
  SC.ACT.choiceok = function (el) { el.closest('.widget').querySelector('footer').innerHTML = '<span class="status"><span class="dot ok"></span>' + esc(t('w.noted')) + '</span>'; };
  SC.ACT.formok = function (el) { const w = el.closest('.widget'); w.querySelector('footer').innerHTML = '<span class="status"><span class="dot ok"></span>' + esc(t('w.ticket.created')) + '</span>'; SC.toast(t('w.ticket.created')); };
  SC.ACT.copyurl = function () { try { navigator.clipboard.writeText('https://github.com/scribe-org/scribe/releases'); } catch (e) { /* blocked */ } SC.toast(t('a.copied')); };
  SC.ACT.gotab = function (el) { SC.go('#/f/' + SC.state.folder + '/' + el.dataset.tab); };

  const MSGACT = function () { return '<button class="btn flat icon msg-act" data-act="msgmenu" aria-haspopup="menu" aria-label="' + esc(t('msg.actions')) + '">' + ic('more') + '</button>'; };
  function msgMe(txt) { return '<div class="msg-wrap"><div class="m me"><div class="mb"><div class="txt">' + esc(txt) + '</div></div>' + MSGACT() + '</div></div>'; }
  function msgBot(f, html, trace) { return '<div class="msg-wrap"><div class="m"><span class="av">' + ic('sparkle') + '</span><div class="mb"><span class="who">' + esc(t('chat.bot', { n: f.name })) + '</span>' + (trace ? '<div class="trace">' + ic('eye') + '<span>' + esc(trace) + '</span></div>' : '') + html + '</div>' + MSGACT() + '</div></div>'; }
  SC.msgMe = msgMe; SC.msgBot = msgBot;

  function chatHTML(f, q) {
    let h = '';
    if (f.id === 'scribe') {
      h += msgMe(t('chat.q1'));
      h += msgBot(f, '<div class="txt"><p>' + esc(t('chat.a1')) + '</p></div>' + W.table() + W.chart(), t('chat.trace1'));
      h += msgMe(t('chat.q2'));
      h += msgBot(f, '<div class="txt"><p>' + esc(t('chat.a2')) + '</p></div>' + W.approval(), t('chat.trace2'));
      h += msgMe(t('br.q'));
      h += msgBot(f, '<div class="txt"><p>' + esc(t('br.a')) + '</p></div>' + W.browser() + W.refused(), t('br.trace'));
      h += msgBot(f, '<div class="txt"><p>' + esc(t('chat.a3')) + '</p></div>' + W.choices() + W.ticket() + W.form());
    }
    if (SC.triage === f.id || q.s === 'triage') {
      const o = FIX.folders[f.parent];
      h += msgBot(f, '<div class="txt"><p>' + esc(t('tri.1', { n: f.name, p: o ? o.name : '' })) + '</p><p>' + esc(t('tri.2')) + '</p></div><div class="widget"><header>' + ic('tree') + '<span class="grow">' + esc(t('tri.title')) + '</span></header><div class="wb"><div class="diff"><div class="dl"><span class="op">' + esc(t('tri.keep')) + '</span><span class="dt">' + esc(t('tri.keep.t')) + '</span></div><div class="dl"><span class="op">' + esc(t('tri.lose')) + '</span><span class="dt">' + esc(t('tri.lose.t')) + '</span></div><div class="dl"><span class="op">' + esc(t('tri.todo')) + '</span><span class="dt">' + esc(t('tri.todo.t')) + '</span></div></div></div><footer><button class="btn" data-act="approve" data-v="no">' + esc(t('a.later')) + '</button><button class="btn suggested" data-act="approve" data-v="yes">' + esc(t('a.approveall')) + '</button></footer></div>', t('tri.trace'));
    }


    return h;
  }
  function emptyChat(f) {
    const chips = ['chat.s1', 'chat.s2', 'chat.s3', 'chat.s4'];
    return '<div class="status-page" style="flex:1">' + ic(f.icon, 'xl') + '<h2 class="title-3">' + esc(t('chat.empty.t', { n: f.name })) + '</h2><p>' + esc(t('chat.empty.s')) + '</p></div>';
  }
  SC.ACT.send = function (el) {
    const ta = SC.$('#msg'); const v = ta.value.trim(); if (!v) return; ta.value = ''; ta.style.height = '';
    const list = SC.$('#messages'); const f = FIX.folders[SC.state.folder]; const empty = SC.$('.status-page', list); if (empty) empty.remove();
    list.insertAdjacentHTML('beforeend', msgMe(v));
    const ty = document.createElement('div'); ty.className = 'msg-wrap'; ty.innerHTML = '<div class="m"><span class="av">' + ic('sparkle') + '</span><div class="mb"><div class="typing" role="status" aria-label="' + esc(t('chat.typing')) + '"><i></i><i></i><i></i></div></div></div>'; list.appendChild(ty); list.scrollTop = list.scrollHeight;
    setTimeout(function () {
      ty.remove(); const low = v.toLowerCase(); let html = '<div class="txt"><p>' + esc(t('chat.r.default', { n: f.name })) + '</p></div>' + W.choices();
      if (/t[aâ]che|ticket|todo/.test(low)) html = '<div class="txt"><p>' + esc(t('chat.r.task')) + '</p></div>' + W.ticket();
      else if (/r[ée]sum|tableau|combien/.test(low)) html = '<div class="txt"><p>' + esc(t('chat.r.sum')) + '</p></div>' + W.table() + W.chart();
      else if (/page|site|web/.test(low)) html = '<div class="txt"><p>' + esc(t('br.a')) + '</p></div>' + (FIX.browser[f.id] && FIX.browser[f.id].on ? W.browser() : W.refused());
      else if (/loi|r[eè]gle/.test(low)) html = '<div class="txt"><p>' + esc(t('chat.r.law')) + '</p></div>' + W.approval();
      list.insertAdjacentHTML('beforeend', msgBot(f, html, t('chat.trace.s'))); list.scrollTop = list.scrollHeight;
    }, 1100);
  };
  SC.ACT.suggest = function (el) { SC.$('#msg').value = el.textContent.trim(); SC.ACT.send(); };
  SC.ACT.dictate = function (el) { const on = el.getAttribute('aria-pressed') !== 'true'; el.setAttribute('aria-pressed', on); if (on) { SC.toast(t('chat.listening')); setTimeout(function () { const ta = SC.$('#msg'); if (ta && el.getAttribute('aria-pressed') === 'true') { ta.value = t('chat.dictated'); el.setAttribute('aria-pressed', 'false'); } }, 1600); } };
  SC.ACT.attach = function () { SC.menu(SC.$('[data-act="attach"]'), [{ label: t('att.photo'), icon: 'image' }, { label: t('att.file'), icon: 'file' }, { label: t('att.note'), icon: 'notes' }]); };

  function engineLabel(f) { const e = SC.engineOf(f.id); return e.as.label.replace('Claude ', '') + (e.as.models.length > 1 ? ' · ' + e.m : ''); }
  SC.screens.f = function (content, r) {
    const id = SC.state.folder; const f = FIX.folders[id]; const tab = SC.state.tab; const q = r.q;
    if (tab !== 'chat' && tab !== 'tree') SC.state.itab = tab; const itab = SC.state.itab || 'laws';
    const phone = innerWidth <= 720; const insp = phone ? (tab !== 'chat') : SC.state.insp;
    document.documentElement.style.setProperty('--panel-w', SC.state.panelW + 'px');
    const statusTxt = f.state === 'approve' ? t('tree.approve') : f.state === 'work' ? t('tree.working') : t('tree.ready');
    const dot = f.state === 'approve' ? 'warn' : f.state === 'work' ? 'busy' : 'ok';
    const hist = chatHTML(f, q);
    const msgs = hist || emptyChat(f);
    const sugg = !hist ? ['chat.s1', 'chat.s2', 'chat.s3', 'chat.s4'].map(function (k) { return '<button class="chip" data-act="suggest"><span>' + esc(t(k)) + '</span></button>'; }).join('') : '';
    const customs = (FIX.custom[id] || []).map(function (c) { return ['app:' + c.id, c.icon, c.name]; });
    const tabs = TABS.concat(customs).map(function (x) { const sel = x[0] === itab; let badge = ''; if (x[0] === 'todo' && f.todo !== 'none') badge = '<span class="badge">' + (f.todo === 'git' ? 34 : 8) + '</span>'; return '<button class="tab" role="tab" id="tab-' + x[0] + '" aria-selected="' + sel + '" aria-controls="ibody" tabindex="' + (sel ? 0 : -1) + '" data-act="itab" data-tab="' + x[0] + '" aria-label="' + esc(x[2] || t('tab.' + x[0])) + '" data-tip="' + esc(x[2] || t('tab.' + x[0])) + '">' + ic(x[1]) + '<span class="tl">' + esc(x[2] || t('tab.' + x[0])) + '</span>' + badge + '</button>'; }).join('');
    content.innerHTML =
      '<div class="folder' + (SC.state.wide ? ' expanded' : '') + (insp ? ' insp-open' : '') + '" id="folder">' +
      '<section class="chat-pane" aria-label="' + esc(t('chat.region')) + '"><h1 class="sr-only">' + esc(f.name) + '</h1><div class="hb"><button class="btn flat icon backbtn" data-act="backtree" aria-label="' + esc(t('a.back')) + '">' + ic('chevL') + '</button>' + crumbs(id) + '<span class="status only-wide" style="margin-right:6px"><span class="dot ' + dot + '"></span>' + esc(statusTxt) + '</span><button class="chip outline rules" data-act="gotab" data-tab="laws" aria-label="' + esc(t('rules.chip', { n: SC.eff(id, 'law').length })) + '" data-tip="' + esc(t('rules.tip')) + '">' + ic('law') + '<span class="num">' + SC.eff(id, 'law').length + '</span><span class="rl">' + esc(t('tab.laws')) + '</span></button><button class="chip outline engine only-wide" data-act="goconfig" data-tip="' + esc(t('chat.engine.tip')) + '">' + ic('terminal') + '<span>' + engineLabel(f) + '</span></button>' +
      '<button class="btn flat icon only-narrow" style="display:none" data-act="inspopen" aria-label="' + esc(t('a.panel')) + '">' + ic('board') + '</button><button class="btn flat icon" data-act="foldermenu" aria-label="' + esc(t('a.menu')) + '" aria-haspopup="menu">' + ic('more') + '</button></div>' +
      (f.conn === 'missing' ? '' : '') +
      '<div class="messages" id="messages" tabindex="0" role="log" aria-live="polite" aria-label="' + esc(t('chat.log')) + '">' + msgs + '</div>' +
      '<div class="composer-wrap"><div class="suggest" role="group" aria-label="' + esc(t('chat.sugg')) + '">' + sugg + '</div><div class="composer"><button class="btn flat circular" data-act="attach" aria-label="' + esc(t('a.attach')) + '" aria-haspopup="menu">' + ic('clip') + '</button><button class="btn flat circular" data-act="composerrule" aria-label="' + esc(t('rules.composer')) + '" data-tip="' + esc(t('rules.composer')) + '">' + ic('law') + '</button><textarea id="msg" rows="1" placeholder="' + esc(t('chat.ph', { n: f.name })) + '" aria-label="' + esc(t('chat.ph', { n: f.name })) + '"></textarea><button class="btn flat circular" data-act="dictate" aria-pressed="false" aria-label="' + esc(t('a.dictate')) + '">' + ic('mic') + '</button><button class="btn suggested circular" data-act="send" aria-label="' + esc(t('a.send')) + '">' + ic('up') + '</button></div></div></section>' +
      '<div class="splitter" id="splitter" role="separator" aria-orientation="vertical" tabindex="0" aria-label="' + esc(t('a.resize')) + '" aria-valuemin="340" aria-valuemax="720" aria-valuenow="' + SC.state.panelW + '"></div>' +
      '<aside class="inspector" aria-label="' + esc(t('a.panel')) + '"><div class="itabs"><div class="tabs" role="tablist" aria-label="' + esc(t('a.foldertabs')) + '">' + tabs + '</div><button class="btn flat icon" data-act="addtab" aria-label="' + esc(t('app.add')) + '" data-tip="' + esc(t('app.add')) + '">' + ic('plus') + '</button><button class="btn flat icon" data-act="expand" aria-label="' + esc(SC.state.wide ? t('a.collapse') : t('a.expand')) + '" aria-pressed="' + SC.state.wide + '">' + ic(SC.state.wide ? 'collapse' : 'expand') + '</button><button class="btn flat icon only-narrow" data-act="inspclose" aria-label="' + esc(t('a.close')) + '">' + ic('x') + '</button></div>' +
      '<div class="hb only-phone"><button class="btn flat icon" data-act="gochat" aria-label="' + esc(t('a.back')) + '">' + ic('chevL') + '</button><div class="title">' + esc(SC.tabName(id, itab)) + '<small>' + esc(f.name) + '</small></div></div>' +
      '<div class="ibody" id="ibody" tabindex="0" role="tabpanel" aria-labelledby="tab-' + itab + '"></div></aside>' +
      (phone && FAB[itab] && tab !== 'chat' && !(itab === 'todo' && f.todo !== 'native' ) && !(itab === 'todo' && f.todo === 'none') ? '<button class="fab" data-act="fab" data-k="' + FAB[itab] + '" aria-label="' + esc(t(FABL[itab])) + '">' + ic('plus') + '</button>' : '') + '</div>' + tabbar(f, tab);
    const body = SC.$('#ibody'); const p = itab.indexOf('app:') === 0 ? SC.panels.app : SC.panels[itab]; if (p) p(body, f, q, itab);
    wireFolder(f);
    const list = SC.$('#messages'); if (list) list.scrollTop = list.scrollHeight;
    if (q.m === 'approval') { const w = SC.$('[data-approval]'); if (w) { w.scrollIntoView({ block: 'start' }); w.style.outline = '2px solid var(--accent)'; } }
  };
  const FAB = { todo: 'newtask', memory: 'newnote' };
  const FABL = { todo: 'todo.new', memory: 'mem.new' };
  SC.ACT.fab = function (el) { const k = el.dataset.k; if (k === 'focusadd') { const i = SC.$('#addline'); if (i) { i.scrollIntoView({ block: 'center' }); i.focus(); } } else SC.ACT[k](el); };
  function tabbar(f, tab) {
    const b = function (k, icn, lab, badge, cur) { return '<button data-act="phonetab" data-tab="' + k + '" aria-current="' + (cur === undefined ? tab === k : cur) + '">' + ic(icn) + '<span>' + esc(lab) + '</span>' + (badge ? '<span class="badge" aria-label="' + badge + '">' + badge + '</span>' : '') + '</button>'; };
    const inMore = ['truths', 'config'].indexOf(tab) >= 0;
    return '<nav class="tabbar" aria-label="' + esc(t('a.foldertabs')) + '">' + b('chat', 'chat', t('tab.chat.short'), f.state === 'approve' ? 1 : 0) + b('memory', 'notes', t('tab.memory')) + b('files', 'folder', t('tab.files')) + b('todo', 'todo', t('tab.todo')) + b('laws', 'law', t('tab.laws')) + '<button data-act="more" aria-haspopup="dialog" aria-current="' + inMore + '">' + ic('more') + '<span>' + esc(t('a.more')) + '</span></button></nav>';
  }
  SC.ACT.phonetab = function (el) { SC.go('#/f/' + SC.state.folder + '/' + el.dataset.tab); };
  SC.ACT.itab = function (el) { SC.go('#/f/' + SC.state.folder + '/' + el.dataset.tab); };
  SC.ACT.gochat = function () { SC.go('#/f/' + SC.state.folder + '/chat'); };
  SC.ACT.backtree = function () { SC.go('#/f/' + SC.state.folder + '/chat?view=tree'); };
  SC.ACT.goconfig = function () { SC.go('#/f/' + SC.state.folder + '/config'); };
  SC.ACT.foldermenu = function (el) { SC.folderMenu(SC.state.folder, el, { right: true }); };
  SC.ACT.inspopen = function () { SC.state.insp = true; SC.$('#folder').classList.add('insp-open'); };
  SC.ACT.inspclose = function () { SC.state.insp = false; SC.$('#folder').classList.remove('insp-open'); };
  SC.ACT.expand = function () { SC.state.wide = !SC.state.wide; SC.render(); };
  function wireFolder(f) {
    const narrow = innerWidth <= 980; const opener = SC.$('[data-act="inspopen"]'); if (opener && narrow && innerWidth > 720) opener.style.display = '';
    const ta = SC.$('#msg'); if (ta) { ta.addEventListener('input', function () { ta.style.height = 'auto'; ta.style.height = Math.min(160, ta.scrollHeight) + 'px'; }); ta.addEventListener('keydown', function (e) { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey || (!e.shiftKey && innerWidth > 720))) { e.preventDefault(); SC.ACT.send(); } });
    }
    const tl = SC.$('.tabs'); if (tl) tl.addEventListener('keydown', function (e) { const bs = SC.$$('.tab', tl); const i = bs.indexOf(document.activeElement); if (i < 0) return; let n = -1; if (e.key === 'ArrowRight') n = (i + 1) % bs.length; if (e.key === 'ArrowLeft') n = (i - 1 + bs.length) % bs.length; if (e.key === 'Home') n = 0; if (e.key === 'End') n = bs.length - 1; if (n >= 0) { e.preventDefault(); bs[n].focus(); bs[n].click(); setTimeout(function () { const nt = SC.$('#tab-' + bs[n].dataset.tab); if (nt) nt.focus(); }, 0); } });
    const sp = SC.$('#splitter'); if (!sp) return;
    const MIN = 340, MAX = 720; const set = function (w) { w = Math.max(MIN, Math.min(MAX, Math.round(w))); SC.state.panelW = w; document.documentElement.style.setProperty('--panel-w', w + 'px'); sp.setAttribute('aria-valuenow', w); SC.store.set('panelW', w); };
    sp.addEventListener('pointerdown', function (e) { sp.setPointerCapture(e.pointerId); sp.classList.add('drag'); const move = function (ev) { const r = SC.$('#folder').getBoundingClientRect(); set(r.right - ev.clientX); }; const up = function () { sp.classList.remove('drag'); sp.removeEventListener('pointermove', move); sp.removeEventListener('pointerup', up); }; sp.addEventListener('pointermove', move); sp.addEventListener('pointerup', up); });
    sp.addEventListener('keydown', function (e) { const w = SC.state.panelW; if (e.key === 'ArrowLeft') { set(w + 16); e.preventDefault(); } else if (e.key === 'ArrowRight') { set(w - 16); e.preventDefault(); } else if (e.key === 'Home') { set(MIN); e.preventDefault(); } else if (e.key === 'End') { set(MAX); e.preventDefault(); } });
    sp.addEventListener('dblclick', function () { set(460); });
  }
})();
