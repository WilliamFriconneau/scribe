/* Boot. */
(function () {
  const SC = window.SC;
  SC.after = function () {
    const app = document.getElementById('app'); const p = SC.route.path[0];
    if (p !== 'onboarding') app.classList.remove('bare');
    SC.after0();
    const pb = document.getElementById('proto'); if (pb) pb.querySelector('span').textContent = t('proto.btn');
    if (SC.offline && !SC.$('#offb')) SC.ACT.toggleoffline(), SC.ACT.toggleoffline(), (SC.offline = true);
  };
  document.documentElement.lang = SC.state.lang;
  SC.after0 = function () { const k = document.getElementById('skiplink'); if (k) k.textContent = t('a.skip'); const sb = document.getElementById('sidebar'); if (sb) sb.setAttribute('aria-label', t('nav.folders')); };
  const pb = document.getElementById('proto'); pb.innerHTML = '<button class="btn" data-act="proto" aria-haspopup="menu">' + ic('list') + '<span></span></button>';
  let rt = 0; window.addEventListener('resize', function () { clearTimeout(rt); rt = setTimeout(function () { if (SC.route && SC.route.path[0] === 'f') SC.render(); }, 150); });
  // keep the bottom bar away while the virtual keyboard is open, measured with the visual viewport (not with focus)
  if (window.visualViewport) { const vv = window.visualViewport; const upd = function () { document.getElementById('app').classList.toggle('kb', innerWidth <= 720 && vv.height < innerHeight * 0.75); }; vv.addEventListener('resize', upd); vv.addEventListener('scroll', upd); }
  // pressing a composer button must not take the focus away from the text area
  ['pointerdown', 'mousedown'].forEach(function (ev) { document.addEventListener(ev, function (e) { if (e.target.closest && e.target.closest('.composer .btn')) e.preventDefault(); }); });
  SC.render();
})();
