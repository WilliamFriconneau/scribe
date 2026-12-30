// SPDX-License-Identifier: AGPL-3.0-only
// The first-run screens open on an instance with no harness configured. The scripts that test
// another screen mark them as seen in every browser context they create.
export function skipOnboarding(browser) {
  const newContext = browser.newContext.bind(browser);
  browser.newContext = async (options) => {
    const context = await newContext(options);
    await context.addInitScript(() => {
      try {
        localStorage.setItem("scribe.ui.onboarding", "done");
      } catch {
        /* storage blocked: the screens may open */
      }
    });
    return context;
  };
  return browser;
}
