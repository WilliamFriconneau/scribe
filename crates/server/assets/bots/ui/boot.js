// SPDX-License-Identifier: AGPL-3.0-only
// Runs before the first paint (a classic script, no module): applies the stored theme and
// language so that the page never flashes the wrong one. Without a stored choice the
// stylesheet follows the system by itself.
(function () {
  try {
    var theme = localStorage.getItem("scribe.ui.theme");
    if (theme === "light" || theme === "dark") document.documentElement.setAttribute("data-theme", theme);
    if (localStorage.getItem("scribe.ui.density") === "compact") document.documentElement.setAttribute("data-density", "compact");
    var lang = localStorage.getItem("scribe.ui.lang");
    if (lang === "fr" || lang === "en") document.documentElement.lang = lang;
  } catch (error) {
    /* storage blocked: the system preference applies */
  }
})();
