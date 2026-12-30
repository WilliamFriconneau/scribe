/* Tree view: the organisation as a zoomable tree diagram, with assistants assigned by drag and drop, and inheritance helpers. */
(function () {
  const SC = window.SC; const esc = SC.esc;
  const A = function (id) { return FIX.assistants.filter(function (x) { return x.id === id; })[0]; };
  SC.assistant = A;
  // ---- inheritance: the nearest explicit value on the chain of ancestors wins
  SC.engineOf = function (id) { const p = SC.path(id).reverse(); for (let i = 0; i < p.length; i++) { const e = FIX.eng[p[i].id]; if (e) return { as: A(e.as), m: e.m, e: e.e, from: p[i].id, explicit: p[i].id === id }; } return { as: A('pi-ocgo'), m: 'GLM-5', e: 'mid', from: 'perso', explicit: false }; };
  SC.budOf = function (id) { const p = SC.path(id).reverse(); for (let i = 0; i < p.length; i++) { const b = FIX.bud[p[i].id]; if (b) return { day: b.day, from: p[i].id, explicit: p[i].id === id }; } return { day: 2, from: 'assistants', explicit: false }; };
  SC.ownFrom = function (key, id) { const p = SC.path(id).reverse(); for (let i = 0; i < p.length; i++) { if (FIX.own[key] && FIX.own[key][p[i].id]) return { from: p[i].id, explicit: p[i].id === id }; } return { from: null, explicit: false }; };
  SC.descendants = function (id) { const out = []; (function w(i) { FIX.folders[i].kids.forEach(function (k) { out.push(k); w(k); }); })(id); return out; };
  const hash = function (s) { let h = 0; for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) >>> 0; return h; };
  SC.todoCount = function (f) { return f.todo === 'none' ? 0 : (f.todo === 'git' ? 4 + hash(f.id) % 30 : hash(f.id) % 9); };
  SC.costToday = function (f) { const c = (hash(f.id + 'c') % 60) / 100 + (f.state === 'work' ? 1.2 : 0); return c.toFixed(2).replace('.', ',') + ' €'; };
  const STATES = { idle: ['', 'tree.idle'], work: ['busy', 'tree.running'], approve: ['warn', 'tree.waiting'], stuck: ['danger', 'tree.stuck'], paused: ['', 'tree.paused'] };
  SC.stateShape = function (s) { return s === 'work' ? ic('refresh') : s === 'approve' ? ic('clock') : s === 'stuck' ? ic('xcircle') : s === 'paused' ? ic('stop') : ic('checkc'); };
  SC.stateLabel = function (s) { return t((STATES[s] || STATES.idle)[1]); };
  // a badge for the engine: solid when explicit, faded when inherited, with the source on hover
  SC.engBadge = function (id) {
    const e = SC.engineOf(id); const src = FIX.folders[e.from].name;
    return '<span class="eng ' + (e.explicit ? 'solid' : 'faded') + '" data-tip="' + esc(e.explicit ? t('inh.here') : t('inh.fromx', { n: src })) + '">' + ic('terminal') + '<span>' + esc(e.as.label.replace('Claude ', '') + (e.m && e.as.models.length > 1 ? ' · ' + e.m : '')) + '</span></span>';
  };
  SC.inhMarker = function (key, id, action) { // "inherited from X" with an override action, or "set here" with a revert action
    let from, explicit;
    if (key === 'engine') { const e = SC.engineOf(id); from = e.from; explicit = e.explicit; } else if (key === 'budget') { const b = SC.budOf(id); from = b.from; explicit = b.explicit; } else { const o = SC.ownFrom(key, id); from = o.from; explicit = o.explicit; }
    if (explicit) return '<span class="chip"><span>' + esc(t('inh.here')) + '</span></span><button class="btn flat sm" data-act="inhrevert" data-key="' + key + '">' + esc(t('inh.revert')) + '</button>';
    if (!from) return '<span class="chip outline"><span>' + esc(t('inh.default')) + '</span></span><button class="btn flat sm" data-act="inhset" data-key="' + key + '">' + esc(t('inh.override')) + '</button>';
    return '<span class="chip outline" data-tip="' + esc(t('inh.fromx', { n: FIX.folders[from].name })) + '">' + ic('tree') + '<span>' + esc(t('inh.fromx', { n: FIX.folders[from].name })) + '</span></span><button class="btn flat sm" data-act="inhset" data-key="' + key + '">' + esc(t('inh.override')) + '</button>';
  };
  SC.ACT.inhset = function (el) { const id = SC.state.folder, k = el.dataset.key; if (k === 'engine') { SC.assignDialog(id); return; } if (k === 'budget') { FIX.bud[id] = { day: SC.budOf(id).day }; } else { (FIX.own[k] = FIX.own[k] || {})[id] = 1; } SC.render(); SC.toast(t('inh.overridden')); };
  SC.ACT.inhrevert = function (el) { const id = SC.state.folder, k = el.dataset.key; if (k === 'engine') delete FIX.eng[id]; else if (k === 'budget') delete FIX.bud[id]; else delete FIX.own[k][id]; SC.render(); SC.toast(t('inh.reverted')); };

  // ---- assignment dialog with the live "what will change" preview
  SC.assignDialog = function (id, assistantId) {
    const f = FIX.folders[id]; const cur = SC.engineOf(id); let as = A(assistantId) || cur.as; let model = as.models.indexOf(cur.m) >= 0 ? cur.m : as.models[0]; let eff = cur.e || 'mid';
    const list = function () { return FIX.assistants.filter(function (x) { return x.from === 'base' || FIX.imported; }); };
    const preview = function () {
      const d = SC.descendants(id); const inherit = [], keep = [];
      d.forEach(function (k) { const p = SC.path(k).reverse(); let over = null; for (let i = 0; i < p.length && p[i].id !== id; i++) { if (FIX.eng[p[i].id]) { over = p[i].id; break; } } if (over) keep.push(k); else inherit.push(k); });
      // folders below an overriding folder keep that choice too
      const names = function (a) { return a.slice(0, 8).map(function (k) { return FIX.folders[k].name; }).join(', ') + (a.length > 8 ? ' …' : ''); };
      return '<ul class="boxed"><li class="row" style="align-items:flex-start"><span class="prefix">' + ic('tree') + '</span><div class="body"><span class="rt">' + esc(t('as.will', { a: 1 + inherit.length, n: as.label })) + '</span><span class="rs wrap">' + esc(f.name + (inherit.length ? ', ' + names(inherit) : '')) + '</span></div></li>' + (keep.length ? '<li class="row" style="align-items:flex-start"><span class="prefix">' + ic('lock') + '</span><div class="body"><span class="rt">' + esc(t('as.keep', { a: keep.length })) + '</span><span class="rs wrap">' + esc(names(keep)) + '</span></div></li>' : '') + '</ul>';
    };
    SC.dialog({ title: t('as.title', { n: f.name }), body: '', footer: '<button class="btn" data-close>' + esc(t('a.cancel')) + '</button><button class="btn suggested" id="asok">' + esc(t('as.apply')) + '</button>',
      onopen: function (d, close) {
        const draw = function () {
          SC.$('.dbody', d).innerHTML = '<div class="field"><label for="asa">' + esc(t('as.assistant')) + '</label><select class="entry" id="asa">' + list().map(function (x) { return '<option value="' + x.id + '"' + (x.id === as.id ? ' selected' : '') + '>' + esc(x.label) + '</option>'; }).join('') + '</select><span class="hint">' + esc(t('h.what')) + ' ' + esc(as.h + ' · ' + as.a) + '</span></div><div class="two"><div class="field"><label for="asm">' + esc(t('cfg.model')) + '</label><select class="entry" id="asm">' + as.models.map(function (m) { return '<option' + (m === model ? ' selected' : '') + '>' + esc(m) + '</option>'; }).join('') + '</select></div><div class="field"><div class="label" id="ase">' + esc(t('cfg.effort')) + '</div><div class="linked" role="radiogroup" aria-labelledby="ase">' + ['low', 'mid', 'high'].map(function (k) { return '<button class="btn" role="radio" aria-checked="' + (eff === k) + '" data-e="' + k + '">' + esc(t('cfg.e.' + k)) + '</button>'; }).join('') + '</div></div></div><div class="field"><div class="label">' + esc(t('as.preview')) + '</div>' + preview() + '</div><p class="caption">' + esc(t('as.cascade')) + '</p>';
        };
        d.addEventListener('change', function (e) { if (e.target.id === 'asa') { as = A(e.target.value); model = as.models[0]; draw(); SC.$('#asa', d).focus(); } if (e.target.id === 'asm') model = e.target.value; });
        d.addEventListener('click', function (e) { const b = e.target.closest('[data-e]'); if (b) { eff = b.dataset.e; draw(); SC.$('[data-e="' + eff + '"]', d).focus(); } });
        draw();
        SC.$('#asok', d).onclick = function () { FIX.eng[id] = { as: as.id, m: model, e: eff }; close(); SC.render(); SC.toast(t('as.done', { n: f.name, a: as.label })); };
      } });
  };

  // ---- layout of the diagram: left to right, one row per visible leaf, parents centred on their children
  const NW = 244, NH = 76, CW = 300, RH = 92;
  const V = { collapsed: new Set(['perso', 'travail']).constructor === Set ? new Set() : null, focus: null, view: null, tx: 24, ty: 24, s: 1, q: '', sel: '' };
  SC.treeState = V;
  function layout() {
    const nodes = [], edges = []; let row = 0; const roots = V.focus ? [V.focus] : FIX.roots;
    (function () { })();
    function place(id, depth) {
      const f = FIX.folders[id]; const kids = V.collapsed.has(id) ? [] : f.kids; let y;
      if (!kids.length) { y = row * RH; row++; } else { const ys = kids.map(function (k) { return place(k, depth + 1); }); y = (ys[0] + ys[ys.length - 1]) / 2; kids.forEach(function (k) { edges.push([id, k]); }); }
      nodes.push({ id: id, x: depth * CW, y: y }); return y;
    }
    roots.forEach(function (r) { place(r, 0); });
    return { nodes: nodes, edges: edges, w: Math.max.apply(null, nodes.map(function (n) { return n.x; })) + NW, h: row * RH };
  }
  function nodeHTML(n) {
    const f = FIX.folders[n.id]; const hasKids = f.kids.length; const col = V.collapsed.has(n.id); const e = SC.engineOf(n.id);
    const st = STATES[f.state] || STATES.idle; const law = SC.eff(n.id, 'law').length;
    return '<div class="tnode' + (V.sel === n.id ? ' sel' : '') + (V.q && SC.norm(f.name).indexOf(SC.norm(V.q)) >= 0 ? ' hit' : '') + '" role="treeitem" id="tn-' + n.id + '" data-id="' + n.id + '" tabindex="' + (V.sel === n.id || (!V.sel && FIX.roots[0] === n.id) ? 0 : -1) + '" aria-level="' + (SC.path(n.id).length) + '" ' + (hasKids ? 'aria-expanded="' + !col + '" ' : '') + 'style="left:' + n.x + 'px;top:' + n.y + 'px;width:' + NW + 'px;height:' + NH + 'px">' +
      '<div class="tn1">' + ic(SC.icon(f), 'ficon') + '<span class="tname">' + esc(f.name) + '</span>' + (f.id === 'assistants' ? '<a class="chip" href="#/veilleur" data-tip="' + esc(t('vl.title')) + '">' + ic('eye') + '<span>' + esc(t('vl.title')) + '</span></a>' : '') + '<button class="btn flat icon tnm" data-act="tnmenu" data-id="' + n.id + '" aria-haspopup="menu" aria-label="' + esc(t('a.more')) + ' · ' + esc(f.name) + '">' + ic('more') + '</button></div>' +
      '<div class="tn2"><span class="status">' + SC.stateShape(f.state) + esc(t(st[1])) + '</span>' + SC.engBadge(n.id) + '</div>' +
      '<div class="tn3"><span title="' + esc(t('tn.todo')) + '">' + ic('todo') + '<span class="num">' + SC.todoCount(f) + '</span></span><span title="' + esc(t('tn.laws')) + '">' + ic('law') + '<span class="num">' + law + '</span></span><span title="' + esc(t('tn.cost')) + '"><span class="num">' + SC.costToday(f) + '</span></span>' + (hasKids ? '<button class="tog" data-act="tntoggle" data-id="' + n.id + '" aria-label="' + esc(col ? t('a.expandnode') : t('a.collapsenode')) + '">' + ic(col ? 'plus' : 'minus') + '<span class="num">' + SC.descendants(n.id).length + '</span></button>' : '') + '</div></div>';
  }
  function draw(c) {
    const L = layout(); const pos = {}; L.nodes.forEach(function (n) { pos[n.id] = n; });
    let svg = ''; L.edges.forEach(function (ed) { const a = pos[ed[0]], b = pos[ed[1]]; const x1 = a.x + NW, y1 = a.y + NH / 2, x2 = b.x, y2 = b.y + NH / 2, xm = x1 + (CW - NW) / 2; const over = !!FIX.eng[ed[1]]; svg += '<path class="' + (over ? 'ov' : 'in') + '" d="M' + x1 + ' ' + y1 + ' H' + xm + ' V' + y2 + ' H' + x2 + '"/>'; if (!over) svg += '<path class="ar" d="M' + (x2 - 6) + ' ' + (y2 - 4) + ' L' + x2 + ' ' + y2 + ' L' + (x2 - 6) + ' ' + (y2 + 4) + '"/>'; });
    // trunk joining the roots
    if (!V.focus) { const ys = FIX.roots.map(function (r) { return pos[r].y + NH / 2; }); svg += '<path class="in" d="M-16 ' + ys[0] + ' V' + ys[ys.length - 1] + '"/>'; FIX.roots.forEach(function (r) { svg += '<path class="in" d="M-16 ' + (pos[r].y + NH / 2) + ' H0"/>'; }); }
    c.querySelector('.tv-canvas').innerHTML = '<svg class="tv-edges" width="' + (L.w + 40) + '" height="' + (L.h + 40) + '" style="left:0;top:0" aria-hidden="true">' + svg + '</svg>' + L.nodes.map(nodeHTML).join('');
    c._L = L; c._pos = pos; applyT(c); mini(c);
  }
  function applyT(c) { c.querySelector('.tv-canvas').style.transform = 'translate(' + V.tx + 'px,' + V.ty + 'px) scale(' + V.s + ')'; mini(c); }
  function mini(c) {
    const L = c._L, m = c.querySelector('.tv-mini'); if (!L || !m) return; const W = 170, H = 110; const sc = Math.min(W / (L.w + 40), H / (L.h + 40)); const vp = c.querySelector('.tv').getBoundingClientRect();
    m.innerHTML = '<svg width="' + W + '" height="' + H + '" role="img" aria-label="' + esc(t('tv.mini')) + '">' + L.nodes.map(function (n) { return '<rect x="' + n.x * sc + '" y="' + n.y * sc + '" width="' + NW * sc + '" height="' + NH * sc + '" rx="1" fill="' + (FIX.eng[n.id] ? 'var(--accent)' : 'var(--ink-2)') + '" opacity="' + (FIX.eng[n.id] ? 1 : .45) + '"/>'; }).join('') + '<rect id="mmv" x="' + (-V.tx / V.s) * sc + '" y="' + (-V.ty / V.s) * sc + '" width="' + (vp.width / V.s) * sc + '" height="' + (vp.height / V.s) * sc + '" fill="none" stroke="var(--accent)" stroke-width="1.5"/></svg>'; m._sc = sc;
  }
  function center(c, id, zoom) { const p = c._pos[id]; if (!p) return; const vp = c.querySelector('.tv').getBoundingClientRect(); if (zoom) V.s = zoom; V.tx = vp.width / 2 - (p.x + NW / 2) * V.s; V.ty = vp.height / 2 - (p.y + NH / 2) * V.s; c.querySelector('.tv-canvas').classList.add('anim'); applyT(c); setTimeout(function () { const cv = c.querySelector('.tv-canvas'); if (cv) cv.classList.remove('anim'); }, 300); }
  function defaults() { V.collapsed.clear(); FIX.order.forEach(function (i) { const f = FIX.folders[i]; if (f.depth >= 1 && f.kids.length && i !== 'dev') V.collapsed.add(i); }); }
  defaults();
  function fit(c) { const L = c._L, vp = c.querySelector('.tv').getBoundingClientRect(); V.s = Math.max(.35, Math.min(1, Math.min(vp.width / (L.w + 60), vp.height / (L.h + 60)))); V.tx = 20; V.ty = 20; applyT(c); }

  // outline alternative: same data as a vertical list, default on a phone and for screen readers
  function outline(c) {
    const rows = []; (function w(ids, d) { ids.forEach(function (id) { const f = FIX.folders[id]; rows.push([f, d]); if (f.kids.length && !V.collapsed.has(id)) w(f.kids, d + 1); }); })(V.focus ? [V.focus] : FIX.roots, 0);
    c.querySelector('.tv-outline').innerHTML = '<ul class="boxed" role="tree" aria-label="' + esc(t('tv.outline')) + '">' + rows.map(function (r) { const f = r[0]; const open = !V.collapsed.has(f.id); return '<li class="row" role="treeitem" aria-level="' + (r[1] + 1) + '" ' + (f.kids.length ? 'aria-expanded="' + open + '"' : '') + ' style="padding-left:' + (12 + r[1] * 16) + 'px"><span class="prefix">' + ic(SC.icon(f)) + '</span><div class="body"><span class="rt clamp-1" style="display:block"><a href="#/f/' + f.id + '/chat" style="color:inherit;text-decoration:none">' + esc(f.name) + '</a></span><span class="rs" style="display:flex;gap:8px;flex-wrap:wrap;align-items:center"><span class="status">' + SC.stateShape(f.state) + esc(SC.stateLabel(f.state)) + '</span>' + SC.engBadge(f.id) + '<span class="num">' + esc(t('tn.counts', { a: SC.todoCount(f), b: SC.eff(f.id, 'law').length, c: SC.costToday(f) })) + '</span></span></div><span class="suffix">' + (f.kids.length ? '<button class="btn flat icon" data-act="tntoggle" data-id="' + f.id + '" aria-label="' + esc(open ? t('a.collapsenode') : t('a.expandnode')) + ' · ' + esc(f.name) + '">' + ic(open ? 'chevD' : 'chevR') + '</button>' : '') + '<button class="btn flat icon" data-act="tnmenu" data-id="' + f.id + '" aria-haspopup="menu" aria-label="' + esc(t('a.more')) + ' · ' + esc(f.name) + '">' + ic('more') + '</button></span></li>'; }).join('') + '</ul>';
  }
  function redraw() { const c = document.getElementById('content'); if (c.querySelector('.tv')) { draw(c); outline(c); const f = c.querySelector('.tv-focus'); if (f) f.innerHTML = V.focus ? '<span class="chip">' + ic('tree') + '<span>' + esc(t('tv.focus', { n: FIX.folders[V.focus].name })) + '</span></span><button class="btn flat sm" data-act="tnunfocus">' + esc(t('tv.unfocus')) + '</button>' : ''; } }
  SC.treeRedraw = redraw;

  SC.screens.tree = function (c) {
    const phone = innerWidth <= 720; if (V.view === null) V.view = phone ? 'outline' : 'tree';
    const pal = FIX.assistants.filter(function (x) { return x.from === 'base' || FIX.imported; });
    c.innerHTML = '<div class="hb"><button class="btn flat icon backbtn" data-act="backtree2" aria-label="' + esc(t('a.back')) + '">' + ic('chevL') + '</button><div class="title"><h1 style="font-size:inherit;margin:0">' + esc(t('nav.tree')) + '</h1><small>' + esc(t('tv.sub')) + '</small></div><div class="end"><div class="linked" role="radiogroup" aria-label="' + esc(t('tv.view')) + '"><button class="btn" role="radio" aria-checked="' + (V.view === 'tree') + '" data-act="tview" data-v="tree">' + ic('tree') + '<span class="only-wide">' + esc(t('tv.diagram')) + '</span></button><button class="btn" role="radio" aria-checked="' + (V.view === 'outline') + '" data-act="tview" data-v="outline">' + ic('list') + '<span class="only-wide">' + esc(t('tv.outline.short')) + '</span></button></div></div></div>' +
      '<div class="tv-bar"><div class="search-entry" style="max-width:260px">' + ic('search') + '<input class="entry" id="tvq" placeholder="' + esc(t('tv.search')) + '" aria-label="' + esc(t('tv.search')) + '" value="' + esc(V.q) + '"></div><span class="tv-focus"></span><span class="sp"></span><button class="btn sm" data-act="tvdemo">' + ic('sparkle') + '<span>' + esc(t('tv.demo')) + '</span></button><button class="btn flat sm" data-act="tvreset">' + esc(t('tv.reset')) + '</button></div>' +
      '<div class="tv-pal" role="group" aria-label="' + esc(t('tv.palette')) + '"><span class="caption">' + esc(t('tv.palette.h')) + '</span>' + pal.map(function (x) { return '<button class="pal" draggable="true" data-as="' + x.id + '" data-act="palpick" aria-label="' + esc(t('tv.assign.x', { n: x.label })) + '">' + ic('grip') + '<span>' + esc(x.label) + '</span></button>'; }).join('') + '<a class="btn flat sm" href="#/settings/import">' + esc(t('imp.link')) + '</a></div>' +
      '<div class="tv-wrap"><div class="tv' + (V.view === 'outline' ? ' hide' : '') + '" tabindex="-1" aria-hidden="' + (V.view === 'outline') + '"><div class="tv-canvas"></div><div class="tv-tools"><button class="btn icon" data-act="tvz" data-d="1" aria-label="' + esc(t('tv.zin')) + '">' + ic('plus') + '</button><button class="btn icon" data-act="tvz" data-d="-1" aria-label="' + esc(t('tv.zout')) + '">' + ic('minus') + '</button><button class="btn icon" data-act="tvfit" aria-label="' + esc(t('tv.fit')) + '">' + ic('expand') + '</button></div><div class="tv-mini" aria-label="' + esc(t('tv.mini')) + '"></div><div class="tv-legend caption"><span><i class="lg in"></i>' + esc(t('tv.l.in')) + '</span><span><i class="lg ov"></i>' + esc(t('tv.l.ov')) + '</span><span class="eng solid">' + ic('terminal') + '<span>' + esc(t('tv.l.solid')) + '</span></span><span class="eng faded">' + ic('terminal') + '<span>' + esc(t('tv.l.faded')) + '</span></span></div></div><div class="tv-outline' + (V.view === 'outline' ? '' : ' hide') + '" tabindex="0"></div></div>';
    draw(c); outline(c); if (V.view === 'tree' && !c._fit) { c._fit = 1; V.s = .9; V.tx = 40; V.ty = 20; applyT(c); }
    const tv = c.querySelector('.tv');
    // pan
    let drag = null; tv.addEventListener('pointerdown', function (e) { if (e.target.closest('.tnode,.tv-tools,.tv-mini,.tv-legend')) return; drag = { x: e.clientX, y: e.clientY, tx: V.tx, ty: V.ty }; tv.setPointerCapture(e.pointerId); tv.classList.add('pan'); });
    tv.addEventListener('pointermove', function (e) { if (!drag) return; V.tx = drag.tx + e.clientX - drag.x; V.ty = drag.ty + e.clientY - drag.y; applyT(c); });
    const end = function () { drag = null; tv.classList.remove('pan'); }; tv.addEventListener('pointerup', end); tv.addEventListener('pointercancel', end);
    // zoom around the pointer
    tv.addEventListener('wheel', function (e) { e.preventDefault(); const r = tv.getBoundingClientRect(); const k = Math.exp(-e.deltaY * 0.0015); zoomAt(c, k, e.clientX - r.left, e.clientY - r.top); }, { passive: false });
    c.querySelector('.tv-mini').addEventListener('click', function (e) { const m = e.currentTarget; const r = m.getBoundingClientRect(); const x = (e.clientX - r.left) / m._sc, y = (e.clientY - r.top) / m._sc; const vp = tv.getBoundingClientRect(); V.tx = vp.width / 2 - x * V.s; V.ty = vp.height / 2 - y * V.s; applyT(c); });
    // keyboard on nodes
    c.addEventListener('keydown', function (e) { const n = e.target.closest && e.target.closest('.tnode'); if (!n) return; const id = n.dataset.id, f = FIX.folders[id]; let to = null;
      if (e.key === 'ArrowLeft') { if (f.kids.length && !V.collapsed.has(id)) { V.collapsed.add(id); redraw(); focusNode(c, id); e.preventDefault(); return; } to = f.parent; } else if (e.key === 'ArrowRight') { if (V.collapsed.has(id)) { V.collapsed.delete(id); redraw(); focusNode(c, id); e.preventDefault(); return; } to = f.kids[0]; }
      else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { const sib = f.parent ? FIX.folders[f.parent].kids : FIX.roots; const i = sib.indexOf(id) + (e.key === 'ArrowDown' ? 1 : -1); to = sib[i]; }
      else if (e.key === 'Enter') { SC.go('#/f/' + id + '/chat'); } else if (e.key === 'a' || e.key === 'ContextMenu' || (e.shiftKey && e.key === 'F10')) { e.preventDefault(); SC.assignDialog(id); } if (to) { e.preventDefault(); V.sel = to; focusNode(c, to); } });
    c.addEventListener('click', function (e) { const n = e.target.closest('.tnode'); if (n && !e.target.closest('button,a')) { V.sel = n.dataset.id; SC.$$('.tnode', c).forEach(function (x) { x.classList.toggle('sel', x === n); x.tabIndex = x === n ? 0 : -1; }); } });
    c.addEventListener('dblclick', function (e) { const n = e.target.closest('.tnode'); if (n && !e.target.closest('button,a')) SC.go('#/f/' + n.dataset.id + '/chat'); });
    // drag an assistant from the palette onto a node
    c.addEventListener('dragstart', function (e) { const p = e.target.closest('.pal'); if (p) { e.dataTransfer.setData('text/sc', 'as:' + p.dataset.as); e.dataTransfer.effectAllowed = 'copy'; } });
    c.addEventListener('dragover', function (e) { const n = e.target.closest('.tnode'); if (n) { e.preventDefault(); SC.$$('.tnode.over', c).forEach(function (x) { x.classList.remove('over'); }); n.classList.add('over'); } });
    c.addEventListener('dragleave', function (e) { const n = e.target.closest('.tnode'); if (n) n.classList.remove('over'); });
    c.addEventListener('drop', function (e) { const n = e.target.closest('.tnode'); if (!n) return; e.preventDefault(); n.classList.remove('over'); const d = (e.dataTransfer.getData('text/sc') || '').split(':'); if (d[0] === 'as') SC.assignDialog(n.dataset.id, d[1]); });
    const q = c.querySelector('#tvq'); q.addEventListener('input', function () { V.q = q.value; redraw(); const hit = FIX.order.filter(function (i) { return V.q && SC.norm(FIX.folders[i].name).indexOf(SC.norm(V.q)) >= 0; })[0]; if (hit && V.view === 'tree') { let p = FIX.folders[hit].parent; while (p) { V.collapsed.delete(p); p = FIX.folders[p].parent; } redraw(); center(c, hit, 1); } });
    q.addEventListener('keydown', function (e) { if (e.key === 'Enter') { const hit = SC.$('.tnode.hit', c); if (hit) { hit.focus(); } } });
  };
  function focusNode(c, id) { const n = c.querySelector('#tn-' + id); if (n) { V.sel = id; SC.$$('.tnode', c).forEach(function (x) { x.tabIndex = x === n ? 0 : -1; }); n.focus(); const p = c._pos[id], vp = c.querySelector('.tv').getBoundingClientRect(); const sx = V.tx + p.x * V.s, sy = V.ty + p.y * V.s; if (sx < 0 || sy < 0 || sx > vp.width - NW * V.s || sy > vp.height - NH * V.s) center(c, id); } }
  function zoomAt(c, k, px, py) { const ns = Math.max(.3, Math.min(1.6, V.s * k)); const r = ns / V.s; V.tx = px - (px - V.tx) * r; V.ty = py - (py - V.ty) * r; V.s = ns; applyT(c); }
  SC.ACT.tvz = function (el) { const c = document.getElementById('content'); const vp = c.querySelector('.tv').getBoundingClientRect(); zoomAt(c, +el.dataset.d > 0 ? 1.25 : .8, vp.width / 2, vp.height / 2); };
  SC.ACT.tvfit = function () { fit(document.getElementById('content')); };
  SC.ACT.tview = function (el) { V.view = el.dataset.v; SC.render(); };
  SC.ACT.tntoggle = function (el) { const id = el.dataset.id; if (V.collapsed.has(id)) V.collapsed.delete(id); else V.collapsed.add(id); redraw(); const c = document.getElementById('content'); const n = c.querySelector('[data-act=tntoggle][data-id="' + id + '"]'); if (n) n.focus(); };
  SC.ACT.tnunfocus = function () { V.focus = null; redraw(); };
  SC.ACT.tnmenu = function (el) {
    const id = el.dataset.id; const f = FIX.folders[id]; const c = document.getElementById('content');
    SC.menu(el, [{ label: t('as.menu'), icon: 'terminal', fn: function () { SC.assignDialog(id); } }, FIX.eng[id] ? { label: t('inh.revert'), icon: 'tree', fn: function () { delete FIX.eng[id]; redraw(); SC.toast(t('inh.reverted')); } } : null, '-',
      { label: t('tv.focus.menu'), icon: 'expand', fn: function () { V.focus = id; c._fit = 0; redraw(); fit(c); } }, f.kids.length ? { label: V.collapsed.has(id) ? t('a.expandnode') : t('a.collapsenode'), icon: 'chevD', fn: function () { SC.ACT.tntoggle({ dataset: { id: id } }); } } : null,
      { label: t('tv.open'), icon: 'chat', fn: function () { SC.go('#/f/' + id + '/chat'); } }].filter(Boolean), { right: true });
  };
  SC.ACT.palpick = function (el) { // keyboard and phone alternative to dragging: pick the assistant, then the branch
    const as = el.dataset.as; const c = document.getElementById('content'); if (c.dataset.drag) return;
    SC.dialog({ title: t('tv.assign.x', { n: A(as).label }), body: '<p>' + esc(t('tv.pickbranch')) + '</p><div class="search-entry">' + ic('search') + '<input class="entry" id="pbq" aria-label="' + esc(t('a.search')) + '"></div><ul class="boxed" id="pbl" style="max-height:44dvh;overflow:auto">' + FIX.order.map(function (i) { const g = FIX.folders[i]; return '<li class="row activatable" tabindex="0" role="button" data-id="' + i + '" style="padding-left:' + (12 + g.depth * 14) + 'px"><span class="prefix">' + ic(SC.icon(g)) + '</span><div class="body"><span class="rt">' + esc(g.name) + '</span></div></li>'; }).join('') + '</ul>',
      onopen: function (d, close) { const l = SC.$('#pbl', d); const pk = function (e) { const r = e.target.closest('[data-id]'); if (r) { close(); SC.assignDialog(r.dataset.id, as); } }; l.onclick = pk; l.onkeydown = function (e) { if (e.key === 'Enter') pk(e); }; SC.$('#pbq', d).oninput = function (e) { const q = SC.norm(e.target.value); SC.$$('li', l).forEach(function (li) { li.hidden = q && SC.norm(li.textContent).indexOf(q) < 0; }); }; } });
  };
  SC.ACT.tvreset = function () { Object.keys(FIX.eng).forEach(function (k) { if (['perso', 'travail', 'assistants'].indexOf(k) < 0) delete FIX.eng[k]; }); defaults(); V.focus = null; V.q = ''; SC.render(); SC.toast(t('tv.reset.done')); };
  SC.ACT.tvdemo = function () {
    const c = document.getElementById('content'); SC.ACT.tvreset(); V.view = 'tree'; SC.render(); const cc = document.getElementById('content');
    setTimeout(function () { FIX.eng.dev = { as: 'opus', m: 'Claude Opus', e: 'high' }; redraw(); center(cc, 'dev', .9); SC.toast(t('tv.demo.1')); }, 500);
    setTimeout(function () { FIX.eng.projb = { as: 'pi-ocgo', m: 'GLM-5', e: 'low' }; redraw(); center(cc, 'projb', .9); SC.toast(t('tv.demo.2')); }, 3200);
  };
})();
