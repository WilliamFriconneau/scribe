// SPDX-License-Identifier: AGPL-3.0-only
// When to show the first-run screens: no harness is configured (the harness manager says the
// instance "needs setup") and the person has not finished or skipped them before.

const KEY = "onboarding";

/** Whether the first-run screens should open now. Never throws: any doubt means "no". */
export async function shouldOnboard(api, store) {
  if (store.get(KEY)) return false;
  try {
    const overview = await api.get("harness/overview");
    return overview.needs_setup === true;
  } catch {
    return false;
  }
}

export const finishOnboarding = (store) => store.set(KEY, "done");
