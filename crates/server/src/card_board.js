(function () {
  var board = document.querySelector(".kanban");
  if (!board) { return; }
  var drag = null, swallow = false, frame = 0;
   // On a phone, one column at a time; a card can be dropped on a tab.
  var zones = ".kcol, .kpick button";
  function show(state) {
    if (!board.querySelector('.kcol[data-state="' + state + '"]')) { return; }
    board.querySelectorAll(".kcol").forEach(function (col) { col.classList.toggle("on", col.dataset.state === state); });
    board.querySelectorAll(".kpick button").forEach(function (tab) { tab.setAttribute("aria-pressed", tab.dataset.state === state); });
  }
  function clear(over) {
    board.querySelectorAll(zones).forEach(function (zone) { zone.classList.toggle("over", zone === over); });
  }
  board.classList.add("tabbed");
  board.querySelector(".kpick").addEventListener("click", function (event) {
    var tab = event.target.closest("button");
    if (!tab) { return; }
     // The last action message no longer refers to the open column.
    var said = document.querySelector(".ksaid");
    if (said && tab.getAttribute("aria-pressed") !== "true") { said.remove(); }
    menus(); show(tab.dataset.state);
  });
   // The "done" chip stays on the open column, to check the next one.
  var stay = null;
  try { stay = sessionStorage.getItem("kanban-column"); sessionStorage.removeItem("kanban-column"); } catch (error) {}
  board.addEventListener("submit", function (event) {
    if (!event.submitter || !event.submitter.classList.contains("kcheck")) { return; }
    try { sessionStorage.setItem("kanban-column", event.target.closest(".kcol").dataset.state); } catch (error) {}
  });
   // On return from a card sheet, the card column.
  var target = location.hash.indexOf("#c-") === 0 && document.getElementById(location.hash.slice(1));
  if (target) { show(stay || target.closest(".kcol").dataset.state); }
  var add = document.querySelector(".kadd");
  if (add) {
    add.addEventListener("toggle", function () { if (add.open) { add.querySelector("input[name=title]").focus(); } });
    add.addEventListener("keydown", function (event) {
      if (event.key === "Escape") { add.open = false; add.querySelector("summary").focus(); }
    });
  }
  function menus(except) {
    board.querySelectorAll(".kmove[open]").forEach(function (menu) { if (menu !== except) { menu.removeAttribute("open"); } });
  }
  function column(x, y) {
    var under = document.elementFromPoint(x, y);
    return under && under.closest ? under.closest(zones) : null;
  }
  function paint() {
    drag.card.style.transform = "translate(" + (drag.x - drag.x0 + window.scrollX - drag.sx) + "px," + (drag.y - drag.y0 + window.scrollY - drag.sy) + "px)";
    clear(column(drag.x, drag.y));
  }
   // Near an edge, the page scrolls: on a phone columns are one under the other.
  function edge() {
    if (!drag || !drag.on) { frame = 0; return; }
    var step = drag.y < 90 ? -12 : (drag.y > window.innerHeight - 110 ? 12 : 0);
    if (step) { window.scrollBy(0, step); paint(); }
    frame = window.requestAnimationFrame(edge);
  }
  function stop() {
    if (!drag) { return; }
    drag.card.classList.remove("drag");
    drag.card.style.transform = "";
    board.classList.remove("dragging");
    clear(null);
    if (frame) { window.cancelAnimationFrame(frame); frame = 0; }
    drag = null;
  }
  board.addEventListener("pointerdown", function (event) {
    if (drag || event.button !== 0 || !event.isPrimary) { return; }
    var card = event.target.closest(".kcard");
    if (!card) { return; }
    var handle = event.target.closest(".kmove > summary");
     // With a finger, only the handle grabs the card: the rest scrolls the page.
    if (!handle && (event.pointerType !== "mouse" || event.target.closest("button, a:not(.ktitle), .kmenu"))) { return; }
    swallow = false;
    drag = { card: card, id: event.pointerId, x0: event.clientX, y0: event.clientY, x: event.clientX, y: event.clientY, sx: window.scrollX, sy: window.scrollY, on: false };
  });
  window.addEventListener("pointermove", function (event) {
    if (!drag || event.pointerId !== drag.id) { return; }
    drag.x = event.clientX; drag.y = event.clientY;
    if (!drag.on) {
      if (Math.abs(drag.x - drag.x0) + Math.abs(drag.y - drag.y0) < 8) { return; }
      drag.on = true;
      menus();
      window.getSelection().removeAllRanges();
      drag.card.classList.add("drag");
      board.classList.add("dragging");
      frame = window.requestAnimationFrame(edge);
    }
    event.preventDefault();
    paint();
  });
  window.addEventListener("pointerup", function (event) {
    if (!drag || event.pointerId !== drag.id) { return; }
    var card = drag.card, moved = drag.on;
    var over = moved ? column(event.clientX, event.clientY) : null;
    stop();
    if (!moved) { return; }
    swallow = true;
    window.setTimeout(function () { swallow = false; }, 0);
    if (!over || over.dataset.state === card.dataset.state) { return; }
    var form = card.querySelector("form");
    var button = form.querySelector('.kmenu button[value="' + over.dataset.state + '"]');
    if (button) { over.classList.add("over"); form.requestSubmit(button); }
  });
  window.addEventListener("pointercancel", stop);
   // Releasing a drag is not a click: neither menu nor sheet opens.
  board.addEventListener("click", function (event) {
    if (swallow) { event.preventDefault(); event.stopPropagation(); swallow = false; }
  }, true);
  document.addEventListener("click", function (event) {
    menus(event.target.closest ? event.target.closest(".kmove") : null);
  });
  document.addEventListener("keydown", function (event) {
    if (event.key !== "Escape") { return; }
    if (drag) { stop(); return; }
    var menu = board.querySelector(".kmove[open]");
    if (menu) { menu.removeAttribute("open"); menu.querySelector("summary").focus(); }
  });
  window.addEventListener("pageshow", function () { clear(null); });
   // After a move, the keyboard starts from the moved card; on return from a sheet, from its title.
   // When loading finishes: earlier, the address anchor would take focus.
  var moved = target;
  if (moved) {
    window.addEventListener("load", function () {
      window.setTimeout(function () { moved.querySelector(location.search === "?depuis=fiche" ? "a.ktitle" : ".kmove > summary").focus({ preventScroll: true }); }, 0);
    });
  }
})();
