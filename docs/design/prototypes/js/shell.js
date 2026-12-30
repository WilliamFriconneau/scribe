/* Shell: sidebar tree, drag and drop, move dialog, icon picker, search, menus. */
(function () {
  const SC = window.SC; const esc = SC.esc;
  const TINTS = [['', 'tint.neutral'], ['var(--s1)', 'tint.blue'], ['var(--s2)', 'tint.sky'], ['var(--s4)', 'tint.teal'], ['var(--ok)', 'tint.green'], ['var(--warn)', 'tint.amber']];

  function visibleRows() {
    const rows = []; (function walk(ids) { ids.forEach(function (id) { const f = FIX.folders[id]; rows.push(f); if (f.kids.length && SC.state.expanded.has(id)) walk(f.kids); }); })(FIX.roots);
    return rows;
  }
  function row(f, depth) {
    const sel = SC.route && SC.route.path[0] === 'f' && SC.state.folder === f.id;
    const has = f.kids.length > 0; const open = SC.state.expanded.has(f.id);
    const meta = f.state === 'approve' ? '<span class="badge" role="img" aria-label="' + esc(t('tree.approve')) + '">1</span>' : f.state === 'work' ? '<span role="img" aria-label="' + esc(t('tree.working')) + '" data-tip="' + esc(t('tree.working')) + '" style="display:inline-flex">' + ic('refresh') + '</span>' : f.state === 'stuck' ? '<span role="img" aria-label="' + esc(t('tree.stuck')) + '" data-tip="' + esc(t('tree.stuck')) + '" style="display:inline-flex;color:var(--danger)">' + ic('xcircle') + '</span>' : f.state === 'paused' ? '<span role="img" aria-label="' + esc(t('tree.paused')) + '" data-tip="' + esc(t('tree.paused')) + '" style="display:inline-flex">' + ic('stop') + '</span>' : '';
    return '<div class="trow' + (depth === 0 ? ' root' : '') + '" role="treeitem" id="tr-' + f.id + '" data-id="' + f.id + '" draggable="true" aria-level="' + (depth + 1) + '" ' + (has ? 'aria-expanded="' + open + '" ' : '') + 'aria-selected="' + !!sel + '" tabindex="' + (sel ? 0 : -1) + '" style="padding-left:' + (depth * 14 + 2) + 'px">' +
      '<button class="tw ' + (has ? '' : 'leaf') + '" tabindex="-1" aria-hidden="true" data-act="toggle" data-id="' + f.id + '"' + (has ? ' aria-expanded="' + open + '"' : '') + '>' + ic('chevR') + '</button>' +
      ic(SC.icon(f), 'ficon').replace('class="ic ic-' + SC.icon(f) + ' ficon"', 'class="ic ic-' + SC.icon(f) + ' ficon"' + (f.tint ? ' style="color:' + f.tint + '"' : '')) +
      '<span class="tname">' + esc(f.name) + '</span><span class="tmeta">' + meta + '</span></div>';
  }
  SC.renderSidebar = function () {
    const sb = document.getElementById('sidebar'); const r = SC.route || SC.parse(); const p = r.path[0] || 'f';
    const cur = function (n) { return p === n ? ' aria-current="page"' : ''; };
    const pend = FIX.approvals.length;
    sb.innerHTML =
      '<div class="hb"><div class="brand"><svg class="brand-mark" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 20c2-1 3-3 4-6l7-9 3 3-9 7c-3 1-4 2-5 5z"/><path d="M14 6l3 3"/></svg>Scribe</div>' +
      '<button class="btn flat icon" id="main-menu-btn" data-act="mainmenu" aria-label="' + esc(t('a.menu')) + '" aria-haspopup="menu">' + ic('more') + '</button></div>' +
      '<div class="side-search"><button data-act="search" aria-label="' + esc(t('a.search')) + '">' + ic('search') + '<span>' + esc(t('a.search')) + '</span><kbd>Ctrl K</kbd></button></div>' +
      '<div class="side-nav"><a class="nav-item" href="#/tree"' + cur('tree') + '>' + ic('tree') + '<span class="grow">' + esc(t('nav.tree')) + '</span></a><a class="nav-item" href="#/home"' + cur('home') + '>' + ic('home') + '<span class="grow">' + esc(t('nav.home')) + '</span></a>' + '<a class="nav-item" href="#/veilleur"' + cur('veilleur') + '>' + ic('eye') + '<span class="grow">' + esc(t('vl.title')) + '</span></a><a class="nav-item" href="#/approvals"' + cur('approvals') + '>' + ic('shield') + '<span class="grow">' + esc(t('nav.approvals')) + '</span>' + (pend ? '<span class="badge">' + pend + '</span>' : '') + '</a></div>' +
      '<div class="side-label"><span id="tree-label">' + esc(t('nav.folders')) + '</span><button class="btn flat icon" data-act="newfolder" aria-label="' + esc(t('a.newfolder')) + '">' + ic('plus') + '</button></div>' +
      '<div class="tree" role="tree" aria-labelledby="tree-label" id="tree">' + visibleRows().map(function (f) { return row(f, f.depth); }).join('') + '</div>' +
      '<div class="side-foot"><a class="nav-item" href="#/connections"' + cur('connections') + '>' + ic('plug') + '<span class="grow">' + esc(t('nav.connections')) + '</span>' + SC.stIcon('warn', t('s.attention')) + '</a>' +
      '<a class="nav-item" href="#/files"' + cur('files') + '>' + ic('folder') + '<span class="grow">' + esc(t('nav.allfiles')) + '</span></a>' +
      '<a class="nav-item" href="#/settings"' + cur('settings') + '>' + ic('sliders') + '<span class="grow">' + esc(t('nav.settings')) + '</span></a></div>';
    wireTree();
  };

  function selectFolder(id) { SC.state.folder = id; const tab = (SC.route && SC.route.path[0] === 'f' && SC.state.tab !== 'chat') ? SC.state.tab : 'chat'; SC.go('#/f/' + id + '/' + (window.innerWidth <= 720 ? 'chat' : tab)); }
  SC.ACT.toggle = function (el, e) { e.stopPropagation(); const id = el.dataset.id; if (SC.state.expanded.has(id)) SC.state.expanded.delete(id); else SC.state.expanded.add(id); SC.renderSidebar(); const n = SC.$('#tr-' + id); if (n) n.focus(); };

  function wireTree() {
    const tree = SC.$('#tree'); if (!tree) return;
    tree.onclick = function (e) { if (e.target.closest('[data-act="toggle"]')) return; const r = e.target.closest('.trow'); if (r) selectFolder(r.dataset.id); };
    tree.oncontextmenu = function (e) { const r = e.target.closest('.trow'); if (!r) return; e.preventDefault(); folderMenu(r.dataset.id, r, { at: { x: e.clientX, y: e.clientY } }); };
    let lp = 0; tree.ontouchstart = function (e) { const r = e.target.closest('.trow'); if (!r) return; lp = setTimeout(function () { folderMenu(r.dataset.id, r); }, 520); };
    tree.ontouchend = tree.ontouchmove = function () { clearTimeout(lp); };
    tree.onkeydown = function (e) {
      const r = e.target.closest('.trow'); if (!r) return; const rows = SC.$$('.trow', tree); const i = rows.indexOf(r); const f = FIX.folders[r.dataset.id];
      const mv = function (n) { if (n) { rows.forEach(function (x) { x.tabIndex = -1; }); n.tabIndex = 0; n.focus(); e.preventDefault(); } };
      if (e.key === 'ArrowDown') mv(rows[i + 1]); else if (e.key === 'ArrowUp') mv(rows[i - 1]); else if (e.key === 'Home') mv(rows[0]); else if (e.key === 'End') mv(rows[rows.length - 1]);
      else if (e.key === 'ArrowRight') { if (f.kids.length && !SC.state.expanded.has(f.id)) { SC.state.expanded.add(f.id); SC.renderSidebar(); SC.$('#tr-' + f.id).focus(); } else mv(rows[i + 1]); e.preventDefault(); }
      else if (e.key === 'ArrowLeft') { if (f.kids.length && SC.state.expanded.has(f.id)) { SC.state.expanded.delete(f.id); SC.renderSidebar(); SC.$('#tr-' + f.id).focus(); } else if (f.parent) mv(SC.$('#tr-' + f.parent)); e.preventDefault(); }
      else if (e.key === 'Enter' || e.key === ' ') { selectFolder(f.id); e.preventDefault(); }
      else if (e.key === 'F2') { SC.ACT.rename({ dataset: { id: f.id } }); }
      else if (e.key === 'ContextMenu' || (e.shiftKey && e.key === 'F10')) { e.preventDefault(); folderMenu(f.id, r); }
      else if (e.altKey && (e.key === 'ArrowUp' || e.key === 'ArrowDown')) { e.preventDefault(); SC.moveSheet(f.id); }
    };
    tree.ondragstart = function (e) { const r = e.target.closest('.trow'); if (!r) return; e.dataTransfer.setData('text/sc', 'folder:' + r.dataset.id); e.dataTransfer.effectAllowed = 'move'; r.classList.add('dragging'); };
    tree.ondragend = function () { clearDrop(); SC.$$('.dragging').forEach(function (x) { x.classList.remove('dragging'); }); };
    tree.ondragover = function (e) {
      const r = e.target.closest('.trow'); if (!r) return; e.preventDefault(); clearDrop();
      const b = r.getBoundingClientRect(); const y = (e.clientY - b.top) / b.height; const isFile = SC.dragKind === 'file';
      const z = isFile ? 'in' : (y < .28 ? 'before' : y > .72 ? 'after' : 'in'); r.dataset.zone = z; r.classList.add('drop-' + z);
    };
    tree.ondragleave = function (e) { if (!tree.contains(e.relatedTarget)) clearDrop(); };
    tree.ondrop = function (e) {
      const r = e.target.closest('.trow'); if (!r) return; e.preventDefault(); const z = r.dataset.zone || 'in'; clearDrop();
      const d = e.dataTransfer.getData('text/sc') || ''; const parts = d.split(':');
      if (parts[0] === 'folder') SC.moveDialog(parts[1], r.dataset.id, z);
      else if (parts[0] === 'file') { SC.toast(t('toast.filemoved', { f: parts[1], d: FIX.folders[r.dataset.id].name }), { undo: function () { SC.toast(t('toast.undone')); } }); }
      else if (parts[0] === 'card') { SC.toast(t('toast.cardmoved', { d: FIX.folders[r.dataset.id].name })); }
    };
  }
  function clearDrop() { SC.$$('.trow').forEach(function (x) { x.classList.remove('drop-in', 'drop-before', 'drop-after'); delete x.dataset.zone; }); }
  SC.dragKind = '';

  function folderMenu(id, anchor, opts) {
    const f = FIX.folders[id];
    SC.menu(anchor, [
      { label: t('m.newsub'), icon: 'plus', fn: function () { SC.ACT.newfolder({ dataset: { parent: id } }); } },
      { label: t('m.rename'), icon: 'edit', kbd: 'F2', fn: function () { SC.ACT.rename({ dataset: { id: id } }); } },
      { label: t('m.icon'), icon: 'palette', fn: function () { SC.iconPicker(id); } },
      { label: t('m.moveto'), icon: 'move', kbd: 'Alt ↕', fn: function () { SC.moveSheet(id); } },
      '-',
      f.dev ? { label: t('m.unlink'), icon: 'link', fn: function () { SC.toast(t('toast.unlinked')); } } : { label: t('m.link'), icon: 'link', fn: function () { SC.go('#/f/' + id + '/config'); } },
      '-', { label: t('m.delete'), icon: 'trash', danger: true, fn: function () { SC.confirmDelete(f); } },
      '-', { label: t('proto.btn'), icon: 'list', fn: function () { SC.ACT.proto(anchor); } }
    ], opts);
  }
  SC.folderMenu = folderMenu;
  SC.confirmDelete = function (f) {
    SC.dialog({ title: t('d.delete.title', { n: f.name }), body: '<p>' + esc(t('d.delete.text', { n: f.notes })) + '</p>', footer: '<button class="btn" data-close>' + esc(t('a.cancel')) + '</button><button class="btn destructive" data-close data-act="toastundo">' + esc(t('a.delete')) + '</button>' });
  };
  SC.ACT.toastundo = function () { SC.toast(t('toast.deleted'), { undo: function () { SC.toast(t('toast.undone')); } }); };
  SC.ACT.rename = function (el) {
    const f = FIX.folders[el.dataset.id];
    SC.dialog({ title: t('m.rename'), body: '<div class="field"><label for="rn">' + esc(t('f.name')) + '</label><input class="entry" id="rn" value="' + esc(f.name) + '" maxlength="80"></div>', footer: '<button class="btn" data-close>' + esc(t('a.cancel')) + '</button><button class="btn suggested" id="rnok">' + esc(t('a.save')) + '</button>',
      onopen: function (d, close) { const inp = SC.$('#rn', d); inp.select(); const ok = function () { if (inp.value.trim()) { f.name = inp.value.trim(); close(); SC.render(); SC.toast(t('toast.saved')); } }; SC.$('#rnok', d).onclick = ok; inp.onkeydown = function (e) { if (e.key === 'Enter') ok(); }; } });
  };
  SC.ACT.newfolder = function (el) {
    const parent = (el && el.dataset && el.dataset.parent) || '';
    const opts = FIX.order.map(function (i) { const f = FIX.folders[i]; return '<option value="' + i + '"' + (i === (parent || SC.state.folder) ? ' selected' : '') + '>' + '&nbsp;&nbsp;'.repeat(f.depth) + esc(f.name) + '</option>'; }).join('');
    SC.dialog({ title: t('a.newfolder'), body: '<div class="field"><label for="nf">' + esc(t('f.name')) + '</label><input class="entry" id="nf" maxlength="80" placeholder="' + esc(t('f.name.ph')) + '"></div><div class="field"><label for="np">' + esc(t('f.inside')) + '</label><select class="entry" id="np">' + opts + '</select></div><p class="caption">' + esc(t('f.inherit')) + '</p>',
      footer: '<button class="btn" data-close>' + esc(t('a.cancel')) + '</button><button class="btn suggested" id="nfok">' + esc(t('a.create')) + '</button>',
      onopen: function (d, close) { SC.$('#nfok', d).onclick = function () { const n = SC.$('#nf', d).value.trim(); if (!n) { SC.$('#nf', d).setAttribute('aria-invalid', 'true'); SC.$('#nf', d).focus(); return; } close(); SC.toast(t('toast.created', { n: n })); }; } });
  };
  SC.iconPicker = function (id) {
    const f = FIX.folders[id]; let icon = SC.icon(f), tint = f.tint || '';
    const body = function () {
      return '<div class="field"><div class="label" id="ipl">' + esc(t('ip.icon')) + '</div><div class="seg-pick" role="group" aria-labelledby="ipl">' + FOLDER_ICONS.map(function (n) { return '<button data-ico="' + n + '" aria-pressed="' + (n === icon) + '" aria-label="' + n + '">' + ic(n, 'lg') + '</button>'; }).join('') + '</div></div>' +
        '<div class="field"><div class="label" id="ipc">' + esc(t('ip.tint')) + '</div><div class="swatches" role="group" aria-labelledby="ipc">' + TINTS.map(function (x) { return '<button data-tint="' + x[0] + '" aria-pressed="' + (x[0] === tint) + '" aria-label="' + esc(t(x[1])) + '" style="background:' + (x[0] || 'var(--ink-2)') + '"></button>'; }).join('') + '</div></div>';
    };
    SC.dialog({ title: t('m.icon') + ' · ' + f.name, body: body(), footer: '<button class="btn" data-close>' + esc(t('a.cancel')) + '</button><button class="btn suggested" id="ipok">' + esc(t('a.save')) + '</button>',
      onopen: function (d, close) {
        const b = SC.$('.dbody', d);
        b.onclick = function (e) { const i = e.target.closest('[data-ico]'), c = e.target.closest('[data-tint]'); if (i) icon = i.dataset.ico; if (c) tint = c.dataset.tint; if (i || c) { b.innerHTML = body(); } };
        SC.$('#ipok', d).onclick = function () { f.userIcon = icon; f.tint = tint; close(); SC.render(); SC.toast(t('toast.saved')); };
      } });
  };

  // move dialog: before and after preview
  function miniTree(rootId, hlId, ghost) {
    const out = []; (function walk(id, d) { const f = FIX.folders[id]; out.push('<div class="' + (id === hlId ? (ghost ? 'ghost' : 'hl') : '') + '" style="padding-left:' + (d * 14 + 4) + 'px">' + ic(SC.icon(f)) + '<span>' + esc(f.name) + '</span></div>'); f.kids.forEach(function (k) { walk(k, d + 1); }); })(rootId, 0);
    return '<div class="mini-tree">' + out.join('') + '</div>';
  }
  function anc(id) { return SC.path(id).map(function (f) { return f.id; }); }
  function applyMove(id, target, zone) {
    const f = FIX.folders[id]; const old = FIX.folders[f.parent]; if (old) old.kids = old.kids.filter(function (k) { return k !== id; });
    let np = zone === 'in' ? target : FIX.folders[target].parent; const T = FIX.folders[np];
    let idx = T.kids.length; if (zone !== 'in') { idx = T.kids.indexOf(target) + (zone === 'after' ? 1 : 0); }
    T.kids.splice(idx, 0, id); f.parent = np; (function fix(x, d) { x.depth = d; x.kids.forEach(function (k) { fix(FIX.folders[k], d + 1); }); })(f, T.depth + 1);
    SC.state.expanded.add(np);
  }
  SC.moveDialog = function (id, target, zone) {
    const f = FIX.folders[id]; const np = zone === 'in' ? target : FIX.folders[target].parent;
    if (anc(np).indexOf(id) >= 0) { SC.toast(t('toast.cantmove')); return; }
    if (np === f.parent && zone === 'in') { SC.toast(t('toast.samefolder')); return; }
    const prev = f.parent; const nameOf = function (i) { return FIX.folders[i] ? FIX.folders[i].name : ''; };
    const before = SC.eff(id, 'law').map(function (x) { return x.text; });
    // simulate the move on the real tree, read the result, then restore it
    const snap = { o: FIX.folders[prev].kids.slice(), n: FIX.folders[np].kids.slice(), d: f.depth, ex: new Set(SC.state.expanded) };
    applyMove(id, target, zone);
    const after = SC.eff(id, 'law').map(function (x) { return x.text; }); const afterTree = miniTree(np, id);
    f.parent = prev; FIX.folders[prev].kids = snap.o; FIX.folders[np].kids = snap.n; (function fix(x, d) { x.depth = d; x.kids.forEach(function (k) { fix(FIX.folders[k], d + 1); }); })(f, snap.d); SC.state.expanded = snap.ex;
    const lost = before.filter(function (x) { return after.indexOf(x) < 0; }), gained = after.filter(function (x) { return before.indexOf(x) < 0; });
    const list = function (arr) { return arr.length ? '<ul style="margin:4px 0 0;padding-left:18px">' + arr.map(function (x) { return '<li class="wrap">' + esc(x) + '</li>'; }).join('') + '</ul>' : ''; };
    const body = '<p>' + esc(t('mv.intro', { n: f.name, p: nameOf(np) })) + '</p><div class="two"><div class="field"><div class="label">' + esc(t('mv.before')) + '</div>' + miniTree(prev, id) + '</div><div class="field"><div class="label">' + esc(t('mv.after')) + '</div>' + afterTree + '</div></div>' +
      '<ul class="boxed"><li class="row" style="align-items:flex-start"><span class="prefix">' + ic('law') + '</span><div class="body"><span class="rt">' + esc(t('mv.laws', { a: lost.length, b: gained.length })) + '</span>' + (lost.length ? '<span class="rs">' + esc(t('mv.lost')) + list(lost) + '</span>' : '') + (gained.length ? '<span class="rs">' + esc(t('mv.gained')) + list(gained) + '</span>' : '') + (!lost.length && !gained.length ? '<span class="rs">' + esc(t('mv.nochange')) + '</span>' : '') + '</div></li>' +
      '<li class="row"><span class="prefix">' + ic('sparkle') + '</span><div class="body"><span class="rt">' + esc(t('mv.triage')) + '</span><span class="rs">' + esc(t('mv.triage.sub')) + '</span></div></li></ul>';
    SC.dialog({ title: t('mv.title', { n: f.name }), wide: true, body: body, footer: '<button class="btn" data-close>' + esc(t('a.cancel')) + '</button><button class="btn suggested" id="mvok">' + esc(t('a.move')) + '</button>',
      onopen: function (d, close) { SC.$('#mvok', d).onclick = function () { applyMove(id, target, zone); SC.triage = id; close(); SC.go('#/f/' + id + '/chat'); SC.render(); SC.toast(t('toast.moved', { n: f.name, p: nameOf(f.parent) }), { undo: function () { SC.toast(t('toast.undone')); } }); }; } });
  };
  SC.moveSheet = function (id) {
    const f = FIX.folders[id]; const bad = {}; (function m(i) { bad[i] = 1; FIX.folders[i].kids.forEach(m); })(id);
    SC.dialog({ title: t('m.moveto') + ' · ' + f.name, body: '<div class="search-entry">' + ic('search') + '<input class="entry" id="mvq" placeholder="' + esc(t('a.search')) + '" aria-label="' + esc(t('a.search')) + '"></div><ul class="boxed" id="mvl" role="listbox" style="max-height:44dvh;overflow:auto">' + FIX.order.filter(function (i) { return !bad[i]; }).map(function (i) { const g = FIX.folders[i]; return '<li class="row activatable" role="option" tabindex="0" data-id="' + i + '" style="padding-left:' + (12 + g.depth * 14) + 'px"><span class="prefix">' + ic(SC.icon(g)) + '</span><div class="body"><span class="rt">' + esc(g.name) + '</span></div></li>'; }).join('') + '</ul>',
      onopen: function (d, close) {
        const l = SC.$('#mvl', d); l.onclick = function (e) { const r = e.target.closest('[data-id]'); if (r) { close(); SC.moveDialog(id, r.dataset.id, 'in'); } };
        l.onkeydown = function (e) { if (e.key === 'Enter') { const r = e.target.closest('[data-id]'); if (r) r.click(); } };
        SC.$('#mvq', d).oninput = function (e) { const q = e.target.value.toLowerCase(); SC.$$('li', l).forEach(function (li) { li.hidden = q && li.textContent.toLowerCase().indexOf(q) < 0; }); };
      } });
  };

  // search palette
  SC.ACT.search = function () {
    let scope = 'all', sel = 0, items = [];
    const here = SC.state.folder;
    const dlg = SC.dialog({ title: t('a.search'), body: '<div class="search-entry">' + ic('search') + '<input class="entry" id="cpq" role="combobox" aria-expanded="true" aria-controls="cpl" aria-autocomplete="list" placeholder="' + esc(t('sr.ph')) + '"></div><div class="linked" role="group" aria-label="' + esc(t('sr.scope')) + '"><button class="btn" data-sc="all" aria-pressed="true">' + esc(t('sr.all')) + '</button><button class="btn" data-sc="here" aria-pressed="false">' + esc(t('sr.here', { n: FIX.folders[here].name })) + '</button></div><div class="cp-list" id="cpl" role="listbox"></div>', 
      onopen: function (d, close) {
        const q = SC.$('#cpq', d), l = SC.$('#cpl', d);
        function build() {
          const s = SC.norm(q.value.trim()); items = [];
          const add = function (g, title, sub, icon, hash) { if (!s || SC.norm(title + ' ' + sub).indexOf(s) >= 0) items.push({ g: g, title: title, sub: sub, icon: icon, hash: hash }); };
          FIX.order.forEach(function (i) { const f = FIX.folders[i]; if (scope === 'here' && i !== here && f.parent !== here) return; add('sr.folders', f.name, SC.path(i).slice(0, -1).map(function (x) { return x.name; }).join(' › '), SC.icon(f), '#/f/' + i + '/chat'); });
          FIX.notes.default.forEach(function (n) { add('sr.notes', n.t, FIX.folders.house.name, 'notes', '#/f/house/memory'); });
          FIX.files.projets.forEach(function (n) { add('sr.files', n.n, FIX.folders.projets.name, 'file', '#/f/projets/files'); });
          FIX.tasksNative.forEach(function (n) { add('sr.tasks', n.title, FIX.folders.projets.name, 'todo', '#/f/projets/todo'); });
          (FIX.notes.scribe).forEach(function (n) { if (scope === 'here' && here !== 'scribe') return; add('sr.notes', n.t, 'Scribe', 'notes', '#/f/scribe/memory'); });
          (FIX.files.scribe).forEach(function (n) { if (scope === 'here' && here !== 'scribe') return; add('sr.files', n.n, 'Scribe', 'file', '#/f/scribe/files'); });
          FIX.tasksGit.forEach(function (n) { if (scope === 'here' && here !== 'scribe') return; add('sr.tasks', n.title, '#' + n.id, 'todo', '#/f/scribe/todo'); });
          (SC.eff('scribe', 'law')).forEach(function (n) { if (scope === 'here' && here !== 'scribe') return; add('sr.laws', n.text, '', 'law', '#/f/scribe/laws'); });
          items = items.slice(0, 40); sel = 0; draw();
        }
        function draw() {
          if (!items.length) { l.innerHTML = '<div class="status-page" style="min-height:140px">' + '<h2 class="title-4">' + esc(t('sr.none')) + '</h2><p>' + esc(scope === 'here' ? t('sr.none.here') : t('sr.none.all')) + '</p></div>'; return; }
          let g = '', h = ''; items.forEach(function (it, i) { if (it.g !== g) { g = it.g; h += '<div class="cp-group">' + esc(t(g)) + '</div>'; } h += '<div class="cp-item" role="option" id="cp' + i + '" data-i="' + i + '" aria-selected="' + (i === sel) + '">' + ic(it.icon) + '<span class="t">' + esc(it.title) + '</span><span class="caption clamp-1" style="max-width:40%">' + esc(it.sub) + '</span></div>'; });
          l.innerHTML = h; q.setAttribute('aria-activedescendant', 'cp' + sel);
        }
        const go = function (i) { const it = items[i]; if (it) { close(); SC.go(it.hash); } };
        q.oninput = build; l.onclick = function (e) { const r = e.target.closest('[data-i]'); if (r) go(+r.dataset.i); };
        q.onkeydown = function (e) { if (e.key === 'ArrowDown') { sel = Math.min(items.length - 1, sel + 1); draw(); SC.$('#cp' + sel, l) && SC.$('#cp' + sel, l).scrollIntoView({ block: 'nearest' }); e.preventDefault(); } else if (e.key === 'ArrowUp') { sel = Math.max(0, sel - 1); draw(); SC.$('#cp' + sel, l) && SC.$('#cp' + sel, l).scrollIntoView({ block: 'nearest' }); e.preventDefault(); } else if (e.key === 'Enter') go(sel); };
        SC.$('.linked', d).onclick = function (e) { const b = e.target.closest('[data-sc]'); if (!b) return; scope = b.dataset.sc; SC.$$('[data-sc]', d).forEach(function (x) { x.setAttribute('aria-pressed', x === b); }); build(); };
        build();
      } });
    return dlg;
  };

  SC.ACT.mainmenu = function (el) {
    SC.menu(el, [
      { label: t('th.light'), icon: 'sun', fn: function () { SC.setTheme('light'); } }, { label: t('th.dark'), icon: 'moon', fn: function () { SC.setTheme('dark'); } }, { label: t('th.auto'), icon: 'globe', fn: function () { SC.setTheme('auto'); } }, '-',
      { label: SC.state.lang === 'fr' ? 'English' : 'Français', icon: 'globe', fn: function () { SC.setLang(SC.state.lang === 'fr' ? 'en' : 'fr'); } },
      { label: t('m.shortcuts'), icon: 'terminal', kbd: 'Ctrl ?', fn: SC.shortcuts }, '-',
      { label: t('proto.btn'), icon: 'list', fn: function () { SC.ACT.proto(el); } }
    ], { });
  };
  SC.shortcuts = function () {
    const k = [['Ctrl K', 'sc.search'], ['Ctrl N', 'sc.new'], ['F10', 'sc.menu'], ['↑ ↓ ← →', 'sc.tree'], ['Alt ↑ ↓', 'sc.move'], ['F2', 'sc.rename'], ['Shift F10', 'sc.context'], ['Esc', 'sc.esc'], ['← →', 'sc.tabs'], ['Ctrl Enter', 'sc.send']];
    SC.dialog({ title: t('m.shortcuts'), body: '<ul class="boxed">' + k.map(function (x) { return '<li class="row"><div class="body"><span class="rt">' + esc(t(x[1])) + '</span></div><span class="suffix"><kbd>' + esc(x[0]) + '</kbd></span></li>'; }).join('') + '</ul>' });
  };
  document.addEventListener('keydown', function (e) { if ((e.ctrlKey || e.metaKey) && e.key === '?') { SC.shortcuts(); } });

  // prototype index (not part of the product)
  SC.PROTO = [
    ['proto.g.workspace', [['#/tree', 'proto.tree'], ['#/veilleur', 'proto.veilleur'], ['#/settings/import', 'proto.import'], ['#/approvals', 'proto.approvals'], ['#/f/scribe/chat', 'proto.chat'], ['#/f/house/chat', 'proto.emptychat'], ['#/home', 'proto.home'], ['#/f/scribe/chat?s=triage', 'proto.triage']]],
    ['proto.g.folder', [['#/f/scribe/laws', 'proto.laws'], ['#/f/scribe/truths', 'proto.truths'], ['#/f/scribe/memory', 'proto.memory'], ['#/f/scribe/files', 'proto.files'], ['#/f/scribe/files?v=code', 'proto.code'], ['#/f/house/files', 'proto.filesempty'], ['#/f/scribe/todo', 'proto.todogit'], ['#/f/projets/todo', 'proto.todonative'], ['#/f/scribe/config', 'proto.config'], ['#/f/house/config', 'proto.confignodev'], ['#/f/proje/todo', 'proto.todobroken']]],
    ['proto.g.global', [['#/connections', 'proto.connections'], ['#/files', 'proto.allfiles'], ['#/settings', 'proto.settings'], ['#/settings/harnesses', 'proto.harnesses'], ['#/onboarding', 'proto.onboarding']]],
    ['proto.g.system', [['#/states', 'proto.states'], ['#/system', 'proto.system'], ['#/f/scribe/todo?s=loading', 'proto.loading'], ['#/f/scribe/memory?s=error', 'proto.error']]]
  ];
  SC.ACT.proto = function (el) {
    const items = []; SC.PROTO.forEach(function (g) { items.push({ label: t(g[0]).toUpperCase(), fn: function () {} }); g[1].forEach(function (x) { items.push({ label: t(x[1]), fn: function () { SC.go(x[0]); } }); }); });
    const m = SC.menu(el, items, { right: true }); m.classList.add('proto-menu');
    SC.$$('.mi', m).forEach(function (b, i) { if (!items[i].icon && items[i].label === items[i].label.toUpperCase() && !items[i].label.startsWith('#')) { b.style.cssText = 'font-size:0.6875rem;font-weight:700;color:var(--ink-2);min-height:28px;pointer-events:none'; } });
  };
  // phone "more" sheet
  SC.ACT.more = function () {
    const f = SC.state.folder; const rows = [['truths', 'tab.truths', 'truth'], ['config', 'tab.config', 'sliders']].map(function (x) { return '<a class="row activatable" href="#/f/' + f + '/' + x[0] + '" data-close style="text-decoration:none;color:inherit"><span class="prefix">' + ic(x[2]) + '</span><div class="body"><span class="rt">' + esc(t(x[1])) + '</span></div></a>'; }).join('') + (FIX.custom[f] || []).map(function (c) { return '<a class="row activatable" href="#/f/' + f + '/app:' + c.id + '" data-close style="text-decoration:none;color:inherit"><span class="prefix">' + ic(c.icon) + '</span><div class="body"><span class="rt">' + esc(c.name) + '</span></div></a>'; }).join('') + '<button class="row activatable" data-act="addtab" data-close style="border:0;background:none;text-align:left;width:100%"><span class="prefix">' + ic('plus') + '</span><div class="body"><span class="rt">' + esc(t('app.add')) + '</span></div></button>';
    const g = [['#/approvals', 'nav.approvals', 'shield'], ['#/connections', 'nav.connections', 'plug'], ['#/files', 'nav.allfiles', 'folder'], ['#/settings', 'nav.settings', 'sliders']].map(function (x) { return '<a class="row activatable" href="' + x[0] + '" data-close style="text-decoration:none;color:inherit"><span class="prefix">' + ic(x[2]) + '</span><div class="body"><span class="rt">' + esc(t(x[1])) + '</span></div></a>'; }).join('');
    SC.dialog({ title: t('a.more'), body: '<div class="group"><header><h3>' + esc(t('more.folder')) + '</h3></header><div class="boxed">' + rows + '</div></div><div class="group"><header><h3>' + esc(t('more.global')) + '</h3></header><div class="boxed"><button class="row activatable" style="border:0;background:none;text-align:left;width:100%" data-act="search" data-close><span class="prefix">' + ic('search') + '</span><div class="body"><span class="rt">' + esc(t('a.search')) + '</span></div></button>' + g + '</div></div>' });
  };
})();
