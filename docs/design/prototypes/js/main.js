/* Boot. */
(function () {
  const SC = window.SC;
  SC.after = function () {
    const app = document.getElementById('app'); const p = SC.route.path[0];
    if (p !== 'onboarding') app.classList.remove('bare');
    const pb = document.getElementById('proto'); if (pb) pb.querySelector('span').textContent = t('proto.btn');
    if (SC.offline && !SC.$('#offb')) SC.ACT.toggleoffline(), SC.ACT.toggleoffline(), (SC.offline = true);
  };
  document.documentElement.lang = SC.state.lang;
  const pb = document.getElementById('proto'); pb.innerHTML = '<button class="btn" data-act="proto" aria-haspopup="menu">' + ic('list') + '<span></span></button>';
  let rt = 0; window.addEventListener('resize', function () { clearTimeout(rt); rt = setTimeout(function () { if (SC.route && SC.route.path[0] === 'f') SC.render(); }, 150); });
  SC.render();
})();
