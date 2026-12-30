// SPDX-License-Identifier: AGPL-3.0-only
// Entry point of the Scribe 2 interface.
import { startApp } from "./frame/app.js";

startApp().catch((error) => {
  console.error("scribe: the interface failed to start", error);
  const target = document.getElementById("app");
  if (target) target.textContent = "Scribe could not start. Reload the page.";
});
